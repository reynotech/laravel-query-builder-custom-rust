use super::{AdvancedFilter, column, plain};
use crate::{
    Config, Error, Result,
    date_formats::{self, Kind, Purpose},
};
use laravel::db::{self, Condition};
use laravel::time::civil::{Date, DateTime};
use laravel::time::{Timestamp, ToSpan};
use php_dates::PhpDatePattern;
use serde_json::Value;

pub(super) const OPERATORS: &[&str] = &[
    "eq", "neq", "lt", "lte", "gt", "gte", "bw", "in", "relative", "my", "myn", "bmy", "null",
    "nnull",
];

/// Patterns and precision of a date filter.
#[derive(Debug, Clone)]
pub struct DateSpec {
    format: Option<String>,
    month_format: Option<String>,
    pub(super) with_time: bool,
}

impl DateSpec {
    pub(super) const fn new(with_time: bool) -> Self {
        Self {
            format: None,
            month_format: None,
            with_time,
        }
    }

    pub(super) fn formats(mut self, format: Option<&str>, month_format: Option<&str>) -> Self {
        self.format = format.map(Into::into);
        self.month_format = month_format.map(Into::into);
        self
    }

    fn input(&self, config: &Config) -> Result<PhpDatePattern> {
        let kind = if self.with_time {
            Kind::DateTime
        } else {
            Kind::Date
        };
        let format = match &self.format {
            Some(format) => format.clone(),
            None => date_formats::format(config, kind, Purpose::Filter, None)?,
        };
        PhpDatePattern::compile_strict(&format).map_err(Error::from)
    }

    fn month(&self, config: &Config) -> Result<PhpDatePattern> {
        let format = match &self.month_format {
            Some(format) => format.clone(),
            None => date_formats::format(config, Kind::Month, Purpose::Filter, None)?,
        };
        PhpDatePattern::compile_strict(&format).map_err(Error::from)
    }
}

/// `$value[0]` once the request value is split on the operator delimiter. A list stays whole for
/// the operators that take lists.
fn first(filter: &AdvancedFilter, operator: &str, value: &Value) -> Value {
    if value.is_array() && matches!(operator, "bw" | "in" | "bmy") {
        return value.clone();
    }
    filter
        .split_delimiter_values(value)
        .into_iter()
        .next()
        .unwrap_or(Value::Null)
}

pub(super) fn condition(
    filter: &AdvancedFilter,
    spec: &DateSpec,
    operator: &str,
    value: &Value,
    property: &str,
) -> Result<Option<Condition>> {
    let config = &*filter.config;
    let value = first(filter, operator, value);
    let day = spec.input(config)?;
    let month = spec.month(config)?;
    let day_of = |value: &Value| plain(value).and_then(|text| day.parse(&text));
    let month_of = |value: &Value| plain(value).and_then(|text| month.parse(&text));
    Ok(match operator {
        "eq" | "neq" | "lt" | "lte" | "gt" | "gte" => {
            day_of(&value).map(|date| compare_day(spec, property, operator, date))
        }
        "bw" => {
            let range = filter.split_range(&value);
            let start = range.first().unwrap_or(&Value::Null);
            let end = range.get(1).unwrap_or(start);
            match (day_of(start), day_of(end)) {
                (Some(from), Some(to)) => Some(between_days(spec, property, from, to)),
                _ => None,
            }
        }
        "in" => {
            let dates: Option<Vec<DateTime>> =
                filter.split_list(&value).iter().map(day_of).collect();
            match dates {
                Some(dates) if !dates.is_empty() => Some(in_days(spec, property, &dates)),
                _ => None,
            }
        }
        "relative" => match &value {
            Value::String(preset) => {
                relative_range(config, preset)?.map(|(from, to)| whole_days(property, from, to))
            }
            _ => None,
        },
        "my" | "myn" => {
            if operator == "myn" && (value.is_null() || value.as_str() == Some("null")) {
                Some(column(property).is_null())
            } else {
                month_of(&value).map(|date| months(property, date, date))
            }
        }
        "bmy" => {
            let range = filter.split_range(&value);
            let start = range.first().unwrap_or(&Value::Null);
            let end = range.get(1).unwrap_or(start);
            match (month_of(start), month_of(end)) {
                (Some(from), Some(to)) => Some(months(property, from, to)),
                _ => None,
            }
        }
        "null" => Some(column(property).is_null()),
        "nnull" => Some(column(property).is_not_null()),
        _ => None,
    })
}

