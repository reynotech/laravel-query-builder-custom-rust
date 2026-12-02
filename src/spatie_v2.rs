use crate::{BooleanFilterExpression, Config, Error, Result};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Map, Value, json};
use spatie_query_builder::QueryBuilderRequest;

const PREFIX: &str = "__reynotech_spatie_v2_conditions__:";

/// The length of `bytes` bytes in base64.
pub(crate) const fn encoded_length(bytes: usize) -> usize {
    bytes.div_ceil(3).saturating_mul(4)
}

/// The conditions of a request value for a filter: `None` for a value without the marker. A
/// marker that cannot be read is an error, not text to search for.
pub(crate) fn decode(value: &Value, config: &Config) -> Result<Option<SpatieV2FilterConditions>> {
    let Some(payload) = value.as_str().and_then(|text| text.strip_prefix(PREFIX)) else {
        return Ok(None);
    };
    let limit = config.filters.limits.max_payload_length.max(1);
    if payload.len() > encoded_length(limit) {
        return Err(Error::value(format!(
            "The filter conditions may not exceed {limit} bytes."
        )));
    }
    SpatieV2FilterConditions::from_encoded(value)
        .map(Some)
        .ok_or_else(|| Error::argument("The filter conditions encoding is invalid."))
}

/// How a condition joins the ones before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    /// `field|op`
    And,
    /// `field|or:op`
    Or,
}

/// One `filter[field|join:operator]=value` condition.
#[derive(Debug, Clone, PartialEq)]
pub struct FilterCondition {
    /// How it joins the previous condition (ignored on the first).
    pub join: Join,
    /// `None` for a legacy `filter[field]=op|value` value of the same field.
    pub operator: Option<String>,
    /// The raw value.
    pub value: Value,
    /// The array index or key it came from, kept for order and diagnostics.
    pub index: Option<Value>,
}

/// Conditions of one field, produced by the adapter. Advanced filters read them only once
/// `filters.spatie_v2.enabled` is on.
#[derive(Debug, Clone, PartialEq)]
pub struct SpatieV2FilterConditions(Vec<FilterCondition>);

impl SpatieV2FilterConditions {
    /// Wrap conditions.
    pub const fn new(conditions: Vec<FilterCondition>) -> Self {
        Self(conditions)
    }

    /// The conditions in request order.
    pub fn all(&self) -> &[FilterCondition] {
        &self.0
    }

    /// The text carried inside a request value: prefix and base64url JSON.
    pub fn encode(&self) -> String {
        let list: Vec<Value> = self
            .0
            .iter()
            .map(|c| {
                json!({
                    "join": if c.join == Join::And { "and" } else { "or" },
                    "operator": c.operator,
                    "value": c.value,
                    "index": c.index,
                })
            })
            .collect();
        format!(
            "{PREFIX}{}",
            URL_SAFE_NO_PAD.encode(Value::Array(list).to_string())
        )
    }

    /// Read a request value made by [`Self::encode`]; `None` for anything else.
    pub fn from_encoded(value: &Value) -> Option<Self> {
        let payload = value.as_str()?.strip_prefix(PREFIX)?;
        let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
        let Value::Array(items) = serde_json::from_slice::<Value>(&bytes).ok()? else {
            return None;
        };
        items
            .iter()
            .map(|item| {
                let item = item.as_object()?;
                let operator = match item.get("operator")? {
                    Value::Null => None,
                    Value::String(text) => Some(text.clone()),
                    _ => return None,
                };
                let index = item.get("index")?;
                if !matches!(index, Value::Null | Value::String(_) | Value::Number(_)) {
                    return None;
                }
                Some(FilterCondition {
                    join: match item.get("join")?.as_str()? {
                        "and" => Join::And,
                        "or" => Join::Or,
                        _ => return None,
                    },
                    operator,
                    value: item.get("value")?.clone(),
                    index: (!index.is_null()).then(|| index.clone()),
                })
            })
            .collect::<Option<Vec<_>>>()
            .map(Self)
    }
}

struct ParsedKey<'a> {
    field: &'a str,
    join: Join,
    operator: &'a str,
}

fn parse_key<'a>(key: &'a str, delimiter: &str) -> Option<ParsedKey<'a>> {
    let (field, mut operation) = key.split_once(delimiter)?;
    if field.is_empty() || operation.is_empty() {
        return None;
    }
    let mut join = Join::And;
    if let Some((requested, operator)) = operation.split_once(':') {
        if operator.is_empty() {
            return None;
        }
        if requested == "and" || requested == "or" {
            join = if requested == "or" {
                Join::Or
            } else {
                Join::And
            };
            operation = operator;
        }
    }
    Some(ParsedKey {
        field,
        join,
        operator: operation,
    })
}

fn values_to_conditions(value: &Value, join: Join, operator: &str) -> Vec<FilterCondition> {
    let single = || {
        vec![FilterCondition {
            join,
            operator: Some(operator.into()),
            value: value.clone(),
            index: None,
        }]
    };
    let entries: Vec<(Value, &Value)> = match value {
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(i, item)| (json!(i), item))
            .collect(),
        Value::Object(items) => items.iter().map(|(key, item)| (json!(key), item)).collect(),
        _ => return single(),
    };
    if entries.is_empty() {
        return single();
    }
    entries
        .into_iter()
        .map(|(index, item)| FilterCondition {
            join,
            operator: Some(operator.into()),
            value: item.clone(),
            index: Some(index),
        })
        .collect()
}

fn slot<'a>(conditions: &mut Vec<(&'a str, Vec<FilterCondition>)>, field: &'a str) -> usize {
    if let Some(position) = conditions.iter().position(|(name, _)| *name == field) {
        return position;
    }
    conditions.push((field, vec![]));
    conditions.len() - 1
}

