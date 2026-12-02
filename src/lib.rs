//! Port of `reynotech/laravel-query-builder-custom` to Laravel for Rust, on top of
//! [`spatie-laravel-query-builder`](https://github.com/spatie/laravel-query-builder-rust).

mod boolean_expression;
mod config;
pub mod date_formats;
mod distinct;
mod error;
mod field_type;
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
pub use field_type::FieldType;
#[cfg(feature = "schemaless")]
pub use field_type::{JsonColumn, JsonFields};
pub use filters::{AdvancedFilter, DateSpec};
/// The model casts, with the feature `casts`: [`laravel-casts`](https://crates.io/crates/laravel-casts).
///
/// The service provider gives them the `dates` section of [`Config`] when the application boots.
#[cfg(feature = "casts")]
pub use laravel_casts as casts;
pub use php_dates::{DateConfig, DatePatterns, PhpDatePattern};
pub use query_definition::{
    Addons, Definition, Field, FiltersAndSorts, HasQueryDefinition, QueryDefinition,
};
pub use remote_select::{RemoteOption, RemoteSelect, RemoteSelectPage, RemoteSelectRequest};
/// A JSON column read and written with dot paths, with the feature `schemaless`:
/// [`laravel-schemaless-attributes`](https://crates.io/crates/laravel-schemaless-attributes).
#[cfg(feature = "schemaless")]
pub use schemaless_attributes as schemaless;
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
/// With the feature `casts`, it also configures the date casts from [`Config::dates`] at boot.
///
/// Read the result with [`Config::from_app`] and give it to filters with [`AdvancedFilter::config`].
pub fn service_provider() -> spatie_package_tools::Package {
    let package =
        spatie_package_tools::Package::new("query-builder-custom").config(|config, env| {
            config.set(Config::from_env(env));
        });
    #[cfg(feature = "casts")]
    let package = package.boot(|app| async move {
        // The casts read their patterns from one process-wide setting, filled from the same
        // `dates` section the filters use, after the application's own overrides.
        let dates = app.config().section::<Config>().dates.clone();
        Ok(laravel_casts::configure(dates)?)
    });
    package
}