/// `Y-m-d`, with a year of four digits.
fn day_text(date: Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

/// `Y-m-d H:i:s`.
fn moment_text(moment: DateTime) -> String {
    format!(
        "{} {:02}:{:02}:{:02}",
        day_text(moment.date()),
        moment.hour(),
        moment.minute(),
        moment.second()
    )
}

fn next_day(date: Date) -> String {
    day_text(date.saturating_add(1.day()))
}

/// A comparison against a calendar day, written on the bare column.
///
/// `DATE(column) = day` reads the same rows as `column >= day AND column < next day`, but a
/// function around the column stops MySQL from using an index on it. The bounds keep the index
/// usable on DATE and DATETIME/TIMESTAMP columns alike (`< next day` keeps the last microsecond
/// of the day in). With time (`DateTimeFilter`) the moment is compared as it is.
fn compare_day(spec: &DateSpec, property: &str, operator: &str, date: DateTime) -> Condition {
    let column = column(property);
    if spec.with_time {
        let moment = moment_text(date);
        return match operator {
            "eq" => column.eq(moment),
            "neq" => column.ne(moment),
            "lt" => column.lt(moment),
            "lte" => column.le(moment),
            "gt" => column.gt(moment),
            _ => column.ge(moment),
        };
    }
    let day = day_text(date.date());
    let next = next_day(date.date());
    match operator {
        "eq" => column.clone().ge(day) & column.lt(next),
        "neq" => column.clone().lt(day) | column.ge(next),
        "lt" => column.lt(day),
        "lte" => column.lt(next),
        "gt" => column.ge(next),
        _ => column.ge(day),
    }
}

/// From the first to the last day, both whole (see [`compare_day`]).
fn between_days(spec: &DateSpec, property: &str, from: DateTime, to: DateTime) -> Condition {
    if spec.with_time {
        return column(property).between(moment_text(from), moment_text(to));
    }
    whole_days(property, from.date(), to.date())
}

fn whole_days(property: &str, from: Date, to: Date) -> Condition {
    column(property).ge(day_text(from)) & column(property).lt(next_day(to))
}

fn in_days(spec: &DateSpec, property: &str, dates: &[DateTime]) -> Condition {
    if spec.with_time {
        return column(property).is_in(
            dates
                .iter()
                .map(|date| moment_text(*date))
                .collect::<Vec<_>>(),
        );
    }
    db::any(
        dates
            .iter()
            .map(|date| compare_day(spec, property, "eq", *date)),
    )
}

/// From the first day of a month to the first day of the month after another.
fn months(property: &str, from: DateTime, to: DateTime) -> Condition {
    let from = from.date().first_of_month();
    let until = to.date().first_of_month().saturating_add(1.month());
    column(property).ge(day_text(from)) & column(property).lt(day_text(until))
}

/// Where "today" is: the fixed day of the config, else now in `boolean_expressions.timezone`
/// or `app.timezone`.
fn today(config: &Config) -> Result<Date> {
    if let Some(today) = config.today {
        return Ok(today);
    }
    let zoned = Timestamp::now()
        .in_tz(config.timezone())
        .map_err(|_| Error::argument(format!("Unknown timezone \"{}\".", config.timezone())))?;
    Ok(zoned.date())
}

/// The week of a day, from Monday to Sunday.
fn week(day: Date) -> (Date, Date) {
    let monday = day.saturating_sub(i64::from(day.weekday().to_monday_zero_offset()).days());
    (monday, monday.saturating_add(6.days()))
}

/// The first and last day of a relative preset, `None` for an unknown preset.
fn relative_range(config: &Config, preset: &str) -> Result<Option<(Date, Date)>> {
    let today = today(config)?;
    let month = |day: Date| (day.first_of_month(), day.last_of_month());
    let year = |day: Date| (day.first_of_year(), day.last_of_year());
    let yesterday = today.saturating_sub(1.day());
    Ok(
        match preset.trim().replace('-', "_").to_lowercase().as_str() {
            "today" => Some((today, today)),
            "yesterday" => Some((yesterday, yesterday)),
            "last_7_days" => Some((today.saturating_sub(6.days()), today)),
            "last_30_days" => Some((today.saturating_sub(29.days()), today)),
            "this_week" => Some(week(today)),
            "last_week" => Some(week(today.saturating_sub(7.days()))),
            "this_month" => Some(month(today)),
            "last_month" => Some(month(today.first_of_month().saturating_sub(1.day()))),
            "this_year" => Some(year(today)),
            "last_year" => Some(year(today.first_of_year().saturating_sub(1.day()))),
            _ => None,
        },
    )
}

pub(super) fn validate(
    filter: &AdvancedFilter,
    spec: &DateSpec,
    operator: &str,
    value: &Value,
) -> Result<()> {
    let config = &*filter.config;
    let day = spec.input(config)?;
    let month = spec.month(config)?;
    let is_day = |item: &Value| item.as_str().is_some_and(|text| day.parse(text).is_some());
    let is_month = |item: &Value| {
        item.as_str()
            .is_some_and(|text| month.parse(text).is_some())
    };
    match operator {
        "null" | "nnull" => Ok(()),
        "relative" => match value {
            Value::String(preset) if relative_range(config, preset)?.is_some() => Ok(()),
            _ => Err(Error::value(
                "Date filter operator \"relative\" contains an unknown preset.",
            )),
        },
        "my" | "myn" => {
            if operator == "myn" && (value.is_null() || value.as_str() == Some("null"))
                || is_month(value)
            {
                return Ok(());
            }
            Err(Error::value(
                "Date month/year filters require a value matching the configured month format.",
            ))
        }
        "bw" | "bmy" => {
            let range = filter.split_range(value);
            let check = if operator == "bw" {
                &is_day as &dyn Fn(&Value) -> bool
            } else {
                &is_month
            };
            if range.len() == 2 && range.iter().all(check) {
                return Ok(());
            }
            Err(Error::value(format!(
                "Date filter operator \"{operator}\" requires exactly two valid values."
            )))
        }
        "in" => {
            let values = filter.split_list(value);
            if !values.is_empty() && values.iter().all(is_day) {
                return Ok(());
            }
            Err(Error::value(
                "Date filter operator \"in\" requires one or more valid dates.",
            ))
        }
        _ if is_day(value) => Ok(()),
        _ => {
            let kind = if spec.with_time {
                Kind::DateTime
            } else {
                Kind::Date
            };
            let format = match &spec.format {
                Some(format) => format.clone(),
                None => date_formats::format(config, kind, Purpose::Filter, None)?,
            };
            Err(Error::value(format!(
                "Date filter operator \"{operator}\" requires a valid {format} date."
            )))
        }
    }
}
