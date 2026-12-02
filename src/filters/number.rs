use super::{AdvancedFilter, column, is_numeric, number_expr, plain};
use crate::{Error, Result};
use laravel::db::{Condition, Expr};
use serde_json::Value;

pub(super) const OPERATORS: &[&str] = &[
    "eq", "neq", "lt", "lte", "gt", "gte", "bw", "in", "nin", "null", "nnull",
];

fn number(operator: &str, value: &Value) -> Result<Expr> {
    plain(value)
        .and_then(|text| number_expr(&text))
        .ok_or_else(|| {
            Error::value(format!(
                "Number filter operator \"{operator}\" requires a numeric value."
            ))
        })
}

pub(super) fn condition(
    filter: &AdvancedFilter,
    operator: &str,
    value: &Value,
    property: &str,
) -> Result<Option<Condition>> {
    let column = column(property);
    Ok(Some(match operator {
        "eq" => column.eq(number(operator, value)?),
        "neq" => column.ne(number(operator, value)?),
        "lt" => column.lt(number(operator, value)?),
        "lte" => column.le(number(operator, value)?),
        "gt" => column.gt(number(operator, value)?),
        "gte" => column.ge(number(operator, value)?),
        "bw" => {
            // One value is a range of one: `bw|15` is between 15 and 15.
            let range = filter.split_range(value);
            let start = range.first().unwrap_or(&Value::Null);
            let end = range.get(1).unwrap_or(start);
            column.between(number(operator, start)?, number(operator, end)?)
        }
        "in" | "nin" => {
            let list = filter
                .split_list(value)
                .iter()
                .map(|item| number(operator, item))
                .collect::<Result<Vec<_>>>()?;
            if list.is_empty() {
                return Ok(None);
            }
            if operator == "in" {
                column.is_in(list)
            } else {
                column.is_not_in(list)
            }
        }
        "null" => column.is_null(),
        "nnull" => column.is_not_null(),
        _ => return Ok(None),
    }))
}

pub(super) fn validate(filter: &AdvancedFilter, operator: &str, value: &Value) -> Result<()> {
    match operator {
        "bw" => {
            let range = filter.split_range(value);
            if range.len() != 2 || !range.iter().all(is_numeric) {
                return Err(Error::value(
                    "Number filter operator \"bw\" requires exactly two numeric values.",
                ));
            }
            Ok(())
        }
        "null" | "nnull" => Ok(()),
        "in" | "nin" => {
            let values = filter.split_list(value);
            if values.is_empty() || !values.iter().all(is_numeric) {
                return Err(Error::value(format!(
                    "Number filter operator \"{operator}\" requires one or more numeric values."
                )));
            }
            Ok(())
        }
        _ if !is_numeric(value) => Err(Error::value(format!(
            "Number filter operator \"{operator}\" requires a numeric value."
        ))),
        _ => Ok(()),
    }
}
