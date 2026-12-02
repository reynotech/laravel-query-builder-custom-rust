use super::{AdvancedFilter, column, nothing, plain};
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

    fn format(&self, config: &Config) -> Result<String> {
        let kind = if self.with_time {
            Kind::DateTime
        } else {
            Kind::Date
        };
        match &self.format {
            Some(format) => Ok(format.clone()),
            None => date_formats::format(config, kind, Purpose::Filter, None),
        }
    }

    fn input(&self, config: &Config) -> Result<Input> {
        let format = self.format(config)?;
        Ok(Input {
            pattern: PhpDatePattern::compile_strict(&format)?,
            format,
        })
    }

    fn month(&self, config: &Config) -> Result<PhpDatePattern> {
        let format = match &self.month_format {
            Some(format) => format.clone(),
            None => date_formats::format(config, Kind::Month, Purpose::Filter, None)?,
        };
        PhpDatePattern::compile_strict(&format).map_err(Error::from)
    }
}

/// The pattern a date filter reads its values with.
struct Input {
    pattern: PhpDatePattern,
    format: String,
}

impl Input {
    /// The whole value has to be one date: nothing is read from a part of it.
    fn read(&self, operator: &str, value: &Value) -> Result<DateTime> {
        plain(value)
            .and_then(|text| self.pattern.parse(&text))
            .ok_or_else(|| {
                Error::value(format!(
                    "Date filter operator \"{operator}\" requires a valid {} date.",
                    self.format
                ))
            })
    }
}

/// The finest unit a pattern names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Precision {
    Second,
    Minute,
    Hour,
    Day,
}

fn precision(format: &str) -> Precision {
    let mut finest = Precision::Day;
    let mut characters = format.chars();
    while let Some(character) = characters.next() {
        match character {
            // An escaped letter is text, not a token.
            '\\' => {
                characters.next();
            }
            's' | 'u' | 'v' | 'U' => return Precision::Second,
            'i' => finest = Precision::Minute,
            'G' | 'H' | 'g' | 'h' if finest == Precision::Day => finest = Precision::Hour,
            _ => {}
        }
    }
    finest
}

/// What one value of a date filter stands for.
enum Reading {
    /// A moment, compared as it is.
    Moment(String),
    /// From `start` up to `end`, excluded; no `end` when there is nothing after the last day.
    Span { start: String, end: Option<String> },
}

/// Whole days, from the first to the last.
fn days(from: Date, to: Date) -> Reading {
    Reading::Span {
        start: day_text(from),
        end: to.checked_add(1.day()).ok().map(day_text),
    }
}

/// From the first day of a month to the first day of the month after another.
fn months(from: DateTime, to: DateTime) -> Reading {
    Reading::Span {
        start: day_text(from.date().first_of_month()),
        end: to
            .date()
            .first_of_month()
            .checked_add(1.month())
            .ok()
            .map(day_text),
    }
}

/// A value of a day or date-time filter. A date-time pattern that stops at the minute or the
/// hour names that whole minute or hour, so rows with seconds are not lost.
fn reading(spec: &DateSpec, input: &Input, moment: DateTime) -> Reading {
    if !spec.with_time {
        return days(moment.date(), moment.date());
    }
    let unit = match precision(&input.format) {
        Precision::Second => return Reading::Moment(moment_text(moment)),
        Precision::Minute => 1.minute(),
        Precision::Hour => 1.hour(),
        Precision::Day => 1.day(),
    };
    Reading::Span {
        start: moment_text(moment),
        end: moment.checked_add(unit).ok().map(moment_text),
    }
}

/// A comparison written on the bare column.
///
/// `DATE(column) = day` reads the same rows as `column >= day AND column < next day`, but a
/// function around the column stops MySQL from using an index on it. The bounds keep the index
/// usable on DATE and DATETIME/TIMESTAMP columns alike (`< next day` keeps the last microsecond
/// of the day in).
fn compare(property: &str, operator: &str, reading: Reading) -> Condition {
    let column = column(property);
    match reading {
        Reading::Moment(moment) => match operator {
            "eq" => column.eq(moment),
            "neq" => column.ne(moment),
            "lt" => column.lt(moment),
            "lte" => column.le(moment),
            "gt" => column.gt(moment),
            _ => column.ge(moment),
        },
        Reading::Span { start, end } => match (operator, end) {
            ("eq", Some(end)) => column.clone().ge(start) & column.lt(end),
            ("neq", Some(end)) => column.clone().lt(start) | column.ge(end),
            ("lt" | "neq", _) => column.lt(start),
            ("lte", Some(end)) => column.lt(end),
            ("lte", None) => column.is_not_null(),
            ("gt", Some(end)) => column.ge(end),
            ("gt", None) => nothing(property),
            _ => column.ge(start),
        },
    }
}

