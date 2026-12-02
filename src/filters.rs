//! Advanced string, number, select and date filters.
//!
//! Every filter turns `operator|value` into one typed [`Condition`]; there is no SQL text. A
//! filter registers on the allowlist with [`AdvancedFilter::allowed`], which hands the spatie
//! query builder a callback that owns the whole value (list splitting is off, because the
//! delimiter is the operator's).

use crate::{
    BooleanFilterExpression, Config, Error, Result, SpatieV2FilterConditions,
    boolean_expression::{Join as ExpressionJoin, Node},
    spatie_v2::Join as ConditionJoin,
};
use laravel::db::{self, Condition, Expr, col};
use serde_json::Value;
use spatie_query_builder::{AllowedFilter, Builder};
use std::sync::Arc;

mod date;
mod number;
mod select;
mod string;

pub use date::DateSpec;

impl crate::config::FilterKind {
    /// The filter this setting names.
    pub fn filter(self) -> AdvancedFilter {
        match self {
            Self::String => AdvancedFilter::string(),
            Self::Number => AdvancedFilter::number(),
            Self::Date => AdvancedFilter::date(),
            Self::DateTime => AdvancedFilter::date_time(),
            Self::Select => AdvancedFilter::select(),
        }
    }
}

/// What a filter reads from a column.
#[derive(Debug, Clone)]
enum Kind {
    String,
    Number,
    Select(Option<Vec<String>>),
    Date(DateSpec),
}

/// A filter with the package's operator contract: `filter[field]=op|value`.
///
/// Build one with [`string`](Self::string), [`number`](Self::number), [`select`](Self::select),
/// [`date`](Self::date) or [`date_time`](Self::date_time), then call [`allowed`](Self::allowed).
#[derive(Debug, Clone)]
pub struct AdvancedFilter {
    kind: Kind,
    config: Arc<Config>,
}

