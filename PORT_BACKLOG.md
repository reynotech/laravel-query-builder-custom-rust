# Port backlog: reynotech/laravel-query-builder-custom -> reynotech-laravel-query-builder-custom

Source: the `src/` tree of [reynotech/laravel-query-builder-custom](https://github.com/reynotech/laravel-query-builder-custom),
on top of [spatie-laravel-query-builder](https://github.com/spatie/laravel-query-builder-rust) 0.1.0. This file is updated
with every change to the port.

**Legend:** done and tested · partial · pending · not ported (reason given)

Tests: 54 integration tests in the facade crate, run on MySQL 8.4 (`quay start tenancy-mysql`). The date engine has its own crate,
[`php-dates`](https://github.com/reynotech/php-dates-rust), with 22 tests and a PHP 8.5 oracle.

## Next up

- **Casts** (`DateCast`, `DateTimeCast`, `MongoDateCast`, `MongoDateTimeCast`): live in their own crate,
  [`laravel-casts`](https://crates.io/crates/laravel-casts) 0.1.0 ([repository](https://github.com/reynotech/laravel-casts-rust)),
  on top of `php-dates`, because they store attributes and do not query them. `DateCast` and `DateTimeCast` are done; the
  Mongo casts are not ported. This workspace does not depend on it.
- **Not published and no GitHub repository yet.** All three crates have `publish = false`.

## Layout

A workspace of three crates, split by responsibility:

| Crate | Holds |
|---|---|
| `reynotech-laravel-query-builder-custom` (facade) | Re-exports both crates and `service_provider()`. The integration tests live here. |
| `…-filters` (`crates/filters`) | `AdvancedFilter`, boolean expressions, the spatie v2 adapter, `HasQueryDefinition`, `Config`, `Error`, `date_formats`. |
| `…-select` (`crates/select`) | `DistinctValues`, `RemoteSelect`, `Selectable`, `DistinctConfig`. Depends on the filters crate. |

The date engine is the separate `php-dates` crate and the casts are the separate `laravel-casts` crate. `Config` is split by section:
`Config` (filters, dates, definitions) and `DistinctConfig`, each with its own `from_env` and `from_app`.

## Port status

| Status | PHP | Rust | Notes |
|---|---|---|---|
| done | `Filters/BaseAdvancedFilter` | `AdvancedFilter` | Operator parsing, aliases, defaults, list/range splitting, `A\|B` read whole, expression and condition dispatch. |
| done | `Filters/StringAdvancedFilter` | `AdvancedFilter::string()` | All operators. `LIKE` wildcards are escaped (deliberate difference). Tested on MySQL, JSON paths included. |
| partial | `Filters/NumberAdvancedFilter` | `AdvancedFilter::number()` | All operators. Non-numeric values are a 400. `filters.json_casts` not ported (see README). |
| done | `Filters/SelectAdvancedFilter` | `AdvancedFilter::select()` / `select_values()` | Allowed values enforced. |
| done | `Filters/DateFilter`, `DateTimeFilter` | `AdvancedFilter::date()` / `date_time()` | Bounds on the bare column, checked against `DATE(col)` on DATE, DATETIME and TIMESTAMP, and `EXPLAIN` shows the index. Relative presets with a fixed "today" in tests. |
| done | `BooleanFilterExpression` | `BooleanFilterExpression` | Same grammar, limits and base64url encoding. |
| done | `SpatieV2FilterConditions` | `SpatieV2FilterConditions` | Same encoding. |
| partial | `SpatieV2FilterRequestAdapter` | `normalize` | Query-string data only; top-level filters unchanged. |
| done | `Exceptions/InvalidFilterOperator`, `InvalidFilterValue` | `Error` | Answered with status 400. |
| done | `DateFormats` | `php_dates::formats`, `date_formats` | `format`, `frontend_config`, `to_dayjs`. Lives in the framework-free `php-dates` crate; `date_formats` resolves them against `Config`. |
| done | PHP date patterns | `php_dates::PhpDatePattern` | Every token of `format()` and `createFromFormat()`, tested against PHP 8.5. Filters read patterns with `compile_strict` and require the text to read back identically. |
| partial | `Traits/HasQueryDefinition` | `HasQueryDefinition` (trait on the model), `QueryDefinition`, `Field`, `Addons` | `Client::table_query_definition_filters("*")` returns `(filters, sorts)`. `queryFilters` + `queryAddons` + default addons from config. The array form (`queryDefinition()`, `tableQueryDefinitionAll`, `processFilters`) is not ported. |
| partial | `Traits/Builders/DistinctValuesQueryBuilder` | `DistinctValues` | Page-based and cursor endpoints. Values are text. The value alias is fixed. |
| done | `RemoteSelect` | `RemoteSelect`, `RemoteSelectRequest` | Search columns, page, selector. |
| done | `Traits/Selectable/*`, builder macros | `Selectable`, `selectable::*`, `SelectableQuery` | A trait replaces method-name lookup; `Client::query().to_select(..)` mirrors the builder macros. |
| not ported | `Casts/*` | crate [`laravel-casts`](https://crates.io/crates/laravel-casts) | Separate crate (persistence, not querying). `DateCast`, `DateTimeCast` done there; Mongo casts not ported. |
| done | `QueryBuilderCustomServiceProvider` | `service_provider()`, `Config::from_env`, `Config::from_app` | Built with spatie-laravel-package-tools 0.1.2. `Config` is nested, so it is built with `.config(..)` instead of `#[derive(Section)]`, as that crate's usage guide advises for custom types. |
| not ported | `scripts/bump-version.sh`, `composer release` | | Composer-specific release flow. |
| not ported | `config/query_builder_custom.php` publish tag | | There is no config file in the Rust framework: environment variables and `with_config`. |
