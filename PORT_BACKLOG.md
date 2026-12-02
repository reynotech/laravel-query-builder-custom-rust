# Port backlog: reynotech/laravel-query-builder-custom -> reynotech-laravel-query-builder-custom

Source: the `src/` tree of [reynotech/laravel-query-builder-custom](https://github.com/reynotech/laravel-query-builder-custom),
on top of [spatie-laravel-query-builder](https://github.com/spatie/laravel-query-builder-rust) 0.1.0. This file is updated
with every change to the port.

**Legend:** done and tested · partial · pending · not ported (reason given)

Tests: the integration suite runs on MySQL 8.4 (`quay start tenancy-mysql`); `fail_closed`, `hardening` and `http_errors`
run on SQLite in memory and need no server (see the README). `differential` compares with the answers of the PHP package
(`tests/differential/oracle.php`), `mysql_isolation` and `mysql_plans` check concurrency and query plans. The date engine has its own crate,
[`php-dates`](https://github.com/reynotech/php-dates-rust), with 22 tests and a PHP 8.5 oracle.

## Next up

- **PostgreSQL** is not verified. Date and select filters bind text; native types need a server to test against.
  `tests/postgres.rs` is ready and has never run (`QUERY_BUILDER_CUSTOM_TEST_POSTGRES_URL`). Check there the statement
  cache too: `sqlx` keys it by SQL text, whatever type the request bound.
- **Statement types** (upstream): MySQL keeps the type of a number, boolean or date bound to a prepared statement. The
  filters here mark their own SQL, but `AllowedFilter::exact`/`operator` of `spatie-laravel-query-builder` bind a boolean
  for `true`/`false` and stay exposed (it should bind the word to the same statement, or mark it), as do
  `cursor_paginate` of `laravel-rust` (types from the request) and any application query. A fix for all of them belongs
  in the driver or framework: the parameter types in the statement cache key. Smaller, here: the number filter shares a
  statement between integers and decimals, which changes some answers for `in` with a negative member on an UNSIGNED
  column and for `between` on a DATETIME column.
- **`casts::dynamic`**: after `laravel-casts` 0.1.1 is published, in `Cargo.toml` change the dependency to
  `laravel-casts = { version = "0.1.1", optional = true }` and add the feature
  `casts-dynamic = ["casts", "laravel-casts/dynamic"]`. Checked on 2026-12-02 against the local 0.1.1 sources through
  `--config 'patch.crates-io.laravel-casts.path="..."'`: it builds, and
  `query_builder_custom::casts::dynamic::Caster` is reachable. Before the publish the manifest would not resolve.
- **Time zones**: date bounds are compared with stored values without conversion.
- **`.default()` and blank values**: `filter[x]=` annuls a default (number, date and `select_values` filters count it as
  not sent; string and `select()` compare with it). A filter cannot see that spatie has a default for it;
  `drop_empty_filters` keeps it, and a full fix belongs in `spatie-laravel-query-builder`.
- **Casts** (`DateCast`, `DateTimeCast`, `MongoDateCast`, `MongoDateTimeCast`): live in their own crate,
  [`laravel-casts`](https://crates.io/crates/laravel-casts) 0.1.0 ([repository](https://github.com/reynotech/laravel-casts-rust)),
  on top of `php-dates`. `DateCast` and `DateTimeCast` are done; the Mongo casts are not ported. The `casts` feature
  re-exports it and the service provider configures it from `Config::dates` at boot. The `schemaless` feature re-exports
  `laravel-schemaless-attributes`. Both are tested in `tests/integrations.rs`.
- **One crate, by decision.** A split into `filters`, `select` and a facade was built and reverted: `select` needs the
  filters' `Error`, `AdvancedFilter` and `QueryDefinition`, so it could not be used alone, and the split exposed internals.
  The date engine is the separate `php-dates` crate.
- **Published** as `reynotech-laravel-query-builder-custom` 0.1.0 on crates.io, repository `reynotech/laravel-query-builder-custom-rust`.

## Port status

| Status | PHP | Rust | Notes |
|---|---|---|---|
| done | `Filters/BaseAdvancedFilter` | `AdvancedFilter` | Operator parsing, aliases, defaults, list/range splitting, `A\|B` read whole, expression and condition dispatch. |
| done | `Filters/StringAdvancedFilter` | `AdvancedFilter::string()` | All operators. `LIKE` wildcards are escaped (deliberate difference). Tested on MySQL, JSON paths included; escaping also on SQLite. `filters.json_casts.string` (`CAST(.. AS CHAR)`) is not ported, by design (see the key matrix). The `Closure $query` constructor argument is dead code in PHP (assigned, never read), so there is nothing to port. |
| done | `Filters/NumberAdvancedFilter` | `AdvancedFilter::number()` | All operators. Non-numeric values are a 400. `filters.json_casts.number` is not ported, by design (see the key matrix). |
| done | `Filters/SelectAdvancedFilter` | `AdvancedFilter::select()` / `select_values()` | Allowed values enforced. An empty `in`/`nin` is a 400 (deliberate difference; PHP applies no filter). |
| done | `Filters/DateFilter`, `DateTimeFilter` | `AdvancedFilter::date()` / `date_time()` | Bounds on the bare column, checked against `DATE(col)` on DATE, DATETIME and TIMESTAMP, and `EXPLAIN` shows the index. Relative presets with a fixed "today" in tests. Unreadable values are a 400 and a date-time pattern without seconds covers the whole minute (deliberate differences). |
| done | `BooleanFilterExpression` | `BooleanFilterExpression` | Same grammar, limits and base64url encoding. |
| done | `SpatieV2FilterConditions` | `SpatieV2FilterConditions` | Same encoding. |
| partial | `SpatieV2FilterRequestAdapter` | `normalize` | Query-string data only; top-level filters unchanged. |
| done | `Exceptions/InvalidFilterOperator`, `InvalidFilterValue` | `Error`, `http_error` | Answered with status 400; faults of the application are 500. |
| done | `DateFormats` | `php_dates::formats`, `date_formats` | `format`, `frontend_config`, `to_dayjs`. Lives in the framework-free `php-dates` crate; `date_formats` resolves them against `Config`. |
| done | PHP date patterns | `php_dates::PhpDatePattern` | Every token of `format()` and `createFromFormat()`, tested against PHP 8.5. Filters read patterns with `compile_strict` and require the text to read back identically. |
| partial | `Traits/HasQueryDefinition` | `HasQueryDefinition` (trait on the model), `QueryDefinition`, `Field`, `Addons` | `Client::table_query_definition_filters("*")` returns `(filters, sorts)`. `queryFilters` + `queryAddons` + default addons from config. The array form (`queryDefinition()`, `tableQueryDefinitionAll`, `processFilters`) is not ported. |
| done | `Traits/Builders/DistinctValuesQueryBuilder` | `DistinctValues` | Page-based and cursor endpoints, `value_alias`, `order_by`, `pre_query`, `filterer`. Values keep their type; fields are authorized by addon and callback fields are opt-in (deliberate differences). `distinct.filter_separator` is not ported on purpose: in PHP it makes a search with a comma apply no filter (checked on PHP 8.5). |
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
| `has_query_definition.array_value_delimiter` | `Field::value_delimiter`, per callback field | partial: `bootHasQueryDefinition` sets it as the global delimiter of the query builder (filters, sorts, includes, fields, appends). Here that is `spatie_query_builder::Config::delimiter` (`,` by default); advanced filters split on `filters.separator` |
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
