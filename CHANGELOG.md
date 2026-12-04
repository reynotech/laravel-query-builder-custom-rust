# Changelog

## 0.3.0 - 2026-12-03

### Breaking

- Requires `laravel-rust` and `laravel-rust-database` 0.2 (they were exactly 0.1.0), `laravel-casts` 0.2 and `laravel-schemaless-attributes` 0.3 for the `casts` and `schemaless` features.
- Fix: `Decimal::to_plain_string()`, which `laravel-rust` no longer has, is replaced by `Decimal::to_string()`.

## 0.2.0

Hardening release. Several requests that answered 200 now answer 400, and the public API changes: see "Breaking" before
upgrading.

### Breaking

- **An unreadable filter answers 400.** Before, these left the filter out and returned every row of the base query,
  also annulling a `.default()`:
  - a date that is not in the filter pattern (`31/02/2026`, ISO under `d/m/Y`), an unknown `relative` preset or month,
    and one bad member of `bw`, `bmy` or `in`;
  - an operator the column does not have, in the list form (`filter[x][]=paused`);
  - `in|` and `nin|` (now 400 on every kind; the string `in|` used to match nothing);
  - an empty or forged `spatie-v2` conditions marker, and objects or lists of the wrong shape;
  - a misspelt operator under a negated default operator.
- An empty string (`filter[x]=`) counts as not sent for number, date, date-time and `select_values` filters (unless `""`
  is an allowed value). Date filters did this in 0.1.1; **number and `select_values` answered 400 and now add no
  condition**. In every case a `.default()` of the query builder is not applied, because the key was sent:
  `drop_empty_filters` keeps it. String and `select()` filters compare with the empty text, as before.
- A list value is `[operator]` or `[operator, value]`; extra elements are a 400.
- `eq` and `neq` with a JSON `null` are `is null` and `is not null` (they compared with `''`). Text patterns reject null.
- `filter[x]=false` on a string filter searches the word `false` (it matched every row); `true` searches `true`. A select
  binds the word if allowed, else `1`/`0`. Number filters reject booleans.
- A `date_time` pattern without seconds covers the whole minute, hour or day, including the default `d/m/Y h:i a`.
- New limits on request values (`filters.limits`, remote search length). Boolean expression payloads are checked before
  decoding and also when sent as an object; a list written as one string counts its members.
- `DistinctValues` lists only the definition's fields unless `.addons(..)` names more, and not callback fields unless
  `Field::distinct_values(true)`. Values keep their type (numbers are no longer strings; they failed before). The cursor
  endpoint leaves NULL out. An unreadable `_fdist` is a 400.
- `DistinctValues::paginate` takes the cursor only from the `request` data you pass. A `_dcur` that was only in the
  current HTTP request is no longer read.
- `filters.limits.max_value_length` measures each member of an array list whole, so some lists answer 400 that did not.
- `Error` has new variants `Configuration` and, for settings, patterns, time zones, addon and column names, uses it
  (500) instead of `InvalidArgument` (400).
- A number written with an exponent past what a `DECIMAL` holds (`1e300`, `1e-300`) is a 400 on a plain column.
- `Filters` has a new public field, `limits`: code that builds it with a struct literal must add it (or use
  `..Default::default()`). Because of this and the changes above, publish this as 0.2.0, not as a patch.

### Added

- `http_error`: a query builder error as a `laravel::Error` with the right status. `query_builder_custom::Error` now
  keeps its status when propagated with `?`.
- `drop_empty_filters`, to treat blank request values as absent.
- `Config::validate`.
- `Field::distinct_values`, `Field::value_delimiter`, `DistinctValues::addons`, `RemoteSelect::max_search_length`.
- Tests that need no database server, a fuzz target and a CI workflow.
- MySQL tests of concurrent requests and of query plans, a differential test against the answers of the PHP package,
  benchmarks (`cargo bench --features sqlite --bench filters`) and PostgreSQL tests (ignored; never run).

### Fixed

- `%`, `_` and `\` in string filters and remote search are literal on SQLite too.
- `DistinctValues` no longer answers 500 on nullable, numeric, boolean or date columns.
- A filter's explicit `.config(..)` is no longer replaced by the definition's or by `DistinctValues`'.
- **Security: a filter could answer with the type of an earlier request** (MySQL; the prepared statement of a pooled
  connection keeps a number, boolean or date type and reads later text as it, across users and tenants).
  - A forged distinct cursor (`{"value":5}` on a text column) emptied the next pages of every user sharing the
    connection. Each cursor type now writes its own statement, and a cursor without exactly one readable value starts
    over.
  - A string or select filter compared numbers or dates (`eq|7` found `007`) after a number filter, a query of the
    application or a boolean of `AllowedFilter::exact` had written the same SQL. Every filter now marks its SQL with
    `and 1 = 1` (`and 1 = 1 and 1 = 1` for numbers), which changes no row.
  - After any fraction (`price eq|1.5`), a later `eq|9007199254740993` compared in double precision and found the row of
    `9007199254740992`. Numbers that are not an `i64` now bind as exact decimals, never as doubles, except on a JSON
    path.
  - Not fixable here: the statements of `AllowedFilter::exact`/`operator` themselves, and of the application. See
    "Prepared statements and binding types" in the README.
- **A distinct page could read an unchecked cursor** from the current HTTP request, when the crate refused the one in
  the data or the data had none: the framework reads the request's when it is given none. That cursor skipped the
  statement mark above.
- `max_value_length` was not applied to a long list member that held the separator (`["in", ["aaaa,aaaa"]]`), which is
  bound whole.
- `DistinctValues` writes a `DECIMAL` in plain notation, never `-1.000E-7` or `1E-10`, and a zero keeps its scale
  (`0.00` was listed as `0`).
- `lte`, `eq`, `bw`, `my` and `bmy` on 31/12/9999 include that day.
- A model that does not serialize in `RemoteSelect::paginate` is an error instead of `null` options.

### Maintenance

- `deny.toml` for `cargo deny check` (not published). `pin-project-lite` 0.2.18, yanked, is 0.2.19 in the lock files.
- The differential test pins the port's answer on every case that differs from PHP's.
- Documented: large integers on a JSON path compare in double precision.

### Performance

- `RemoteSelect`, `to_select_paginate` and `DistinctValues::select_paginate` run one query per page instead of two (no
  `count(*)`).

## 0.1.1

- Fix: a `Field` with an advanced filter (`Field::new(..).filter(AdvancedFilter::..)`) now receives the
  `QueryDefinition`'s config. Before, it used the default config, so with the `spatie-v2` adapter
  `filter[total|gte]=500` answered 400.
- Fix: `DistinctValues::new(&definition)` now starts from the definition's config (`value_alias`,
  `order_by`, `default_filterer`) instead of `Config::default()`. `.config(..)` still overrides it.
- Add: `QueryDefinition::settings()`, the definition's config.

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
