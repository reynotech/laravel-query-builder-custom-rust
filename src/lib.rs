//! Port of `reynotech/laravel-query-builder-custom` to Laravel for Rust, on top of
//! [`spatie-laravel-query-builder`](https://github.com/spatie/laravel-query-builder-rust).

mod boolean_expression;
mod config;
pub mod date_formats;
mod distinct;
mod error;
mod filters;
mod query_definition;
mod remote_select;
pub mod selectable;
mod spatie_v2;

pub use boolean_expression::{BooleanFilterExpression, Join as ExpressionJoin, Node};
pub use config::{
    Addon, App, BooleanExpressions, Config, Defaults, Distinct, DistinctKeys, FilterKind, Filters,
    HasQueryDefinitionConfig, SpatieV2,
};
pub use distinct::{DistinctCursorPage, DistinctValues};
pub use error::{Error, Result};
pub use filters::{AdvancedFilter, DateSpec};
pub use php_dates::{DateConfig, DatePatterns, PhpDatePattern};
pub use query_definition::{
    Addons, Definition, Field, FiltersAndSorts, HasQueryDefinition, QueryDefinition,
};
pub use remote_select::{RemoteOption, RemoteSelect, RemoteSelectPage, RemoteSelectRequest};
pub use selectable::{Selectable, SelectableQuery};
pub use spatie_v2::{FilterCondition, Join as ConditionJoin, SpatieV2FilterConditions, normalize};

/// Register the package with Laravel, defined once with
/// [`spatie-laravel-package-tools`](https://crates.io/crates/spatie-laravel-package-tools).
///
/// Add it with `Application::configure().with_providers(|providers| providers.add(query_builder_custom::service_provider()))`.
/// It sets the [`Config`] section from the `QUERY_BUILDER_CUSTOM_*` environment variables (see
/// [`Config::from_env`]) before the application's own configuration, which can override any field with
/// `with_config(|config, _| config.section_mut::<Config>().filters.delimiter = "::".into())`.
///
/// Read the result with [`Config::from_app`] and give it to filters with [`AdvancedFilter::config`].
pub fn service_provider() -> spatie_package_tools::Package {
    spatie_package_tools::Package::new("query-builder-custom").config(|config, env| {
        config.set(Config::from_env(env));
    })
}
