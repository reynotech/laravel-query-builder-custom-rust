use laravel::time::civil::Date;
use php_dates::{DateConfig, DatePatterns};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Settings of the package: the Rust form of `config/query_builder_custom.php`.
///
/// There is no global config: pass a `Config` to each filter with `.config(..)`.
/// The defaults match the PHP package's defaults.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The application settings the PHP package reads from `config('app.*')`.
    pub app: App,
    /// Date patterns, in PHP `date()` tokens. `None` keeps the legacy `app` settings.
    pub dates: DateConfig,
    /// Filter settings.
    pub filters: Filters,
    /// Distinct values endpoint settings.
    pub distinct: Distinct,
    /// Query definition settings.
    pub has_query_definition: HasQueryDefinitionConfig,
    /// Fixes "today" for relative date presets in tests. Not read from files.
    #[serde(skip)]
    pub today: Option<Date>,
}

/// `config('app.timezone')` as the package uses it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct App {
    /// `app.timezone`: where "today" is for relative date presets.
    pub timezone: String,
}

impl Default for App {
    fn default() -> Self {
        Self {
            timezone: "UTC".into(),
        }
    }
}

/// `filters`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Filters {
    /// Separates the operator from the value: `gte|10`.
    pub delimiter: String,
    /// Separates list members: `in|a,b`.
    pub separator: String,
    /// The operator used when the value names none.
    pub defaults: Defaults,
    /// Operator aliases, lower case: `contains` => `con`.
    pub operator_aliases: BTreeMap<String, String>,
    /// Accept `filter[field|op]` keys, once the request went through the adapter.
    pub spatie_v2: SpatieV2,
    /// Limits of `filter[field|expr]` boolean expressions.
    pub boolean_expressions: BooleanExpressions,
    /// Limits of everything else a request sends to a filter.
    pub limits: Limits,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            delimiter: "|".into(),
            separator: ",".into(),
            defaults: Defaults::default(),
            operator_aliases: BTreeMap::new(),
            spatie_v2: SpatieV2::default(),
            boolean_expressions: BooleanExpressions::default(),
            limits: Limits::default(),
        }
    }
}

/// `filters.limits`: how much one request value may carry outside boolean expressions, which have
/// their own [`BooleanExpressions`] limits. Anything over a limit is a 400. A limit of 0 is read as 1.
///
/// Not in the PHP package.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// Most members of a list (`in`, `nin`), and most values over all the conditions of one field
    /// of the `spatie-v2` contract. A date `in` writes one `or` per date, and SQLite refuses an
    /// expression about 1000 deep.
    pub max_values: usize,
    /// Longest single value, in bytes: one list member, or a whole scalar value.
    pub max_value_length: usize,
    /// Most `filter[field|op]` conditions of one field.
    pub max_conditions: usize,
    /// Largest decoded `filter[field|op]` conditions payload, in bytes.
    pub max_payload_length: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_values: 500,
            max_value_length: 2000,
            max_conditions: 50,
            max_payload_length: 65536,
        }
    }
}

/// `filters.defaults`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Defaults {
    /// Default operator of string filters.
    pub string: String,
    /// Default operator of number filters.
    pub number: String,
    /// Default operator of date filters.
    pub date: String,
    /// Default operator of date-time filters.
    pub datetime: String,
    /// Default operator of select filters.
    pub select: String,
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            string: "con".into(),
            number: "eq".into(),
            date: "eq".into(),
            datetime: "eq".into(),
            select: "eq".into(),
        }
    }
}

/// `filters.spatie_v2`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SpatieV2 {
    /// Off by default: the historical `filter[score]=gte|10` contract is unchanged.
    pub enabled: bool,
}

/// `filters.boolean_expressions`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BooleanExpressions {
    /// The key suffix that carries an expression: `filter[created_at|expr]`.
    pub operator: String,
    /// Largest JSON payload, in bytes.
    pub max_payload_length: usize,
    /// Deepest nesting of groups.
    pub max_depth: usize,
    /// Most conditions in one expression.
    pub max_conditions: usize,
    /// Most values in one condition.
    pub max_values_per_condition: usize,
    /// Longest string value, in bytes.
    pub max_value_length: usize,
    /// Where "today" is. `None` falls back to `app.timezone`.
    pub timezone: Option<String>,
}

