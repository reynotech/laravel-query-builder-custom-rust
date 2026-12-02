//! Advanced string, number, select and date filters.
//!
//! Every filter turns `operator|value` into one typed [`Condition`]; there is no SQL text. A
//! filter registers on the allowlist with [`AdvancedFilter::allowed`], which hands the spatie
//! query builder a callback that owns the whole value (list splitting is off, because the
//! delimiter is the operator's).
//!
//! A value that reaches a filter restricts the query or is an error, with one exception: an empty
//! string given to a column that cannot compare with it (number, date, date-time, and a select
//! whose allowed values lack `""`) counts as not sent. A filter the request does not send is
//! never called.

use crate::{
    BooleanFilterExpression, Config, Error, Result, SpatieV2FilterConditions,
    boolean_expression::{Join as ExpressionJoin, Node},
    spatie_v2::{self, Join as ConditionJoin},
};
use laravel::db::{self, Condition, Expr, col, expr};
use laravel::numeric::Decimal;
use serde_json::Value;
use spatie_query_builder::{AllowedFilter, Builder};
use std::sync::{Arc, LazyLock};

mod date;
mod number;
mod select;
mod string;

pub use date::DateSpec;

/// The settings of a filter that was given none.
static DEFAULTS: LazyLock<Config> = LazyLock::new(Config::default);

/// Operators that keep the rows that do not match their value.
const NEGATIONS: &[&str] = &["neq", "ncon", "nbw", "new", "nin", "ne", "nnull"];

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
    /// `None` until [`AdvancedFilter::config`]: a query definition then gives its own.
    config: Option<Arc<Config>>,
}