impl AdvancedFilter {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            config: Arc::new(Config::default()),
        }
    }

    /// `StringAdvancedFilter`: `eq neq con ncon bw ew nbw new e ne missing null nnull in nin`.
    pub fn string() -> Self {
        Self::new(Kind::String)
    }

    /// `NumberAdvancedFilter`: `eq neq lt lte gt gte bw in nin null nnull`.
    pub fn number() -> Self {
        Self::new(Kind::Number)
    }

    /// `SelectAdvancedFilter` accepting any scalar: `eq neq in nin null nnull`.
    pub fn select() -> Self {
        Self::new(Kind::Select(None))
    }

    /// `SelectAdvancedFilter` limited to the values the API owns; any other value is a 400.
    pub fn select_values(values: impl IntoIterator<Item = impl ToString>) -> Self {
        Self::new(Kind::Select(Some(
            values.into_iter().map(|v| v.to_string()).collect(),
        )))
    }

    /// `DateFilter`: whole calendar days, read in the configured filter format.
    pub fn date() -> Self {
        Self::new(Kind::Date(DateSpec::new(false)))
    }

    /// `DateFilter` with explicit date and month patterns (`new DateFilter($format, $monthFormat)`).
    pub fn date_with(format: Option<&str>, month_format: Option<&str>) -> Self {
        Self::new(Kind::Date(
            DateSpec::new(false).formats(format, month_format),
        ))
    }

    /// `DateTimeFilter`: compares the full timestamp for `eq neq lt lte gt gte bw in`.
    pub fn date_time() -> Self {
        Self::new(Kind::Date(DateSpec::new(true)))
    }

    /// `DateTimeFilter` with explicit date-time and month patterns.
    pub fn date_time_with(format: Option<&str>, month_format: Option<&str>) -> Self {
        Self::new(Kind::Date(
            DateSpec::new(true).formats(format, month_format),
        ))
    }

    /// Use these settings instead of the defaults.
    pub fn config(mut self, config: impl Into<Arc<Config>>) -> Self {
        self.config = config.into();
        self
    }

    /// The name PHP errors print: the filter's class.
    const fn class(&self) -> &'static str {
        match &self.kind {
            Kind::String => "StringAdvancedFilter",
            Kind::Number => "NumberAdvancedFilter",
            Kind::Select(_) => "SelectAdvancedFilter",
            Kind::Date(spec) if spec.with_time => "DateTimeFilter",
            Kind::Date(_) => "DateFilter",
        }
    }

    /// The operators this filter has, as `getFilters()` lists them.
    pub fn operators(&self) -> &'static [&'static str] {
        match &self.kind {
            Kind::String => string::OPERATORS,
            Kind::Number => number::OPERATORS,
            Kind::Select(_) => select::OPERATORS,
            Kind::Date(_) => date::OPERATORS,
        }
    }

    /// Put the filter on the allowlist under `name`, filtering the column of the same name.
    pub fn allowed<M: 'static>(&self, name: impl Into<String>) -> AllowedFilter<M> {
        let name = name.into();
        self.allowed_as(name.clone(), name)
    }

    /// Put the filter on the allowlist under `name`, filtering `internal` (`table.column`, or a
    /// JSON path such as `meta->label`).
    pub fn allowed_as<M: 'static>(
        &self,
        name: impl Into<String>,
        internal: impl Into<String>,
    ) -> AllowedFilter<M> {
        let filter = self.clone();
        let internal = internal.into();
        AllowedFilter::callback(name, move |query, value| {
            filter.apply(query, value, &internal).map_err(Into::into)
        })
        .delimiter("")
    }

    /// Add the filter's condition on `property` to `query`.
    ///
    /// # Errors
    /// Returns a 400-class [`Error`] for an operator or value the column cannot take.
    pub fn apply<M>(&self, query: Builder<M>, value: &Value, property: &str) -> Result<Builder<M>> {
        Ok(match self.condition(value, property)? {
            Some(condition) => query.filter(condition),
            None => query,
        })
    }

    /// The condition for a request value, or `None` when the value filters nothing.
    ///
    /// The value is a request string such as `gte|10`, a list `["gte", "10"]`, or what the
    /// spatie-v2 adapter or a boolean expression produced.
    ///
    /// # Errors
    /// Returns a 400-class [`Error`] for an operator or value the column cannot take.
    pub fn condition(&self, value: &Value, property: &str) -> Result<Option<Condition>> {
        if self.config.filters.spatie_v2.enabled {
            if let Some(expression) = BooleanFilterExpression::from_encoded(value, &self.config)? {
                return self.expression_node(expression.root(), property);
            }
            if let Some(conditions) = SpatieV2FilterConditions::from_encoded(value) {
                return self.v2_conditions(&conditions, property);
            }
        }
        let (operator, value) = self.normalize_value(value)?;
        self.process(&operator, &value, property)
    }

    fn expression_node(&self, node: &Node, property: &str) -> Result<Option<Condition>> {
        match node {
            Node::Condition { op, value, not } => {
                let operator = self.normalize_operator(op);
                self.assert_supported(&operator)?;
                self.validate_expression(&operator, value)?;
                Ok(self
                    .process(&operator, value, property)?
                    .map(|c| if *not { !c } else { c }))
            }
            Node::Group {
                operator,
                children,
                not,
            } => {
                let mut parts = vec![];
                for child in children {
                    parts.extend(self.expression_node(child, property)?);
                }
                if parts.is_empty() {
                    return Ok(None);
                }
                let group = if *operator == ExpressionJoin::And {
                    db::all(parts)
                } else {
                    db::any(parts)
                };
                Ok(Some(if *not { !group } else { group }))
            }
        }
    }

    /// One group for the whole field: an `or` joins this field's own conditions and never reaches
    /// the constraints already on the query. SQL precedence applies inside it, as in Eloquent's
    /// flat chain: `a or b and c` is `a OR (b AND c)`.
    fn v2_conditions(
        &self,
        conditions: &SpatieV2FilterConditions,
        property: &str,
    ) -> Result<Option<Condition>> {
        let mut groups: Vec<Vec<Condition>> = vec![];
        for condition in conditions.all() {
            let (operator, value) = match &condition.operator {
                None => self.normalize_value(&condition.value)?,
                Some(operator) => {
                    // Named in the key (`filter[amount|gte]`): an operator the column does not
                    // have is a malformed query, not a filter to drop.
                    let operator = self.normalize_operator(operator);
                    self.assert_supported(&operator)?;
                    (operator, condition.value.clone())
                }
            };
            let Some(applied) = self.process(&operator, &value, property)? else {
                continue;
            };
            match groups.last_mut() {
                Some(group) if condition.join == ConditionJoin::And => group.push(applied),
                _ => groups.push(vec![applied]),
            }
        }
        Ok((!groups.is_empty()).then(|| db::any(groups.into_iter().map(db::all))))
    }

    fn assert_supported(&self, operator: &str) -> Result<()> {
        if self.operators().contains(&operator) {
            return Ok(());
        }
        Err(Error::InvalidFilterOperator {
            operator: operator.into(),
            filter: self.class(),
        })
    }

    /// `[operator, value]` out of whatever the request carried.
    fn normalize_value(&self, value: &Value) -> Result<(String, Value)> {
        match value {
            Value::Array(items) => Ok((
                items.first().map_or_else(String::new, |op| {
                    self.normalize_operator(&plain(op).unwrap_or_default())
                }),
                items.get(1).cloned().unwrap_or(Value::Null),
            )),
            Value::String(text) => {
                let delimiter = self.config.delimiter();
                if let Some((operator, rest)) = text.split_once(delimiter) {
                    let operator = self.normalize_operator(operator);
                    // "A|B" typed in a box is text, not an operator called "A": read whole with
                    // the default operator rather than dropped.
                    if self.operators().contains(&operator.as_str()) {
                        return Ok((operator, Value::String(rest.into())));
                    }
                }
                Ok((
                    self.normalize_operator(&self.default_operation()),
                    value.clone(),
                ))
            }
            Value::Object(_) => Err(Error::value(format!(
                "{} requires a value or a list of values.",
                self.class()
            ))),
            _ => Ok((
                self.normalize_operator(&self.default_operation()),
                value.clone(),
            )),
        }
    }

    fn default_operation(&self) -> String {
        let defaults = &self.config.filters.defaults;
        let (configured, builtin) = match &self.kind {
            Kind::String => (&defaults.string, "con"),
            Kind::Number => (&defaults.number, "eq"),
            Kind::Select(_) => (&defaults.select, "eq"),
            Kind::Date(spec) if spec.with_time => (&defaults.datetime, "eq"),
            Kind::Date(_) => (&defaults.date, "eq"),
        };
        if configured.is_empty() {
            builtin
        } else {
            configured
        }
        .into()
    }

    fn normalize_operator(&self, operator: &str) -> String {
        let operator = operator.to_lowercase();
        self.config
            .filters
            .operator_aliases
            .iter()
            .find(|(alias, mapped)| alias.to_lowercase() == operator && !mapped.is_empty())
            .map_or(operator, |(_, mapped)| mapped.to_lowercase())
    }

    fn process(&self, operator: &str, value: &Value, property: &str) -> Result<Option<Condition>> {
        if !self.operators().contains(&operator) {
            return Ok(None);
        }
        match &self.kind {
            Kind::String => string::condition(self, operator, value, property),
            Kind::Number => number::condition(self, operator, value, property),
            Kind::Select(allowed) => {
                select::condition(self, allowed.as_deref(), operator, value, property)
            }
            Kind::Date(spec) => date::condition(self, spec, operator, value, property),
        }
    }

    fn validate_expression(&self, operator: &str, value: &Value) -> Result<()> {
        match &self.kind {
            Kind::String => string::validate(self, operator, value),
            Kind::Number => number::validate(self, operator, value),
            Kind::Select(_) => select::validate(self, operator, value),
            Kind::Date(spec) => date::validate(self, spec, operator, value),
        }
    }

    // --- value helpers, shared by the kinds -------------------------------------------------

    /// `splitListValue`: a list as is, nothing for null or empty, else split on the separator.
    fn split_list(&self, value: &Value) -> Vec<Value> {
        match value {
            Value::Array(items) => items.clone(),
            Value::Null => vec![],
            Value::String(text) if text.is_empty() => vec![],
            Value::String(text) if text.contains(self.config.separator()) => text
                .split(self.config.separator())
                .map(|part| Value::String(part.trim().into()))
                .collect(),
            other => vec![other.clone()],
        }
    }

    /// `splitRangeValue`: a list as is, a pair split on the separator, a lone value twice.
    fn split_range(&self, value: &Value) -> Vec<Value> {
        match value {
            Value::Array(items) => items.clone(),
            Value::String(text) if text.contains(self.config.separator()) => text
                .split(self.config.separator())
                .map(|part| Value::String(part.trim().into()))
                .collect(),
            other => vec![other.clone(), other.clone()],
        }
    }

    /// `splitDelimiterValues`: the parts around the operator delimiter.
    fn split_delimiter_values(&self, value: &Value) -> Vec<Value> {
        match value {
            Value::Array(items) => items.clone(),
            Value::Null => vec![Value::String(String::new())],
            Value::String(text) if text.is_empty() => vec![Value::String(String::new())],
            Value::String(text) if text.contains(self.config.delimiter()) => text
                .split(self.config.delimiter())
                .map(|part| Value::String(part.trim().into()))
                .collect(),
            other => vec![other.clone()],
        }
    }
}