impl Default for BooleanExpressions {
    fn default() -> Self {
        Self {
            operator: "expr".into(),
            max_payload_length: 65536,
            max_depth: 4,
            max_conditions: 25,
            max_values_per_condition: 100,
            max_value_length: 2000,
            timezone: None,
        }
    }
}

impl Config {
    /// The delimiter between operator and value; never empty.
    pub(crate) fn delimiter(&self) -> &str {
        non_empty(&self.filters.delimiter, "|")
    }

    /// The list separator; never empty.
    pub(crate) fn separator(&self) -> &str {
        non_empty(&self.filters.separator, ",")
    }

    /// Where "today" is: `boolean_expressions.timezone`, else `app.timezone`.
    pub(crate) fn timezone(&self) -> &str {
        self.filters
            .boolean_expressions
            .timezone
            .as_deref()
            .filter(|zone| !zone.is_empty())
            .unwrap_or(&self.app.timezone)
    }
}

fn non_empty<'a>(value: &'a str, fallback: &'a str) -> &'a str {
    if value.is_empty() { fallback } else { value }
}

/// Which advanced filter a setting names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FilterKind {
    /// `StringAdvancedFilter`
    String,
    /// `NumberAdvancedFilter`
    Number,
    /// `DateFilter`
    Date,
    /// `DateTimeFilter`
    #[serde(rename = "datetime")]
    DateTime,
    /// `SelectAdvancedFilter` accepting any scalar.
    Select,
}

/// `distinct`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Distinct {
    /// Request parameter names.
    pub request_keys: DistinctKeys,
    /// Values per page of the cursor endpoint.
    pub per_page: u64,
    /// The filter that reads the search text.
    pub default_filterer: FilterKind,
    /// What the values are ordered by. An empty one orders by [`Self::value_alias`].
    pub order_by: String,
    /// The name the selected column goes by in the query (`distinct.value_alias`); `value` when empty.
    pub value_alias: String,
}

impl Default for Distinct {
    fn default() -> Self {
        Self {
            request_keys: DistinctKeys::default(),
            per_page: 50,
            default_filterer: FilterKind::String,
            order_by: "value".into(),
            value_alias: "value".into(),
        }
    }
}

/// `distinct.request_keys`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DistinctKeys {
    /// The allowed filter name to list values of.
    pub field: String,
    /// The search text.
    pub filter: String,
    /// The cursor.
    pub cursor: String,
}

impl Default for DistinctKeys {
    fn default() -> Self {
        Self {
            field: "_dist".into(),
            filter: "_fdist".into(),
            cursor: "_dcur".into(),
        }
    }
}

/// `has_query_definition`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HasQueryDefinitionConfig {
    /// Addons every definition gets: by default `dates`, which adds `created_at` and `updated_at`.
    pub addons: BTreeMap<String, Addon>,
}

impl Default for HasQueryDefinitionConfig {
    fn default() -> Self {
        Self {
            addons: BTreeMap::from([(
                "dates".to_owned(),
                Addon {
                    enabled: true,
                    fields: vec!["created_at".into(), "updated_at".into()],
                    filter: FilterKind::Date,
                    sort: true,
                },
            )]),
        }
    }
}

/// One configured addon: the same filter and sort for each of its fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Addon {
    /// A disabled addon is skipped.
    pub enabled: bool,
    /// The fields it adds.
    pub fields: Vec<String>,
    /// The filter of each field.
    pub filter: FilterKind,
    /// Whether each field is sortable.
    pub sort: bool,
}

impl Default for Addon {
    fn default() -> Self {
        Self {
            enabled: true,
            fields: vec![],
            filter: FilterKind::Date,
            sort: false,
        }
    }
}

