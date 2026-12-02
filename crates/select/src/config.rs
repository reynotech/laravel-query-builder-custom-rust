use query_builder_filters::FilterKind;
use serde::{Deserialize, Serialize};

/// Settings of the distinct values endpoint: `distinct` in the PHP config.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DistinctConfig {
    /// Request parameter names.
    pub request_keys: DistinctKeys,
    /// Values per page of the cursor endpoint.
    pub per_page: u64,
    /// The filter that reads the search text.
    pub default_filterer: FilterKind,
    /// What the values are ordered by: `value`, the selected column.
    pub order_by: String,
}

impl Default for DistinctConfig {
    fn default() -> Self {
        Self {
            request_keys: DistinctKeys::default(),
            per_page: 50,
            default_filterer: FilterKind::String,
            order_by: "value".into(),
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

impl DistinctConfig {
    /// Read the `QUERY_BUILDER_CUSTOM_DISTINCT_*` defaults with Laravel's validated environment reader.
    ///
    /// Variables that are missing, empty or invalid keep the defaults of [`DistinctConfig::default`]. The filter kind
    /// has no variable: set it in code.
    ///
    /// | Setting | Variable |
    /// |---|---|
    /// | `request_keys.{field,filter,cursor}` | `QUERY_BUILDER_CUSTOM_DISTINCT_{FIELD_KEY,FILTER_KEY,CURSOR_KEY}` |
    /// | `per_page`, `order_by` | `QUERY_BUILDER_CUSTOM_DISTINCT_{PER_PAGE,ORDER_BY}` |
    pub fn from_env(env: &laravel::config::Env) -> Self {
        const P: &str = "QUERY_BUILDER_CUSTOM_";
        let mut distinct = Self::default();
        for (name, slot) in [
            ("DISTINCT_FIELD_KEY", &mut distinct.request_keys.field),
            ("DISTINCT_FILTER_KEY", &mut distinct.request_keys.filter),
            ("DISTINCT_CURSOR_KEY", &mut distinct.request_keys.cursor),
            ("DISTINCT_ORDER_BY", &mut distinct.order_by),
        ] {
            if let Some(value) = env.get::<String>(&format!("{P}{name}")) {
                *slot = value;
            }
        }
        distinct.per_page = env
            .get(&format!("{P}DISTINCT_PER_PAGE"))
            .unwrap_or(distinct.per_page);
        distinct
    }

    /// The settings the application registered with the package's service provider, after the application's own
    /// overrides; the defaults when the provider was not added or when called outside the application's context.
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
