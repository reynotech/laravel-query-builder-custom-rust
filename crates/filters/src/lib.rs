//! The core of the port of `reynotech/laravel-query-builder-custom` to Laravel for Rust: advanced string, number,
//! date and select filters, boolean expressions, the spatie v2 filter adapter and query definitions on the model, on
//! top of [`spatie-laravel-query-builder`](https://github.com/spatie/laravel-query-builder-rust).
//!
//! Most applications use the `reynotech-laravel-query-builder-custom` crate, which re-exports this one together with
//! the select helpers and the service provider.

mod boolean_expression;
mod config;
pub mod date_formats;
mod error;
mod filters;
mod query_definition;
mod spatie_v2;

pub use boolean_expression::{BooleanFilterExpression, Join as ExpressionJoin, Node};
pub use config::{
    Addon, App, BooleanExpressions, Config, Defaults, FilterKind, Filters,
    HasQueryDefinitionConfig, SpatieV2,
};
pub use error::{Error, Result};
#[doc(hidden)]
pub use filters::like_pattern;
pub use filters::{AdvancedFilter, DateSpec};
pub use php_dates::{DateConfig, DatePatterns, PhpDatePattern};
pub use query_definition::{
    Addons, Definition, Field, FiltersAndSorts, HasQueryDefinition, QueryDefinition,
};
pub use spatie_v2::{FilterCondition, Join as ConditionJoin, SpatieV2FilterConditions, normalize};