/// A scalar as the text a query string would have carried.
fn plain(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(true) => Some("1".into()),
        Value::Bool(false) => Some(String::new()),
        _ => None,
    }
}

/// The text of a scalar value; null reads as empty.
fn scalar_text(filter: &AdvancedFilter, operator: &str, value: &Value) -> Result<String> {
    match value {
        Value::Null => Ok(String::new()),
        value => plain(value).ok_or_else(|| {
            Error::value(format!(
                "{} operator \"{operator}\" requires a scalar value.",
                filter.class()
            ))
        }),
    }
}

/// A numeric request value as a bound number, so a JSON path compares as a number and not text.
fn number_expr(text: &str) -> Option<Expr> {
    let text = text.trim();
    if let Ok(integer) = text.parse::<i64>() {
        return Some(db::expr(integer));
    }
    text.parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .map(db::expr)
}

fn is_numeric(value: &Value) -> bool {
    plain(value).is_some_and(|text| number_expr(&text).is_some())
}

/// A `like` pattern in which `%`, `_` and `\` in the text match only themselves.
pub(crate) fn like_pattern(text: &str, prefix: &str, suffix: &str) -> String {
    let mut pattern = String::from(prefix);
    for character in text.chars() {
        if matches!(character, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern.push_str(suffix);
    pattern
}

fn column(property: &str) -> Expr {
    col(property)
}
