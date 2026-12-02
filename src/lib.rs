//! Port of `reynotech/laravel-query-builder-custom` to Laravel for Rust, on top of
//! [`spatie-laravel-query-builder`](https://github.com/spatie/laravel-query-builder-rust).
//!
//! This crate re-exports the two crates it is made of, and registers them with Laravel:
//!
//! - [`query_builder_filters`]: the filters, boolean expressions, the spatie v2 adapter and query definitions.
//! - [`query_builder_select`]: distinct values, remote select and selectable models.
//!
//! Dates come from [`php-dates`](https://crates.io/crates/php-dates).

pub use query_builder_filters::*;
pub use query_builder_select::*;

/// Register the package with Laravel, defined once with
/// [`spatie-laravel-package-tools`](https://crates.io/crates/spatie-laravel-package-tools).
///
/// Add it with `Application::configure().with_providers(|providers| providers.add(query_builder_custom::service_provider()))`.
/// It sets two configuration sections from the `QUERY_BUILDER_CUSTOM_*` environment variables, before the
/// application's own configuration, which can override any field: [`Config`] (filters, dates, definitions; see
/// [`Config::from_env`]) and [`DistinctConfig`] (the distinct values endpoint; see [`DistinctConfig::from_env`]), as in
/// `with_config(|config, _| config.section_mut::<Config>().filters.delimiter = "::".into())`.
///
/// Read the results with [`Config::from_app`] and [`DistinctConfig::from_app`], and give them to filters with
/// [`AdvancedFilter::config`] and to [`DistinctValues`] with [`DistinctValues::config`] and [`DistinctValues::settings`].
pub fn service_provider() -> spatie_package_tools::Package {
    spatie_package_tools::Package::new("query-builder-custom").config(|config, env| {
        config.set(Config::from_env(env));
        config.set(DistinctConfig::from_env(env));
    })
}
