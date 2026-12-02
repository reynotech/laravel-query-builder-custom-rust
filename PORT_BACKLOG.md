# Port backlog: reynotech/laravel-query-builder-custom -> reynotech-laravel-query-builder-custom

Source: the `src/` tree of [reynotech/laravel-query-builder-custom](https://github.com/reynotech/laravel-query-builder-custom),
on top of [spatie-laravel-query-builder](https://github.com/spatie/laravel-query-builder-rust) 0.1.0. This file is updated
with every change to the port.

**Legend:** done and tested · partial · pending · not ported (reason given)

Tests: 59 integration tests in the main crate (61 with the features `casts` and `schemaless`) on MySQL 8.4 (`quay start tenancy-mysql`). The date engine has its own crate,
[`php-dates`](https://github.com/reynotech/php-dates-rust), with 22 tests and a PHP 8.5 oracle.

## Next up

- **Casts** (`DateCast`, `DateTimeCast`, `MongoDateCast`, `MongoDateTimeCast`): live in their own crate,
  [`laravel-casts`](https://crates.io/crates/laravel-casts) 0.1.0 ([repository](https://github.com/reynotech/laravel-casts-rust)),
  on top of `php-dates`. `DateCast` and `DateTimeCast` are done; the Mongo casts are not ported. The `casts` feature
  re-exports it and the service provider configures it from `Config::dates` at boot. The `schemaless` feature re-exports
  `laravel-schemaless-attributes`. Both are tested in `tests/integrations.rs`.
- **One crate, by decision.** A split into `filters`, `select` and a facade was built and reverted: `select` needs the
  filters' `Error`, `AdvancedFilter` and `QueryDefinition`, so it could not be used alone, and the split exposed internals.
  The date engine is the separate `php-dates` crate.
- **Not published and no GitHub repository yet.** The crate has `publish = false`.

## Port status

| Status | PHP | Rust | Notes |
|---|---|---|---|
| done | `Filters/BaseAdvancedFilter` | `AdvancedFilter` | Operator parsing, aliases, defaults, list/range splitting, `A\|B` read whole, expression and condition dispatch. |
| partial | `Filters/StringAdvancedFilter` | `AdvancedFilter::string()` | All operators. `LIKE` wildcards are escaped (deliberate difference). Tested on MySQL, JSON paths included, but `filters.json_casts.string` (`CAST(.. AS CHAR)`) is not ported. The `Closure $query` constructor argument is dead code in PHP (assigned, never read), so there is nothing to port. |
| partial | `Filters/NumberAdvancedFilter` | `AdvancedFilter::number()` | All operators. Non-numeric values are a 400. `filters.json_casts.number` not ported (see README). |
| done | `Filters/SelectAdvancedFilter` | `AdvancedFilter::select()` / `select_values()` | Allowed values enforced. |
| done | `Filters/DateFilter`, `DateTimeFilter` | `AdvancedFilter::date()` / `date_time()` | Bounds on the bare column, checked against `DATE(col)` on DATE, DATETIME and TIMESTAMP, and `EXPLAIN` shows the index. Relative presets with a fixed "today" in tests. |
| done | `BooleanFilterExpression` | `BooleanFilterExpression` | Same grammar, limits and base64url encoding. |
| done | `SpatieV2FilterConditions` | `SpatieV2FilterConditions` | Same encoding. |
| partial | `SpatieV2FilterRequestAdapter` | `normalize` | Query-string data only; top-level filters unchanged. |
| done | `Exceptions/InvalidFilterOperator`, `InvalidFilterValue` | `Error` | Answered with status 400. |
| done | `DateFormats` | `php_dates::formats`, `date_formats` | `format`, `frontend_config`, `to_dayjs`. Lives in the framework-free `php-dates` crate; `date_formats` resolves them against `Config`. |
| done | PHP date patterns | `php_dates::PhpDatePattern` | Every token of `format()` and `createFromFormat()`, tested against PHP 8.5. Filters read patterns with `compile_strict` and require the text to read back identically. |
| partial | `Traits/HasQueryDefinition` | `HasQueryDefinition` (trait on the model), `QueryDefinition`, `Field`, `Addons` | `Client::table_query_definition_filters("*")` returns `(filters, sorts)`. `queryFilters` + `queryAddons` + default addons from config. The array form (`queryDefinition()`, `tableQueryDefinitionAll`, `processFilters`) is not ported. |
| partial | `Traits/Builders/DistinctValuesQueryBuilder` | `DistinctValues` | Page-based and cursor endpoints. Values are text. The value alias is fixed (`distinct.value_alias` not ported). `distinct.filter_separator` not ported: PHP splits and trims the search text on it before the filter; here the filter parses `op\|a,b` itself (see the matrices below). |
| done | `RemoteSelect` | `RemoteSelect`, `RemoteSelectRequest` | Search columns (an empty one is rejected, as in PHP), page, selector. |
| done | `Traits/Selectable/*`, builder macros | `Selectable`, `selectable::*`, `SelectableQuery` | A trait replaces method-name lookup; `Client::query().to_select(..)` mirrors the builder macros. |
| not ported | `Casts/*` | crate [`laravel-casts`](https://crates.io/crates/laravel-casts) | Separate crate. `DateCast`, `DateTimeCast` done there; Mongo casts not ported. |
| done | `QueryBuilderCustomServiceProvider` | `service_provider()`, `Config::from_env`, `Config::from_app` | Built with spatie-laravel-package-tools 0.1.2. `Config` is nested, so it is built with `.config(..)` instead of `#[derive(Section)]`, as that crate's usage guide advises for custom types. |
| not ported | `scripts/bump-version.sh`, `composer release` | | Composer-specific release flow. |
| not ported | `config/query_builder_custom.php` publish tag | | There is no config file in the Rust framework: environment variables and `with_config`. |

## Configuration keys

Every key of `config/query_builder_custom.php`, checked against the Rust `Config`.

| PHP key | Rust | Status |
|---|---|---|
| `dates.{date,dateTime,month}`, `dates.value.*`, `dates.filter.*` | `dates.*` | done |
| `filters.delimiter`, `filters.separator` | `filters.delimiter`, `filters.separator` | done |
| `filters.defaults.{string,number,date,datetime,select}` | `filters.defaults.*` | done |
| `filters.operator_aliases` | `filters.operator_aliases` | done |
| `filters.spatie_v2.enabled` | `filters.spatie_v2.enabled` | done |
| `filters.boolean_expressions.*` | `filters.boolean_expressions.*` | done |
| `filters.json_casts.string`, `filters.json_casts.number` | none | **not ported**: the query builder reads JSON paths itself, so a cast type is not configurable |
| top-level `filter_delimiter`, `filter_separator` (legacy fallbacks) | none | not ported: only read when the nested key is missing |
| `distinct.request_keys.*`, `per_page`, `order_by`, `default_filterer` | `distinct.*` | done |
| `distinct.value_alias` | fixed to `value` | **not ported** |
| `distinct.filter_separator` | none | **not ported** |
| `has_query_definition.addons.*` (`enabled`, `fields`, `filter`, `sort`) | `has_query_definition.addons.*` | done |
| `has_query_definition.array_value_delimiter` | none | not ported: belongs to the array form of `queryDefinition()` |
| `casts.*` | crate `laravel-casts` | out of this crate |

## Public API

Every `public` and `protected` method of `src/`, except the casts.

| PHP | Rust | Status |
|---|---|---|
| `BooleanFilterExpression::{encode, fromEncoded, fromPayload}` | `encode`, `from_encoded`, `from_payload` | done |
| `BooleanFilterExpression::root()` | none (the root is private) | **not exposed** |
| `DateFormats::{format, frontendConfig, toDayjs}` | `php_dates::formats::{format, frontend_config, to_dayjs}` | done |
| `SpatieV2FilterConditions::{all, encode, fromEncoded}` | `all`, `encode`, `from_encoded` | done |
| `SpatieV2FilterRequestAdapter::normalize` | `normalize` | partial (query-string data only) |
| `BaseAdvancedFilter::__invoke` and the protected helpers | `AdvancedFilter::apply` and private functions | done |
| `{String,Number,Select,Date}Filter::getFilters`, `processQuery` | `AdvancedFilter::operators`, `apply` | done |
| `DateFilter::__construct($format, $monthFormat)` | `AdvancedFilter::date_with`, `date_time_with` | done |
| `RemoteSelect::paginate` | `RemoteSelect::paginate`, `paginate_selectable` | done |
| `RemoteSelect::requestValues` | `RemoteSelectRequest::from_value`, `from_query` | done |
| `RemoteSelect::paginatorResponse` | none | not ported: it wraps a Laravel paginator; `RemoteSelectPage` is the payload |
| `hasDistinctValues`, `paginate` (`_dist`), `distinctSelectPaginate` | `DistinctValues::new`, `paginate`, `select_paginate` | done (see the `distinct.*` keys above) |
| `Selectable::{newCollection, scopeToSelectPaginate}` | `SelectableQuery::to_select_paginate` | done |
| `SelectableCollection::{toSelect, toSelectSingle, toDataContentAttribute}` | `selectable::{to_select, to_select_single, to_data_content}` | done |
| `SelectableCollection::toSelectArray` | `selectable::to_select(models, None)` | done (same output, no separate name) |
| `HasQueryDefinition::{tableQueryDefinitionFilters, tableQueryDefinitionSorts, tableQueryDefinitionFiltersNew}` | `table_query_definition_filters`, `QueryDefinition::build` | done |
| `HasQueryDefinition::getQueryDefinitionInternalName`, `processInternalName` | `QueryDefinition::internal_name`, `column` | done |
| `HasQueryDefinition::{tableQueryDefinitionAll, tableQueryDefinition, tableQueryDefinitions, processFilters, processSorts, queryDefinitionsFromArray}` | none | not ported: the array form, replaced by `Field` and `QueryDefinition` |
| `HasQueryDefinition::{bootHasQueryDefinition, newEloquentBuilder}` | none | not applicable: Eloquent mechanics |
| `QueryBuilderCustomServiceProvider::{register, boot}` | `service_provider()` | done |