/// From the start of one reading to the end of another, both included.
fn between(property: &str, from: Reading, to: Reading) -> Condition {
    match (from, to) {
        (Reading::Moment(from), Reading::Moment(to)) => column(property).between(from, to),
        (from, to) => compare(property, "gte", from) & compare(property, "lte", to),
    }
}

/// `$value[0]`: a list of one is its value.
fn single(value: &Value) -> &Value {
    match value.as_array().map(Vec::as_slice) {
        Some([only]) => only,
        _ => value,
    }
}

pub(super) fn condition(
    filter: &AdvancedFilter,
    spec: &DateSpec,
    operator: &str,
    value: &Value,
    property: &str,
) -> Result<Condition> {
    let config = filter.settings();
    let month = |value: &Value| {
        let pattern = spec.month(config)?;
        plain(value)
            .and_then(|text| pattern.parse(&text))
            .ok_or_else(|| {
                Error::value(
                    "Date month/year filters require a value matching the configured month format.",
                )
            })
    };
    Ok(match operator {
        "eq" | "neq" | "lt" | "lte" | "gt" | "gte" => {
            let input = spec.input(config)?;
            let moment = input.read(operator, single(value))?;
            compare(property, operator, reading(spec, &input, moment))
        }
        "bw" => {
            let input = spec.input(config)?;
            let (start, end) = filter.range(operator, value)?;
            let from = reading(spec, &input, input.read(operator, &start)?);
            let to = reading(spec, &input, input.read(operator, &end)?);
            between(property, from, to)
        }
        "in" => {
            let input = spec.input(config)?;
            let readings = filter
                .split_list(value)
                .iter()
                .map(|item| {
                    input
                        .read(operator, item)
                        .map(|moment| reading(spec, &input, moment))
                })
                .collect::<Result<Vec<_>>>()?;
            if readings.is_empty() {
                return Err(Error::value(
                    "Date filter operator \"in\" requires one or more valid dates.",
                ));
            }
            any_of(property, readings)
        }
        "relative" => {
            let (from, to) = match single(value) {
                Value::String(preset) => relative_range(config, preset)?,
                _ => None,
            }
            .ok_or_else(|| {
                Error::value("Date filter operator \"relative\" contains an unknown preset.")
            })?;
            compare(property, "eq", days(from, to))
        }
        "my" | "myn" => {
            let value = single(value);
            if operator == "myn" && (value.is_null() || value.as_str() == Some("null")) {
                column(property).is_null()
            } else {
                let date = month(value)?;
                compare(property, "eq", months(date, date))
            }
        }
        "bmy" => {
            let (start, end) = filter.range(operator, value)?;
            compare(property, "eq", months(month(&start)?, month(&end)?))
        }
        "null" => column(property).is_null(),
        "nnull" => column(property).is_not_null(),
        _ => {
            return Err(Error::InvalidFilterOperator {
                operator: operator.into(),
                filter: filter.class(),
            });
        }
    })
}

/// One `in` list of moments, else one `or` per day, minute or hour.
fn any_of(property: &str, readings: Vec<Reading>) -> Condition {
    if readings
        .iter()
        .all(|reading| matches!(reading, Reading::Moment(_)))
    {
        return column(property).is_in(
            readings
                .into_iter()
                .filter_map(|reading| match reading {
                    Reading::Moment(moment) => Some(moment),
                    Reading::Span { .. } => None,
                })
                .collect::<Vec<_>>(),
        );
    }
    db::any(
        readings
            .into_iter()
            .map(|reading| compare(property, "eq", reading)),
    )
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

/// Where "today" is: the fixed day of the config, else now in `boolean_expressions.timezone`
/// or `app.timezone`.
fn today(config: &Config) -> Result<Date> {
    if let Some(today) = config.today {
        return Ok(today);
    }
    let zoned = Timestamp::now().in_tz(config.timezone()).map_err(|_| {
        Error::configuration(format!("Unknown timezone \"{}\".", config.timezone()))
    })?;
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
    let config = filter.settings();
    let day = spec.input(config)?.pattern;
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
            let format = spec.format(config)?;
            Err(Error::value(format!(
                "Date filter operator \"{operator}\" requires a valid {format} date."
            )))
        }
    }
}
