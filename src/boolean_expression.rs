use crate::{Config, Error, Result};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Map, Value, json};

const PREFIX: &str = "__reynotech_boolean_filter_expression__:";

/// How a group joins its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    /// Every child holds.
    And,
    /// Any child holds.
    Or,
}

/// A node of a boolean expression: a group of nodes or one condition on the field.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    /// Children joined by one operator.
    Group {
        /// `and` or `or`.
        operator: Join,
        /// At least one child.
        children: Vec<Node>,
        /// Negate the whole group.
        not: bool,
    },
    /// One operator and value; the concrete filter decides if it supports the operator.
    Condition {
        /// The operator, lower case.
        op: String,
        /// A scalar, null or a list of scalars.
        value: Value,
        /// Negate the condition.
        not: bool,
    },
}

/// Validated, field-agnostic boolean expression accepted by advanced filters.
///
/// It holds no column name or SQL fragment: the filter that receives it resolves the column and
/// stays responsible for authorizing and applying each operator.
#[derive(Debug, Clone, PartialEq)]
pub struct BooleanFilterExpression {
    root: Node,
}

impl BooleanFilterExpression {
    /// The root node.
    pub const fn root(&self) -> &Node {
        &self.root
    }

    /// The text carried inside a request value: prefix and base64url JSON.
    pub fn encode(&self) -> String {
        let json = serde_json::to_string(&node_json(&self.root)).unwrap_or_default();
        format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(json))
    }

    /// Read a request value made by [`Self::encode`]; `None` when it has no prefix.
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] for a bad encoding or an invalid expression.
    pub fn from_encoded(value: &Value, config: &Config) -> Result<Option<Self>> {
        let Some(payload) = value.as_str().and_then(|text| text.strip_prefix(PREFIX)) else {
            return Ok(None);
        };
        // Checked before decoding, so an oversized payload costs nothing.
        let limit = Limits::from(config).payload;
        if payload.len() > crate::spatie_v2::encoded_length(limit) {
            return Err(too_large(limit));
        }
        let json = URL_SAFE_NO_PAD
            .decode(payload.trim_end_matches('='))
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .ok_or_else(|| Error::argument("The boolean filter expression encoding is invalid."))?;
        Self::from_payload(&Value::String(json), config).map(Some)
    }

    /// Validate a JSON string or an already parsed value against the configured limits.
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] for malformed JSON, unknown keys or operators, or a limit exceeded.
    pub fn from_payload(payload: &Value, config: &Config) -> Result<Self> {
        let limits = Limits::from(config);
        let parsed;
        let payload = if let Value::String(text) = payload {
            if text.len() > limits.payload {
                return Err(too_large(limits.payload));
            }
            parsed = serde_json::from_str::<Value>(text).map_err(|_| {
                Error::argument("The boolean filter expression must be valid JSON.")
            })?;
            &parsed
        } else {
            // An object is held to the same size as its JSON text.
            if payload.to_string().len() > limits.payload {
                return Err(too_large(limits.payload));
            }
            payload
        };
        let Value::Object(root) = payload else {
            return Err(Error::argument(
                "The boolean filter expression root must be an object.",
            ));
        };
        let mut conditions = 0;
        Ok(Self {
            root: normalize_node(root, 1, &mut conditions, &limits)?,
        })
    }
}

fn too_large(limit: usize) -> Error {
    Error::argument(format!(
        "Boolean filter expression payloads may not exceed {limit} bytes."
    ))
}

struct Limits {
    payload: usize,
    depth: usize,
    conditions: usize,
    values: usize,
    value_length: usize,
}

impl From<&Config> for Limits {
    fn from(config: &Config) -> Self {
        let limits = &config.filters.boolean_expressions;
        Self {
            payload: limits.max_payload_length.max(1),
            depth: limits.max_depth.max(1),
            conditions: limits.max_conditions.max(1),
            values: limits.max_values_per_condition.max(1),
            value_length: limits.max_value_length.max(1),
        }
    }
}

fn node_json(node: &Node) -> Value {
    let (mut object, not) = match node {
        Node::Group {
            operator,
            children,
            not,
        } => (
            json!({
                "type": "group",
                "operator": if *operator == Join::And { "and" } else { "or" },
                "children": children.iter().map(node_json).collect::<Vec<_>>(),
            }),
            *not,
        ),
        Node::Condition { op, value, not } => (
            json!({ "type": "condition", "op": op, "value": value }),
            *not,
        ),
    };
    if not {
        object["not"] = Value::Bool(true);
    }
    object
}

/// PHP's `(string) $value` for the keys read as text.
fn text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(true)) => "1".into(),
        _ => String::new(),
    }
}