impl Config {
    /// Read `QUERY_BUILDER_CUSTOM_*` defaults with Laravel's validated environment reader.
    ///
    /// Variables that are missing, empty or invalid keep the defaults of [`Config::default`]. Operator aliases,
    /// the addons of `has_query_definition` and the filter kind of the distinct endpoint have no variable: set
    /// them in code.
    ///
    /// | Setting | Variable |
    /// |---|---|
    /// | `filters.delimiter`, `filters.separator` | `QUERY_BUILDER_CUSTOM_FILTER_DELIMITER`, `..._FILTER_SEPARATOR` |
    /// | `filters.defaults.{string,number,date,datetime,select}` | `..._DEFAULT_{STRING,NUMBER,DATE,DATETIME,SELECT}_OPERATOR` |
    /// | `filters.spatie_v2.enabled` | `..._SPATIE_V2_ENABLED` |
    /// | `filters.boolean_expressions.*` | `..._EXPRESSION_{OPERATOR,MAX_PAYLOAD_LENGTH,MAX_DEPTH,MAX_CONDITIONS,MAX_VALUES_PER_CONDITION,MAX_VALUE_LENGTH,TIMEZONE}` |
    /// | `filters.limits.*` | `..._LIMIT_{MAX_VALUES,MAX_VALUE_LENGTH,MAX_CONDITIONS,MAX_PAYLOAD_LENGTH}` |
    /// | `dates.{date,date_time,month}` | `..._DATE_FORMAT`, `..._DATETIME_FORMAT`, `..._MONTH_FORMAT` |
    /// | `dates.value.*` and `dates.filter.*` | `..._{DATE,DATETIME,MONTH}_VALUE_FORMAT` and `..._{DATE,DATETIME,MONTH}_FILTER_FORMAT` |
    /// | `app.timezone`, `dates.date_format_solo`, `dates.date_format` (legacy) | `..._TIMEZONE`, `..._APP_DATE_FORMAT_SOLO`, `..._APP_DATE_FORMAT` |
    /// | `distinct.*` | `..._DISTINCT_{FIELD_KEY,FILTER_KEY,CURSOR_KEY,PER_PAGE,ORDER_BY,VALUE_ALIAS}` |
    pub fn from_env(env: &laravel::config::Env) -> Self {
        const P: &str = "QUERY_BUILDER_CUSTOM_";
        let key = |name: &str| format!("{P}{name}");
        let text = |name: &str| env.get::<String>(&key(name));
        let mut config = Self::default();

        config.app.timezone = text("TIMEZONE").unwrap_or(config.app.timezone);
        config.dates.date_format_solo = text("APP_DATE_FORMAT_SOLO");
        config.dates.date_format = text("APP_DATE_FORMAT");

        config.dates.date = text("DATE_FORMAT");
        config.dates.date_time = text("DATETIME_FORMAT");
        config.dates.month = text("MONTH_FORMAT");
        config.dates.value = DatePatterns {
            date: text("DATE_VALUE_FORMAT"),
            date_time: text("DATETIME_VALUE_FORMAT"),
            month: text("MONTH_VALUE_FORMAT"),
        };
        config.dates.filter = DatePatterns {
            date: text("DATE_FILTER_FORMAT"),
            date_time: text("DATETIME_FILTER_FORMAT"),
            month: text("MONTH_FILTER_FORMAT"),
        };

        let filters = &mut config.filters;
        filters.delimiter =
            text("FILTER_DELIMITER").unwrap_or_else(|| std::mem::take(&mut filters.delimiter));
        filters.separator =
            text("FILTER_SEPARATOR").unwrap_or_else(|| std::mem::take(&mut filters.separator));
        for (name, slot) in [
            ("STRING", &mut filters.defaults.string),
            ("NUMBER", &mut filters.defaults.number),
            ("DATE", &mut filters.defaults.date),
            ("DATETIME", &mut filters.defaults.datetime),
            ("SELECT", &mut filters.defaults.select),
        ] {
            if let Some(operator) = text(&format!("DEFAULT_{name}_OPERATOR")) {
                *slot = operator;
            }
        }
        filters.spatie_v2.enabled = env
            .get(&key("SPATIE_V2_ENABLED"))
            .unwrap_or(filters.spatie_v2.enabled);
        let expressions = &mut filters.boolean_expressions;
        expressions.operator = text("EXPRESSION_OPERATOR")
            .unwrap_or_else(|| std::mem::take(&mut expressions.operator));
        expressions.timezone = text("EXPRESSION_TIMEZONE");
        for (name, slot) in [
            (
                "EXPRESSION_MAX_PAYLOAD_LENGTH",
                &mut expressions.max_payload_length,
            ),
            ("EXPRESSION_MAX_DEPTH", &mut expressions.max_depth),
            ("EXPRESSION_MAX_CONDITIONS", &mut expressions.max_conditions),
            (
                "EXPRESSION_MAX_VALUES_PER_CONDITION",
                &mut expressions.max_values_per_condition,
            ),
            (
                "EXPRESSION_MAX_VALUE_LENGTH",
                &mut expressions.max_value_length,
            ),
        ] {
            if let Some(limit) = env.get(&key(name)) {
                *slot = limit;
            }
        }

        let limits = &mut filters.limits;
        for (name, slot) in [
            ("LIMIT_MAX_VALUES", &mut limits.max_values),
            ("LIMIT_MAX_VALUE_LENGTH", &mut limits.max_value_length),
            ("LIMIT_MAX_CONDITIONS", &mut limits.max_conditions),
            ("LIMIT_MAX_PAYLOAD_LENGTH", &mut limits.max_payload_length),
        ] {
            if let Some(limit) = env.get(&key(name)) {
                *slot = limit;
            }
        }

        let distinct = &mut config.distinct;
        for (name, slot) in [
            ("DISTINCT_FIELD_KEY", &mut distinct.request_keys.field),
            ("DISTINCT_FILTER_KEY", &mut distinct.request_keys.filter),
            ("DISTINCT_CURSOR_KEY", &mut distinct.request_keys.cursor),
            ("DISTINCT_ORDER_BY", &mut distinct.order_by),
            ("DISTINCT_VALUE_ALIAS", &mut distinct.value_alias),
        ] {
            if let Some(value) = text(name) {
                *slot = value;
            }
        }
        distinct.per_page = env
            .get(&key("DISTINCT_PER_PAGE"))
            .unwrap_or(distinct.per_page);
        config
    }

