//! Select helpers of the port of `reynotech/laravel-query-builder-custom`: the distinct values of an allowed filter,
//! remote select pages and models that know how to appear in a select. They build on the
//! [`query_builder_filters`] crate.
//!
//! Most applications use the `reynotech-laravel-query-builder-custom` crate, which re-exports this one.

mod config;
mod distinct;
mod remote_select;
pub mod selectable;

pub use config::{DistinctConfig, DistinctKeys};
pub use distinct::{DistinctCursorPage, DistinctValues};
pub use remote_select::{RemoteOption, RemoteSelect, RemoteSelectPage, RemoteSelectRequest};
pub use selectable::{Selectable, SelectableQuery};
