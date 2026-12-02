use super::{AdvancedFilter, column, plain};
use crate::{Error, Result};
use laravel::db::Condition;
use laravel_database::db::ExprInternals;
use serde_json::Value;

pub(super) const OPERATORS: &[&str] = &[
    "eq", "neq", "con", "ncon", "e", "ne", "missing", "null", "nnull", "bw", "ew", "nbw", "new",
    "in", "nin",
];

/// The text of a scalar. A boolean is the word the query string carried: the query builder turns
/// `true` and `false` into booleans before the filter runs.
fn word(value: &Value) -> Option<String> {
    match value {
        Value::Bool(flag) => Some(flag.to_string()),
        value => plain(value),
    }
}

pub(super) fn condition(
    filter: &AdvancedFilter,
    operator: &str,
    value: &Value,
    property: &str,
) -> Result<Condition> {
    let text = || {
        word(value).ok_or_else(|| {
            Error::value(format!(
                "{} operator \"{operator}\" requires a scalar value.",
                filter.class()
            ))
        })
    };
    // `%`, `_` and `\` in the text match only themselves, on every driver.
    let like = |prefix: &str, suffix: &str| -> Result<Condition> {
        Ok(column(property).like_text(prefix, &text()?, suffix))
    };
    Ok(match operator {
        // As Eloquent's `where($column, '=', null)`.
        "eq" if value.is_null() => column(property).is_null(),
        "neq" if value.is_null() => column(property).is_not_null(),
        "eq" => column(property).eq(text()?),
        "neq" => column(property).ne(text()?),
        "con" => like("%", "%")?,
        "ncon" => !like("%", "%")?,
        "bw" => like("", "%")?,
        "ew" => like("%", "")?,
        "nbw" => !like("", "%")?,
        "new" => !like("%", "")?,
        // Empty is null or an empty string; `e` and `missing` are the older names of `null`.
        "e" | "missing" | "null" => column(property).is_null() | column(property).eq(""),
        "ne" | "nnull" => column(property).is_not_null() & column(property).ne(""),
        "in" => column(property).is_in(list(filter, operator, value)?),
        "nin" => column(property).is_not_in(list(filter, operator, value)?),
        _ => {
            return Err(Error::InvalidFilterOperator {
                operator: operator.into(),
                filter: filter.class(),
            });
        }
    })
}

fn list(filter: &AdvancedFilter, operator: &str, value: &Value) -> Result<Vec<String>> {
    let items = filter.split_list(value);
    if items.is_empty() {
        return Err(Error::value(format!(
            "String filter operator \"{operator}\" requires at least one value."
        )));
    }
    items
        .iter()
        .map(|item| {
            word(item).ok_or_else(|| {
                Error::value(format!(
                    "String filter operator \"{operator}\" requires scalar values."
                ))
            })
        })
        .collect()
}

pub(super) fn validate(filter: &AdvancedFilter, operator: &str, value: &Value) -> Result<()> {
    match operator {
        "e" | "ne" | "missing" | "null" | "nnull" => Ok(()),
        "in" | "nin" if filter.split_list(value).is_empty() => Err(Error::value(format!(
            "String filter operator \"{operator}\" requires at least one value."
        ))),
        "in" | "nin" => Ok(()),
        _ if value.is_array() => Err(Error::value(format!(
            "String filter operator \"{operator}\" requires a scalar value."
        ))),
        _ => Ok(()),
    }
}