/// Remove the filters whose value is empty, so they are absent: their `.default()` applies and
/// they restrict nothing the request did not ask for.
///
/// Call it before [`normalize`] and before building the `QueryBuilder` when a frontend sends
/// `filter[x]=` for a box the user left blank. Without it the filter counts as sent, so no
/// `.default()` applies: a string or open select filter compares with the empty text, and a
/// number, date or limited select filter applies nothing (see the README). Empty means `""`, null, or a list or object
/// that holds nothing else. `filter[x]=eq|` is not empty: it names an operator.
///
/// With a spatie configuration that has no filter parameter (top-level filters), every empty
/// parameter of the request is removed.
///
/// # Errors
/// [`Error::InvalidArgument`] if the request data cannot be rebuilt.
pub fn drop_empty_filters(
    request: &QueryBuilderRequest,
    parameters: &spatie_query_builder::Parameters,
) -> Result<QueryBuilderRequest> {
    let mut data = request.data().clone();
    match parameters.filter.as_deref() {
        Some(parameter) => {
            if let Some(Value::Object(filters)) = data.get_mut(parameter) {
                filters.retain(|_, value| !is_empty(value));
            }
        }
        None => data.retain(|_, value| !is_empty(value)),
    }
    QueryBuilderRequest::new(Value::Object(data))
        .map_err(|error| Error::argument(error.to_string()))
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.iter().all(is_empty),
        Value::Object(items) => items.values().all(is_empty),
        _ => false,
    }
}

/// Converts the opt-in spatie-v2 filter-key contract (`filter[field|op]`) into values the
/// advanced filters understand, before the allowlist resolves filter names.
///
/// A request without such keys, or with `filters.spatie_v2.enabled` off, is returned unchanged.
/// Only the named filter parameter is read: a request configured with no filter parameter
/// (top-level filters) is returned unchanged.
///
/// # Errors
/// [`Error::InvalidArgument`] for an expression mixed with flat or legacy conditions of the
/// same field, or an invalid expression.
pub fn normalize(
    request: &QueryBuilderRequest,
    config: &Config,
    parameters: &spatie_query_builder::Parameters,
) -> Result<QueryBuilderRequest> {
    let unchanged = || Ok(request.clone());
    if !config.filters.spatie_v2.enabled {
        return unchanged();
    }
    let Some(parameter) = parameters.filter.as_deref() else {
        return unchanged();
    };
    let Some(Value::Object(filters)) = request.data().get(parameter) else {
        return unchanged();
    };
    let delimiter = config.filters.delimiter.as_str();
    if delimiter.is_empty() {
        return unchanged();
    }
    let expression_operator = config.filters.boolean_expressions.operator.to_lowercase();

    let mut v2_fields = Vec::<&str>::new();
    let mut expression_fields = Vec::<&str>::new();
    for key in filters.keys() {
        if let Some(parsed) = parse_key(key, delimiter) {
            // Once per field: a request may send thousands of keys.
            if !v2_fields.contains(&parsed.field) {
                v2_fields.push(parsed.field);
            }
            if parsed.operator == expression_operator {
                expression_fields.push(parsed.field);
            }
        }
    }
    if v2_fields.is_empty() {
        return unchanged();
    }

    let mut normalized = Map::new();
    let mut conditions: Vec<(&str, Vec<FilterCondition>)> = vec![];

    for (key, value) in filters {
        if let Some(parsed) = parse_key(key, delimiter) {
            let field = parsed.field;
            if expression_fields.contains(&field) {
                if parsed.operator != expression_operator {
                    return Err(Error::argument(format!(
                        "Boolean expression filter '{field}' cannot be mixed with flat conditions."
                    )));
                }
                if normalized.contains_key(field) {
                    return Err(Error::argument(format!(
                        "Boolean expression filter '{field}' may only be declared once."
                    )));
                }
                normalized.insert(
                    field.into(),
                    BooleanFilterExpression::from_payload(value, config)?
                        .encode()
                        .into(),
                );
                continue;
            }
            let position = slot(&mut conditions, field);
            conditions[position].1.extend(values_to_conditions(
                value,
                parsed.join,
                parsed.operator,
            ));
            continue;
        }
        // Legacy values stay untouched unless the same field also has v2 conditions: both forms
        // must then reach the filter as one invocation.
        if v2_fields.contains(&key.as_str()) {
            if expression_fields.contains(&key.as_str()) {
                return Err(Error::argument(format!(
                    "Boolean expression filter '{key}' cannot be mixed with a legacy value."
                )));
            }
            let position = slot(&mut conditions, key);
            conditions[position].1.push(FilterCondition {
                join: Join::And,
                operator: None,
                value: value.clone(),
                index: None,
            });
            continue;
        }
        normalized.insert(key.clone(), value.clone());
    }

    // Keep each field's conditions in request order under one canonical key, so the allowlist
    // validates the field name and not `field|op`.
    for key in filters.keys() {
        let field = parse_key(key, delimiter)
            .map(|parsed| parsed.field)
            .or_else(|| v2_fields.contains(&key.as_str()).then_some(key.as_str()));
        if let Some(field) = field
            && !normalized.contains_key(field)
            && let Some((_, list)) = conditions.iter().find(|(name, _)| *name == field)
        {
            normalized.insert(
                field.into(),
                SpatieV2FilterConditions::new(list.clone()).encode().into(),
            );
        }
    }

    let mut data = request.data().clone();
    data.insert(parameter.into(), Value::Object(normalized));
    QueryBuilderRequest::new(Value::Object(data))
        .map_err(|error| Error::argument(error.to_string()))
}
