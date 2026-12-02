# Port backlog: reynotech/laravel-query-builder-custom -> reynotech-laravel-query-builder-custom

Source: the `src/` tree of [reynotech/laravel-query-builder-custom](https://github.com/reynotech/laravel-query-builder-custom),
on top of [spatie-laravel-query-builder](https://github.com/spatie/laravel-query-builder-rust) 0.1.0. This file is updated
with every change to the port.

**Legend:** done and tested · partial · pending · not ported (reason given)

Tests: 60 integration tests in the main crate (66 with the features `casts` and `schemaless`) on MySQL 8.4 (`quay start tenancy-mysql`). The date engine has its own crate,
[`php-dates`](https://github.com/reynotech/php-dates-rust), with 22 tests and a PHP 8.5 oracle.

## Next up

- **Casts** (`DateCast`, `DateTimeCast`, `MongoDateCast`, `MongoDateTimeCast`): live in their own crate,
  [`laravel-casts`](https://crates.io/crates/laravel-casts) 0.1.0 ([repository](https://github.com/reynotech/laravel-casts-rust)),
  on top of `php-dates`. `DateCast` and `DateTimeCast` are done; the Mongo casts are not ported. The `casts` feature
  re-exports it and the service provider configures it from `Config::dates` at boot. The `schemaless` feature re-exports
  `laravel-schemaless-attributes`. Both are tested in `tests/integrations.rs`. Beyond the PHP package, `Field::column` picks a filter from the
  column type (`DateCast` is whole days, `DateTimeCast` date and time, a cast with its own pattern reads that pattern)
  and `Field::schemaless` allows dot-notation filters on the keys of a `Schemaless` column (`tests/field_types.rs`).
- **One crate, by decision.** A split into `filters`, `select` and a facade was built and reverted: `select` needs the
  filters' `Error`, `AdvancedFilter` and `QueryDefinition`, so it could not be used alone, and the split exposed internals.
  The date engine is the separate `php-dates` crate.
- **Not published and no GitHub repository yet.** The crate has `publish = false`.

## Port status

| Status | PHP | Rust | Notes |
|---|---|---|---|
| done | `Filters/BaseAdvancedFilter` | `AdvancedFilter` | Operator parsing, aliases, defaults, list/range splitting, `A\|B` read whole, expression and condition dispatch. |
| done | `Filters/StringAdvancedFilter` | `AdvancedFilter::string()` | All operators. `LIKE` wildcards are escaped (deliberate difference). Tested on MySQL, JSON paths included. `filters.json_casts.string` (`CAST(.. AS CHAR)`) is not ported, by design (see the key matrix). The `Closure $query` constructor argument is dead code in PHP (assigned, never read), so there is nothing to port. |
| done | `Filters/NumberAdvancedFilter` | `AdvancedFilter::number()` | All operators. Non-numeric values are a 400. `filters.json_casts.number` is not ported, by design (see the key matrix). |
| done | `Filters/SelectAdvancedFilter` | `AdvancedFilter::select()` / `select_values()` | Allowed values enforced. |
| done | `Filters/DateFilter`, `DateTimeFilter` | `AdvancedFilter::date()` / `date_time()` | Bounds on the bare column, checked against `DATE(col)` on DATE, DATETIME and TIMESTAMP, and `EXPLAIN` shows the index. Relative presets with a fixed "today" in tests. |
| done | `BooleanFilterExpression` | `BooleanFilterExpression` | Same grammar, limits and base64url encoding. |
| done | `SpatieV2FilterConditions` | `SpatieV2FilterConditions` | Same encoding. |
| partial | `SpatieV2FilterRequestAdapter` | `normalize` | Query-string data only; top-level filters unchanged. |
| done | `Exceptions/InvalidFilterOperator`, `InvalidFilterValue` | `Error` | Answered with status 400. |
| done | `DateFormats` | `php_dates::formats`, `date_formats` | `format`, `frontend_config`, `to_dayjs`. Lives in the framework-free `php-dates` crate; `date_formats` resolves them against `Config`. |
| done | PHP date patterns | `php_dates::PhpDatePattern` | Every token of `format()` and `createFromFormat()`, tested against PHP 8.5. Filters read patterns with `compile_strict` and require the text to read back identically. |
| partial | `Traits/HasQueryDefinition` | `HasQueryDefinition` (trait on the model), `QueryDefinition`, `Field`, `Addons` | `Client::table_query_definition_filters("*")` returns `(filters, sorts)`. `queryFilters` + `queryAddons` + default addons from config. The array form (`queryDefinition()`, `tableQueryDefinitionAll`, `processFilters`) is not ported. |
| done | `Traits/Builders/DistinctValuesQueryBuilder` | `DistinctValues` | Page-based and cursor endpoints, `value_alias`, `order_by`, `pre_query`, `filterer`. Values are text. `distinct.filter_separator` is not ported on purpose: in PHP it makes a search with a comma apply no filter (checked on PHP 8.5). |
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
| `filters.json_casts.string`, `filters.json_casts.number` | none | **not ported, by design**: the typed query builder has no `CAST` and `db::raw!` takes SQL fixed at compile time, so a cast type from configuration cannot be written. JSON paths compare as text (a number is bound as a number) |
| top-level `filter_delimiter`, `filter_separator` (legacy fallbacks) | `QUERY_BUILDER_CUSTOM_FILTER_DELIMITER`, `..._FILTER_SEPARATOR` | not applicable: they only back up an old flat config file, and the environment variables carry the same names |
| `distinct.request_keys.*`, `per_page`, `order_by`, `default_filterer`, `value_alias` | `distinct.*` | done |
| `distinct.filter_separator` | none | not ported, **on purpose**: with a comma in the search text PHP builds `[operator, value]` from the parts and applies no filter (every value comes back). Here the text goes whole to the filter, and `in\|a,b` is a list |
| `has_query_definition.addons.*` (`enabled`, `fields`, `filter`, `sort`) | `has_query_definition.addons.*` | done |
| `has_query_definition.array_value_delimiter` | none | not ported: belongs to the array form of `queryDefinition()` |
| `casts.*` | crate `laravel-casts` | out of this crate |

## Public API

Every `public` and `protected` method of `src/`, except the casts.

| PHP | Rust | Status |
|---|---|---|
| `BooleanFilterExpression::{encode, fromEncoded, fromPayload}` | `encode`, `from_encoded`, `from_payload` | done |
| `BooleanFilterExpression::root()` | `root()` | done |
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
