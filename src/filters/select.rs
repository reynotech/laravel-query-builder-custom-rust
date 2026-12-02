use super::{AdvancedFilter, column, scalar_text};
use crate::{Error, Result};
use laravel::db::Condition;
use serde_json::Value;

pub(super) const OPERATORS: &[&str] = &["eq", "neq", "in", "nin", "null", "nnull"];

pub(super) fn condition(
    filter: &AdvancedFilter,
    allowed: Option<&[String]>,
    operator: &str,
    value: &Value,
    property: &str,
) -> Result<Option<Condition>> {
    let column = column(property);
    Ok(Some(match operator {
        "null" => column.is_null(),
        "nnull" => column.is_not_null(),
        "in" | "nin" => {
            let values = filter
                .split_list(value)
                .iter()
                .map(|item| scalar_text(filter, operator, item))
                .collect::<Result<Vec<_>>>()?;
            if values.is_empty() {
                return Ok(None);
            }
            assert_allowed(allowed, &values)?;
            if operator == "in" {
                column.is_in(values)
            } else {
                column.is_not_in(values)
            }
        }
        "eq" | "neq" => {
            let text = scalar_text(filter, operator, value)?;
            assert_allowed(allowed, std::slice::from_ref(&text))?;
            if operator == "eq" {
                column.eq(text)
            } else {
                column.ne(text)
            }
        }
        _ => return Ok(None),
    }))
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