    /// Check the settings a request would only trip over later: the default operator of each
    /// filter, the targets of the operator aliases, the delimiter and separator, the time zone and
    /// the filter date patterns.
    ///
    /// A bad setting never widens a query: the filter that meets it answers
    /// [`Error::Configuration`](crate::Error::Configuration). Call this when the application boots
    /// to find it before a request does.
    ///
    /// # Errors
    /// [`Error::Configuration`](crate::Error::Configuration) naming the first bad setting.
    pub fn validate(&self) -> crate::Result<()> {
        use crate::{AdvancedFilter, Error, date_formats};
        use php_dates::PhpDatePattern;

        if self.delimiter() == self.separator() {
            return Err(Error::configuration(
                "filters.delimiter and filters.separator must differ.",
            ));
        }
        let filters = [
            AdvancedFilter::string(),
            AdvancedFilter::number(),
            AdvancedFilter::date(),
            AdvancedFilter::date_time(),
            AdvancedFilter::select(),
        ];
        for filter in &filters {
            filter.clone().config(self.clone()).default_operator()?;
        }
        for (alias, target) in &self.filters.operator_aliases {
            let target = target.to_lowercase();
            if !target.is_empty()
                && !filters
                    .iter()
                    .any(|filter| filter.operators().contains(&target.as_str()))
            {
                return Err(Error::configuration(format!(
                    "filters.operator_aliases: \"{alias}\" points to \"{target}\", which no filter has."
                )));
            }
        }
        if laravel::time::Timestamp::now()
            .in_tz(self.timezone())
            .is_err()
        {
            return Err(Error::configuration(format!(
                "Unknown timezone \"{}\".",
                self.timezone()
            )));
        }
        for kind in [
            date_formats::Kind::Date,
            date_formats::Kind::DateTime,
            date_formats::Kind::Month,
        ] {
            let format = date_formats::format(self, kind, date_formats::Purpose::Filter, None)?;
            PhpDatePattern::compile_strict(&format)?;
        }
        Ok(())
    }

    /// The configuration the application registered with [`service_provider`](crate::service_provider),
    /// after the application's own overrides; the defaults when the provider was not added or when called
    /// outside the application's context (a plain unit test, a task spawned with `tokio::spawn`).
    #[must_use]
    pub fn from_app() -> Self {
        if laravel::context::Context::current().is_none() {
            return Self::default();
        }
        laravel::config::config()
            .get::<Self>()
            .cloned()
            .unwrap_or_default()
    }
}