impl AdvancedFilter {
    fn new(kind: Kind) -> Self {
        Self { kind, config: None }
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

    /// `DateTimeFilter`: compares the timestamp for `eq neq lt lte gt gte bw in`, to the precision
    /// of its pattern: without seconds, a value names its whole minute, hour or day.
    pub fn date_time() -> Self {
        Self::new(Kind::Date(DateSpec::new(true)))
    }

    /// `DateTimeFilter` with explicit date-time and month patterns.
    pub fn date_time_with(format: Option<&str>, month_format: Option<&str>) -> Self {
        Self::new(Kind::Date(
            DateSpec::new(true).formats(format, month_format),
        ))
    }

    /// Use these settings instead of the defaults, and instead of the settings of a query
    /// definition or of [`DistinctValues`](crate::DistinctValues) that holds the filter.
    pub fn config(mut self, config: impl Into<Arc<Config>>) -> Self {
        self.config = Some(config.into());
        self
    }

    /// The settings of whoever holds the filter, unless it was given its own.
    pub(crate) fn inherit(mut self, config: &Arc<Config>) -> Self {
        self.config.get_or_insert_with(|| Arc::clone(config));
        self
    }

    fn settings(&self) -> &Config {
        self.config.as_deref().unwrap_or(&DEFAULTS)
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
    /// As [`Self::condition`]. The query comes back unchanged only where it answers `Ok(None)`.
    pub fn apply<M>(&self, query: Builder<M>, value: &Value, property: &str) -> Result<Builder<M>> {
        Ok(match self.condition(value, property)? {
            Some(condition) => query.filter(condition),
            None => query,
        })
    }

    /// The condition for a request value.
    ///
    /// The value is a request string such as `gte|10`, a list `["gte", "10"]`, or what the
    /// spatie-v2 adapter or a boolean expression produced. It gives a condition or an error.
    ///
    /// `Ok(None)` means the value counts as not sent: an empty string, alone, for a number, date,
    /// date-time or limited select filter (unless `""` is an allowed value). A `.default()` of the
    /// query builder is not applied then, since the filter was sent; see
    /// [`drop_empty_filters`](crate::drop_empty_filters).
    ///
    /// The condition ends in `and 1 = 1`, once or twice, which gives each kind of binding its own
    /// prepared statement; see the README.
    ///
    /// # Errors
    /// A 400-class [`Error`] for an operator, value or shape the column cannot take, an empty
    /// list, or a limit exceeded; [`Error::Configuration`] for settings no request could satisfy.
    pub fn condition(&self, value: &Value, property: &str) -> Result<Option<Condition>> {
        let mark = statement_mark(match self.kind {
            Kind::Number => StatementMark::Number,
            _ => StatementMark::Text,
        });
        Ok(self
            .request_condition(value, property)?
            .map(|condition| condition & mark))
    }

    /// [`Self::condition`] without the mark of its statement.
    fn request_condition(&self, value: &Value, property: &str) -> Result<Option<Condition>> {
        if self.is_blank(value) {
            return Ok(None);
        }
        let config = self.settings();
        if config.filters.spatie_v2.enabled {
            if let Some(expression) = BooleanFilterExpression::from_encoded(value, config)? {
                return self.expression_node(expression.root(), property).map(Some);
            }
            if let Some(conditions) = spatie_v2::decode(value, config)? {
                return self.v2_conditions(&conditions, property);
            }
        }
        let (operator, value) = self.normalize_value(value)?;
        self.assert_within_limits(&operator, &value)?;
        self.process(&operator, &value, property).map(Some)
    }

    fn expression_node(&self, node: &Node, property: &str) -> Result<Condition> {
        match node {
            Node::Condition { op, value, not } => {
                let operator = self.normalize_operator(op);
                self.assert_supported(&operator)?;
                self.assert_expression_list(&operator, value)?;
                self.validate_expression(&operator, value)?;
                let condition = self.process(&operator, value, property)?;
                Ok(if *not { !condition } else { condition })
            }
            Node::Group {
                operator,
                children,
                not,
            } => {
                if children.is_empty() {
                    return Err(Error::argument(
                        "A boolean filter group must contain a non-empty children list.",
                    ));
                }
                let parts = children
                    .iter()
                    .map(|child| self.expression_node(child, property))
                    .collect::<Result<Vec<_>>>()?;
                let group = if *operator == ExpressionJoin::And {
                    db::all(parts)
                } else {
                    db::any(parts)
                };
                Ok(if *not { !group } else { group })
            }
        }
    }

    /// A list written as one string (`"1,2,3"`) counts its members, not as one value.
    fn assert_expression_list(&self, operator: &str, value: &Value) -> Result<()> {
        let config = self.settings();
        let limit = config
            .filters
            .boolean_expressions
            .max_values_per_condition
            .max(1);
        match value {
            Value::String(text)
                if self.takes_list(operator)
                    && text.split(config.separator()).nth(limit).is_some() =>
            {
                Err(Error::argument(format!(
                    "A boolean filter condition value must be a list of at most {limit} scalar values."
                )))
            }
            _ => Ok(()),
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
        let limits = &self.settings().filters.limits;
        let max_conditions = limits.max_conditions.max(1);
        if conditions.all().is_empty() {
            return Err(Error::value("The filter conditions list is empty."));
        }
        if conditions.all().len() > max_conditions {
            return Err(Error::value(format!(
                "A field may not have more than {max_conditions} conditions."
            )));
        }
        let mut values = 0;
        let mut groups: Vec<Vec<Condition>> = vec![];
        for condition in conditions.all() {
            // The flat `filter[field]=` sent next to `filter[field|op]` keys.
            if condition.operator.is_none() && self.is_blank(&condition.value) {
                continue;
            }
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
            values += self.assert_within_limits(&operator, &value)?;
            self.assert_value_count(values)?;
            let applied = self.process(&operator, &value, property)?;
            match groups.last_mut() {
                Some(group) if condition.join == ConditionJoin::And => group.push(applied),
                _ => groups.push(vec![applied]),
            }
        }
        Ok((!groups.is_empty()).then(|| db::any(groups.into_iter().map(db::all))))
    }

    /// Whether `value` is an empty string this column cannot compare with.
    fn is_blank(&self, value: &Value) -> bool {
        value.as_str() == Some("")
            && match &self.kind {
                Kind::Number | Kind::Date(_) => true,
                Kind::Select(Some(allowed)) => !allowed.iter().any(String::is_empty),
                Kind::String | Kind::Select(None) => false,
            }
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

    /// Whether the operator reads its value as a list or a range split on the separator.
    fn takes_list(&self, operator: &str) -> bool {
        matches!(operator, "in" | "nin")
            || matches!(
                (&self.kind, operator),
                (Kind::Number, "bw") | (Kind::Date(_), "bw" | "bmy")
            )
    }

    fn assert_value_count(&self, count: usize) -> Result<()> {
        let limit = self.settings().filters.limits.max_values.max(1);
        if count <= limit {
            return Ok(());
        }
        Err(Error::value(format!(
            "A filter may not receive more than {limit} values."
        )))
    }

    /// Check `filters.limits` and return how many values the condition binds.
    fn assert_within_limits(&self, operator: &str, value: &Value) -> Result<usize> {
        let config = self.settings();
        let max_length = config.filters.limits.max_value_length.max(1);
        let length = |text: &str| {
            if text.len() <= max_length {
                return Ok(());
            }
            Err(Error::value(format!(
                "A filter value may not exceed {max_length} bytes."
            )))
        };
        match value {
            Value::String(text) if self.takes_list(operator) => {
                let mut count = 0;
                for part in text.split(config.separator()) {
                    count += 1;
                    self.assert_value_count(count)?;
                    length(part)?;
                }
                Ok(count)
            }
            Value::String(text) => length(text).map(|()| 1),
            Value::Array(items) => {
                self.assert_value_count(items.len())?;
                for item in items {
                    // A member of a list is bound whole: it is not split again.
                    match item {
                        Value::String(text) => length(text)?,
                        item => {
                            self.assert_within_limits(operator, item)?;
                        }
                    }
                }
                Ok(items.len())
            }
            _ => Ok(1),
        }
    }

    /// `[operator, value]` out of whatever the request carried.
    fn normalize_value(&self, value: &Value) -> Result<(String, Value)> {
        match value {
            Value::Array(items) => {
                let (operator, value) = match items.as_slice() {
                    [operator] => (operator, None),
                    [operator, value] => (operator, Some(value)),
                    [] => {
                        return Err(Error::value(format!(
                            "{} received an empty list.",
                            self.class()
                        )));
                    }
                    _ => return Err(self.shape_error()),
                };
                let Value::String(operator) = operator else {
                    return Err(self.shape_error());
                };
                let operator = self.normalize_operator(operator);
                self.assert_supported(&operator)?;
                let value = match value {
                    Some(value) => value.clone(),
                    // `["myn"]` asks for no month, which `myn` reads as "is null".
                    None if operator == "myn" => Value::Null,
                    None => Value::String(String::new()),
                };
                Ok((operator, value))
            }
            Value::String(text) => {
                if let Some((prefix, rest)) = text.split_once(self.settings().delimiter()) {
                    let operator = self.normalize_operator(prefix);
                    // "A|B" typed in a box is text, not an operator called "A": read whole with
                    // the default operator rather than dropped.
                    if self.operators().contains(&operator.as_str()) {
                        return Ok((operator, Value::String(rest.into())));
                    }
                    // Read as text, a misspelt operator under a negated default would keep
                    // almost every row.
                    if matches!(self.kind, Kind::String | Kind::Select(_))
                        && NEGATIONS.contains(&self.default_operator()?.as_str())
                    {
                        return Err(Error::InvalidFilterOperator {
                            operator,
                            filter: self.class(),
                        });
                    }
                }
                Ok((self.default_operator()?, value.clone()))
            }
            Value::Object(_) => Err(self.shape_error()),
            Value::Null => Ok((self.default_operator()?, Value::String(String::new()))),
            _ => Ok((self.default_operator()?, value.clone())),
        }
    }

    fn shape_error(&self) -> Error {
        Error::value(format!(
            "{} requires a value or an [operator, value] list.",
            self.class()
        ))
    }

    /// The configured default operator of this kind, which has to be one of its operators.
    pub(crate) fn default_operator(&self) -> Result<String> {
        let defaults = &self.settings().filters.defaults;
        let (configured, builtin) = match &self.kind {
            Kind::String => (&defaults.string, "con"),
            Kind::Number => (&defaults.number, "eq"),
            Kind::Select(_) => (&defaults.select, "eq"),
            Kind::Date(spec) if spec.with_time => (&defaults.datetime, "eq"),
            Kind::Date(_) => (&defaults.date, "eq"),
        };
        let operator = self.normalize_operator(if configured.is_empty() {
            builtin
        } else {
            configured
        });
        if self.operators().contains(&operator.as_str()) {
            return Ok(operator);
        }
        Err(Error::configuration(format!(
            "The default operator \"{operator}\" is not supported by {}.",
            self.class()
        )))
    }

    fn normalize_operator(&self, operator: &str) -> String {
        let operator = operator.to_lowercase();
        self.settings()
            .filters
            .operator_aliases
            .iter()
            .find(|(alias, mapped)| alias.to_lowercase() == operator && !mapped.is_empty())
            .map_or(operator, |(_, mapped)| mapped.to_lowercase())
    }

    fn process(&self, operator: &str, value: &Value, property: &str) -> Result<Condition> {
        self.assert_supported(operator)?;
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
            Value::String(text) if text.contains(self.settings().separator()) => text
                .split(self.settings().separator())
                .map(|part| Value::String(part.trim().into()))
                .collect(),
            other => vec![other.clone()],
        }
    }

    /// `splitRangeValue`: a list as is, a pair split on the separator, a lone value twice.
    fn split_range(&self, value: &Value) -> Vec<Value> {
        match value {
            Value::Array(items) => items.clone(),
            Value::String(text) if text.contains(self.settings().separator()) => text
                .split(self.settings().separator())
                .map(|part| Value::String(part.trim().into()))
                .collect(),
            other => vec![other.clone(), other.clone()],
        }
    }

    /// The two ends of a range: one value is a range of one, and a third has no meaning.
    fn range(&self, operator: &str, value: &Value) -> Result<(Value, Value)> {
        match self.split_range(value).as_slice() {
            [only] => Ok((only.clone(), only.clone())),
            [start, end] => Ok((start.clone(), end.clone())),
            _ => Err(Error::value(format!(
                "{} operator \"{operator}\" requires one or two values.",
                self.class()
            ))),
        }
    }
}

/// A scalar a query string could have carried, as text. Booleans are read by each kind.
fn plain(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// A numeric request value as a bound number, so a JSON path compares as a number and not text.
///
/// Integers bind as `i64`, anything else as an exact decimal, except on a JSON path, which has no
/// numeric type to convert a decimal to and binds a double.
///
/// A column must never be given a double: MySQL keeps the type of the first value bound to a
/// prepared statement, and a pooled connection reuses the statement for every request that writes
/// the same SQL. After one `eq|1.5`, a later `eq|9007199254740993` would be converted to a double
/// and find the row of `9007199254740992`.
fn number_expr(text: &str, property: &str) -> Option<Expr> {
    let text = text.trim();
    if let Ok(integer) = text.parse::<i64>() {
        return Some(expr(integer));
    }
    let float = text
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())?;
    if property.contains("->") {
        return Some(expr(float));
    }
    // Exponent notation is approximate as written: it stands for the digits of its double, as long
    // as a `DECIMAL` can hold them.
    let decimal: Decimal = if text.contains(['e', 'E']) {
        let magnitude = float.abs();
        if magnitude != 0.0 && !(1e-30..1e65).contains(&magnitude) {
            return None;
        }
        float.to_string().parse().ok()?
    } else {
        text.parse().ok()?
    };
    Some(expr(decimal))
}

fn column(property: &str) -> Expr {
    col(property)
}

/// What a statement binds from a request.
///
/// MySQL keeps, for a prepared statement, the type of a number, date or boolean bound to it, and
/// reads a later text parameter as that type: `code = '7'` then finds `007`. A pooled connection
/// reuses a statement for every query that writes the same SQL, so each kind of binding writes its
/// own: the mark is `1 = 1`, repeated, which changes the text of the SQL and nothing else.
#[derive(Debug, Clone, Copy)]
pub(crate) enum StatementMark {
    /// Strings: also dates and selects, which bind text.
    Text = 1,
    /// Integers, decimals and doubles of a number filter.
    Number,
    /// A distinct cursor of an integer.
    CursorInteger,
    /// A distinct cursor of a decimal.
    CursorDecimal,
    /// A distinct cursor of a double.
    CursorDouble,
    /// A distinct cursor of a boolean.
    CursorBoolean,
    /// A distinct cursor of a date.
    CursorDate,
    /// A distinct cursor of a date-time or timestamp.
    CursorDateTime,
    /// A distinct cursor of a time.
    CursorTime,
}

pub(crate) fn statement_mark(mark: StatementMark) -> Condition {
    // `not in` nothing is the query builder's way to write a condition every row meets.
    db::all((0..mark as usize).map(|_| col("id").is_not_in(Vec::<String>::new())))
}

/// A condition no row meets (`0 = 1`).
fn nothing(property: &str) -> Condition {
    column(property).is_in(Vec::<String>::new())
}
