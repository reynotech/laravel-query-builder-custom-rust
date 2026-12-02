use super::{AdvancedFilter, column, plain};
use crate::{Error, Result};
use laravel::db::Condition;
use serde_json::Value;

pub(super) const OPERATORS: &[&str] = &["eq", "neq", "in", "nin", "null", "nnull"];

/// The text bound for a scalar. A boolean (the query string's `true` or `false`) is that word when
/// the filter allows the word, else `1` or `0`, which a boolean column reads and a text column
/// compares as text.
fn text(allowed: Option<&[String]>, value: &Value) -> Option<String> {
    match value {
        Value::Bool(flag) => {
            let word = flag.to_string();
            Some(if allowed.is_some_and(|allowed| allowed.contains(&word)) {
                word
            } else {
                u8::from(*flag).to_string()
            })
        }
        value => plain(value),
    }
}

pub(super) fn condition(
    filter: &AdvancedFilter,
    allowed: Option<&[String]>,
    operator: &str,
    value: &Value,
    property: &str,
) -> Result<Condition> {
    let column = column(property);
    let scalar = |value: &Value| {
        text(allowed, value).ok_or_else(|| {
            Error::value(format!(
                "{} operator \"{operator}\" requires a scalar value.",
                filter.class()
            ))
        })
    };
    Ok(match operator {
        "null" => column.is_null(),
        "nnull" => column.is_not_null(),
        "in" | "nin" => {
            let values = filter
                .split_list(value)
                .iter()
                .map(scalar)
                .collect::<Result<Vec<_>>>()?;
            if values.is_empty() {
                return Err(Error::value(format!(
                    "Select filter operator \"{operator}\" requires at least one value."
                )));
            }
            assert_allowed(allowed, &values)?;
            if operator == "in" {
                column.is_in(values)
            } else {
                column.is_not_in(values)
            }
        }
        // As Eloquent's `where($column, '=', null)`; PHP reads null as `''` against the allowed
        // values first.
        "eq" | "neq" if value.is_null() => {
            assert_allowed(allowed, &[String::new()])?;
            if operator == "eq" {
                column.is_null()
            } else {
                column.is_not_null()
            }
        }
        "eq" | "neq" => {
            let text = scalar(value)?;
            assert_allowed(allowed, std::slice::from_ref(&text))?;
            if operator == "eq" {
                column.eq(text)
            } else {
                column.ne(text)
            }
        }
        _ => {
            return Err(Error::InvalidFilterOperator {
                operator: operator.into(),
                filter: filter.class(),
            });
        }
    })
}

pub(super) fn validate(filter: &AdvancedFilter, operator: &str, value: &Value) -> Result<()> {
    match operator {
        "null" | "nnull" => Ok(()),
        "in" | "nin" if filter.split_list(value).is_empty() => Err(Error::value(format!(
            "Select filter operator \"{operator}\" requires at least one value."
        ))),
        "in" | "nin" => Ok(()),
        _ if value.is_array() => Err(Error::value(format!(
            "Select filter operator \"{operator}\" requires a scalar value."
        ))),
        _ => Ok(()),
    }
}

fn assert_allowed(allowed: Option<&[String]>, values: &[String]) -> Result<()> {
    let Some(allowed) = allowed else {
        return Ok(());
    };
    match values.iter().find(|value| !allowed.contains(value)) {
        Some(value) => Err(Error::value(format!(
            "Select filter value \"{value}\" is not allowed."
        ))),
        None => Ok(()),
    }
}
