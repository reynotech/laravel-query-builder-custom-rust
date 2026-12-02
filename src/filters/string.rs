use super::{AdvancedFilter, column, like_pattern, plain, scalar_text};
use crate::{Error, Result};
use laravel::db::Condition;
use serde_json::Value;

pub(super) const OPERATORS: &[&str] = &[
    "eq", "neq", "con", "ncon", "e", "ne", "missing", "null", "nnull", "bw", "ew", "nbw", "new",
    "in", "nin",
];

pub(super) fn condition(
    filter: &AdvancedFilter,
    operator: &str,
    value: &Value,
    property: &str,
) -> Result<Option<Condition>> {
    let text = || scalar_text(filter, operator, value);
    let like = |prefix: &str, suffix: &str| -> Result<Condition> {
        Ok(column(property).like(like_pattern(&text()?, prefix, suffix)))
    };
    Ok(Some(match operator {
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
        "nin" => {
            let list = list(filter, operator, value)?;
            if list.is_empty() {
                return Ok(None);
            }
            column(property).is_not_in(list)
        }
        _ => return Ok(None),
    }))
}

fn list(filter: &AdvancedFilter, operator: &str, value: &Value) -> Result<Vec<String>> {
    filter
        .split_list(value)
        .iter()
        .map(|item| {
            plain(item).ok_or_else(|| {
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
