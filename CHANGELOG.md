# Changelog

## 0.1.0

First release: a Rust port of [`reynotech/laravel-query-builder-custom`](https://github.com/reynotech/laravel-query-builder-custom)
on top of `spatie-laravel-query-builder`.

- String, number, date, date-time and select filters with one operator contract, `filter[field]=op|value`.
- Boolean expressions with nested `and`, `or` and `not`, and the opt-in `filter[field|op]` contract.
- `QueryDefinition` and `HasQueryDefinition`: declare a model's filters, sorts and addons once.
- `DistinctValues` (page and cursor endpoints, `value_alias`), `RemoteSelect` and `Selectable`.
- `Config` and `service_provider()`, read from `QUERY_BUILDER_CUSTOM_*` environment variables.
- Dates read and written with [`php-dates`](https://crates.io/crates/php-dates), checked against PHP 8.5.
- Features `casts` and `schemaless` re-export `laravel-casts` and `laravel-schemaless-attributes`.
- The port matrix against the PHP package, with what is not ported and why, is in `PORT_BACKLOG.md`.