fn normalize_node(
    node: &Map<String, Value>,
    depth: usize,
    conditions: &mut usize,
    limits: &Limits,
) -> Result<Node> {
    if depth > limits.depth {
        return Err(Error::argument(format!(
            "Boolean filter expressions may not exceed {} levels.",
            limits.depth
        )));
    }
    match text(node.get("type")).to_lowercase().as_str() {
        "group" => {
            assert_only_keys(node, &["type", "operator", "children", "not"])?;
            let operator = match (if node.contains_key("operator") {
                text(node.get("operator"))
            } else {
                "and".into()
            })
            .to_lowercase()
            .as_str()
            {
                "and" => Join::And,
                "or" => Join::Or,
                _ => {
                    return Err(Error::argument(
                        "A boolean filter group operator must be \"and\" or \"or\".",
                    ));
                }
            };
            let children = match node.get("children") {
                Some(Value::Array(children)) if !children.is_empty() => children,
                _ => {
                    return Err(Error::argument(
                        "A boolean filter group must contain a non-empty children list.",
                    ));
                }
            };
            let children = children
                .iter()
                .map(|child| match child {
                    Value::Object(child) => normalize_node(child, depth + 1, conditions, limits),
                    _ => Err(Error::argument(
                        "Every boolean filter child must be an object.",
                    )),
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(Node::Group {
                operator,
                children,
                not: not_flag(node)?,
            })
        }
        "condition" => {
            assert_only_keys(node, &["type", "op", "operator", "value", "not"])?;
            if node.contains_key("op") && node.contains_key("operator") {
                return Err(Error::argument(
                    "A boolean filter condition must use either \"op\" or \"operator\", not both.",
                ));
            }
            *conditions += 1;
            if *conditions > limits.conditions {
                return Err(Error::argument(format!(
                    "Boolean filter expressions may not exceed {} conditions.",
                    limits.conditions
                )));
            }
            let op = text(node.get("op").or_else(|| node.get("operator"))).to_lowercase();
            if !valid_operator(&op) {
                return Err(Error::argument(
                    "A boolean filter condition contains an invalid operator.",
                ));
            }
            let value = node.get("value").ok_or_else(|| {
                Error::argument("A boolean filter condition must contain a value key.")
            })?;
            Ok(Node::Condition {
                op,
                value: normalize_value(value, limits)?,
                not: not_flag(node)?,
            })
        }
        _ => Err(Error::argument(
            "A boolean filter node type must be \"group\" or \"condition\".",
        )),
    }
}

/// `/^[a-z][a-z0-9_:-]{0,31}$/`
fn valid_operator(op: &str) -> bool {
    let mut chars = op.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && op.len() <= 32
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | ':' | '-'))
}

fn normalize_value(value: &Value, limits: &Limits) -> Result<Value> {
    if let Value::Array(items) = value {
        if items.len() > limits.values {
            return Err(Error::argument(format!(
                "A boolean filter condition value must be a list of at most {} scalar values.",
                limits.values
            )));
        }
        return items
            .iter()
            .map(|item| normalize_scalar(item, limits))
            .collect::<Result<Vec<_>>>()
            .map(Value::Array);
    }
    if value.is_object() {
        return Err(Error::argument(format!(
            "A boolean filter condition value must be a list of at most {} scalar values.",
            limits.values
        )));
    }
    normalize_scalar(value, limits)
}

fn normalize_scalar(value: &Value, limits: &Limits) -> Result<Value> {
    match value {
        Value::Array(_) | Value::Object(_) => Err(Error::argument(
            "Boolean filter condition values must be scalar, null, or scalar lists.",
        )),
        Value::String(text) if text.len() > limits.value_length => Err(Error::argument(format!(
            "Boolean filter string values may not exceed {} bytes.",
            limits.value_length
        ))),
        value => Ok(value.clone()),
    }
}

fn not_flag(node: &Map<String, Value>) -> Result<bool> {
    match node.get("not") {
        None => Ok(false),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(_) => Err(Error::argument(
            "The boolean filter \"not\" flag must be a boolean.",
        )),
    }
}

fn assert_only_keys(node: &Map<String, Value>, allowed: &[&str]) -> Result<()> {
    let unexpected: Vec<&str> = node
        .keys()
        .map(String::as_str)
        .filter(|key| !allowed.contains(key))
        .collect();
    if unexpected.is_empty() {
        return Ok(());
    }
    Err(Error::argument(format!(
        "Boolean filter node contains unsupported key(s): {}.",
        unexpected.join(", ")
    )))
}
