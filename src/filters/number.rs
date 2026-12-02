use super::{AdvancedFilter, column, number_expr, plain};
use crate::{Error, Result};
use laravel::db::{Condition, Expr};
use serde_json::Value;

pub(super) const OPERATORS: &[&str] = &[
    "eq", "neq", "lt", "lte", "gt", "gte", "bw", "in", "nin", "null", "nnull",
];

fn number(operator: &str, value: &Value, property: &str) -> Result<Expr> {
    plain(value)
        .and_then(|text| number_expr(&text, property))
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
) -> Result<Condition> {
    let column = column(property);
    let bound = |value: &Value| number(operator, value, property);
    Ok(match operator {
        "eq" => column.eq(bound(value)?),
        "neq" => column.ne(bound(value)?),
        "lt" => column.lt(bound(value)?),
        "lte" => column.le(bound(value)?),
        "gt" => column.gt(bound(value)?),
        "gte" => column.ge(bound(value)?),
        "bw" => {
            // One value is a range of one: `bw|15` is between 15 and 15.
            let (start, end) = filter.range(operator, value)?;
            column.between(bound(&start)?, bound(&end)?)
        }
        "in" | "nin" => {
            let list = filter
                .split_list(value)
                .iter()
                .map(bound)
                .collect::<Result<Vec<_>>>()?;
            if list.is_empty() {
                return Err(Error::value(format!(
                    "Number filter operator \"{operator}\" requires one or more numeric values."
                )));
            }
            if operator == "in" {
                column.is_in(list)
            } else {
                column.is_not_in(list)
            }
        }
        "null" => column.is_null(),
        "nnull" => column.is_not_null(),
        _ => {
            return Err(Error::InvalidFilterOperator {
                operator: operator.into(),
                filter: filter.class(),
            });
        }
    })
}

fn is_numeric(value: &Value) -> bool {
    plain(value).is_some_and(|text| number_expr(&text, "").is_some())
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
