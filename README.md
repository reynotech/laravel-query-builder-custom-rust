# reynotech-laravel-query-builder-custom

A Rust port of [`reynotech/laravel-query-builder-custom`](https://github.com/reynotech/laravel-query-builder-custom)
for [Laravel for Rust](https://laravel.com/rust). It extends
[`spatie-laravel-query-builder`](https://github.com/spatie/laravel-query-builder-rust) with:

- Advanced **string, number, date, date-time and select filters** with one operator contract: `filter[field]=op|value`.
- **Boolean expressions** with nested `and`, `or` and `not`, validated per allowed field.
- An opt-in **`filter[field|op]` request contract** (the `spatie-v2` adapter).
- A **query definition** type that declares a model's filters, sorts and addons once.
- **Distinct values** and **remote select** pages for async selects and filter dropdowns.
- **Selectable** helpers that shape models into select-friendly payloads.
- A shared **PHP/Day.js date format contract** for the frontend.

Every filter turns a request value into one typed `Condition` of the framework's query builder. There is no SQL text
and no `whereRaw`: column names are quoted by the query builder, values are bound parameters.

## Requirements

- Rust 1.99 or later (edition 2024)
- `laravel-rust` 0.2 and `spatie-laravel-query-builder` 0.1.1 or later
- Databases:
  - **MySQL** is the reference: the integration suite runs on it.
  - **SQLite**: the in-memory tests cover the filters, distinct values, remote select and error responses.
  - **PostgreSQL**: only compiled, never run. Date and select filters bind their values as text, which PostgreSQL does
    not compare with `date`, `timestamp`, integer or boolean columns, so expect those to fail there. See also
    [Prepared statements and binding types](#prepared-statements-and-binding-types).

## Installation

```toml
[dependencies]
reynotech-laravel-query-builder-custom = "0.3"
spatie-laravel-query-builder = "0.1.1"
laravel = { package = "laravel-rust", version = "0.2", features = ["database-mysql"] }
```

The package does not pick a database driver. Your application chooses it on its own `laravel` dependency.

```rust
use query_builder_custom::{AdvancedFilter, Config};
```

### Optional features

The sister crates are re-exported, so one dependency brings what the PHP package has in one:

| Feature | Re-exports | What it adds |
|---|---|---|
| `casts` | [`laravel-casts`](https://crates.io/crates/laravel-casts) as `query_builder_custom::casts` | `DateCast`, `DateTimeCast`. The service provider configures them from the `dates` section of `Config` at boot, so the casts and the date filters share one set of formats. That setting of `laravel-casts` is process-wide: two applications in one process overwrite each other's, and a `Config` given to one filter does not change the casts. |
| `schemaless` | [`laravel-schemaless-attributes`](https://crates.io/crates/laravel-schemaless-attributes) as `query_builder_custom::schemaless` | `Schemaless`, a JSON column read and written with dot paths. |

```toml
reynotech-laravel-query-builder-custom = { version = "0.2", features = ["casts", "schemaless"] }
```

The date engine, [`php-dates`](https://crates.io/crates/php-dates), is always a dependency.

## Quick start

```rust
use query_builder_custom::{AdvancedFilter, http_error};
use spatie_query_builder::{QueryBuilder, QueryBuilderRequest};

async fn clients(request: laravel::http::Request) -> laravel::Result<laravel::http::Json<Vec<Client>>> {
    let request = QueryBuilderRequest::from_request(&request).map_err(http_error)?;
    let clients = QueryBuilder::new(Client::query(), request)
        .allowed_filters([
            AdvancedFilter::string().allowed("name"),
            AdvancedFilter::number().allowed_as("score", "clients.score"),
            AdvancedFilter::date().allowed("created_at"),
            AdvancedFilter::select_values(["active", "paused"]).allowed("status"),
        ])
        .allowed_sorts(["name", "score"])
        .get()
        .await
        .map_err(http_error)?; // 400 for the request, 500 for the server: see Errors
    Ok(laravel::http::Json(clients))
}
```

```txt
GET /clients?filter[name]=con|Ali&filter[score]=gte|10&filter[status]=in|active,paused
```

`AdvancedFilter::allowed(name)` filters the column of the same name. `allowed_as(name, internal)` maps the public name to
a trusted column: `table.column`, or a JSON path such as `meta->label`.

Filters need no list splitting from the query builder: `allowed` turns it off, because the delimiter belongs to the
operator.

## Filters

A filter value is `operator|value`. The delimiter (`|`) and the list separator (`,`) are configurable. Without an
operator the value is read with the filter's default operator. Text that contains the delimiter but does not start with
an operator of the filter, such as `A|B`, is read whole with the default operator. If that default is a negation
(`ncon`, `neq`, ...), a string or select filter answers 400 instead: a misspelt operator would keep almost every row.

The value may also be a list `[operator]` or `[operator, value]` (`filter[score][]=gte&filter[score][]=10`). It is not
a list of values: for several values send `in|a,b`.

### Invalid and empty values

A value reaching a filter becomes a condition or a **400**. Something unreadable is never dropped, so it cannot widen a
listing or annul a `.default()`. A filter the request does not send is not called.

The one exception is the **empty string**, which a frontend sends for a blank box: a number, date, date-time or
`select_values` filter counts `filter[x]=` as **not sent** and adds no condition. A string or `select()` filter can
compare with it, and does.

These are 400 for every kind that has the operator: an operator the column does not have in a list, expression or
`filter[field|op]` key; a list with no or more than two elements; an object; a range (`bw`, `bmy`) with three values; an
empty list (`in|`, `nin|`, `["in", []]`); a value over the [limits](#limits); a value that cannot be read (not a number,
not a date, not an allowed select value).

Empty values:

| Sent | `string` | `number` | `select()` | `select_values` | `date`, `date_time` |
|---|---|---|---|---|---|
| `filter[x]=` | `like '%%'`: every non-NULL value | not sent | `= ''` | not sent (`= ''` if `""` is allowed) | not sent |
| `eq\|` / `neq\|` | `= ''` / `<> ''` | 400 | `= ''` / `<> ''` | 400, unless `""` is allowed | 400 |
| `con\|`, `bw\|`, `ew\|` | `like '%%'` | 400 | the whole text, with the default operator | 400 | 400 |
| `ncon\|`, `nbw\|`, `new\|` | matches no row | 400 | the whole text, with the default operator | 400 | 400 |
| `in\|`, `nin\|` | 400 | 400 | 400 | 400 | 400 |
| `null\|`, `nnull\|` | null or empty, or neither | `is [not] null` | `is [not] null` | `is [not] null` | `is [not] null` |

Only the empty string itself counts as not sent. These stay 400 where the table says so, or for every kind:
`filter[x][]=` (a list), `eq|`, `gte|`, `in|`, `nin|`, `["eq", ""]`, `filter[x|gte]=`, an expression condition with `""`,
and a value of spaces. With the `filter[field|op]` adapter, a blank `filter[x]=` sent next to keyed conditions is left
out and the others apply.

**A blank value annuls a `.default()`, for every kind.** The query builder applies a default only when the key is absent,
and a filter cannot see that it has one. A number, date or `select_values` filter then adds no condition at all, so
`filter[day]=` returns what the default would have left out. Do not use `.default()` as a restriction a client must not
remove: put that in the base query. To keep the default, drop blank values before building the query:

```rust
use query_builder_custom::drop_empty_filters;

let request = drop_empty_filters(&request, &spatie_config.parameters)?; // before `normalize`, if you use it
```

It removes `""`, null, and lists or objects holding nothing else, for every filter (string and `select()` too); `eq|`
stays. The query builder itself drops a JSON `null` or `[]` (possible only when you build the request from JSON) before
any filter runs, and does not apply the default then.

`null` and booleans:

- `eq` and `neq` with a JSON `null` (expressions and lists) are `is null` and `is not null`. With `select_values` this
  needs `""` among the allowed values, as in PHP. The text patterns reject null.
- The query builder turns `true` and `false` into booleans. A string filter reads them back as those words. A select
  binds the word if it is an allowed value, else `1` or `0`. Number and date filters answer 400.

### String

`AdvancedFilter::string()`, default operator `con`.

| Operator | Meaning |
|---|---|
| `eq`, `neq` | equal, not equal |
| `con`, `ncon` | contains, does not contain |
| `bw`, `ew` | begins with, ends with |
| `nbw`, `new` | does not begin with, does not end with |
| `e`, `missing`, `null` | null or empty string |
| `ne`, `nnull` | not null and not empty |
| `in`, `nin` | in, not in a separated list |

`%`, `_` and `\` in the value match only themselves (checked on MySQL and SQLite; MySQL's `NO_BACKSLASH_ESCAPES` mode
is not tested). Only `bw` and `nbw` (`Ali%`) can use an index on the column;
`con`, `ncon`, `ew` and `new` read every row the rest of the query leaves.

```txt
filter[name]=con|Ali        filter[name]=in|Alice,Bob        filter[note]=missing|
```

### Number

`AdvancedFilter::number()`, default operator `eq`.

`eq neq lt lte gt gte`, `bw` (between, `10,20`; one value is a range of one), `in`, `nin`, `null`, `nnull`.

Values are bound as numbers, so a JSON path column compares as a number: `filter[numbers->value]=gt|9`. A value that is
not a number is a 400. Integers bind as `i64`. Anything else binds as an exact decimal, so `10.50`, `9007199254740993`
and `18446744073709551615` compare every digit with a `DECIMAL`, `BIGINT` or `BIGINT UNSIGNED` column; written with an
exponent (`1.5e3`) it stands for the digits of its double, and one past what a `DECIMAL` holds (`1e300`) is a 400. On a
JSON path a number that is not an `i64` binds as a double.

**Large integers on a JSON path are not exact.** MySQL compares the text it reads from the document with the bound number
in double precision, so past 2^53 `eq|9007199254740993` also finds `9007199254740992`, and `gt|9007199254740992` does
not find `9007199254740993`. For identifiers stored in JSON use a string or `select` filter, which compares the text, or
a generated `BIGINT` column.

- **Use a number filter on numeric columns.** On a text column MySQL converts every row, so no index is used and `eq|0`
  finds every text that does not start with a digit. The PHP filter compares such a column as text.
- On SQLite a decimal is bound as text. A numeric column compares it as a number; an expression without a column type,
  such as a `sum()` of a derived table, does not.

### Prepared statements and binding types

A pooled connection prepares each SQL text once and reuses it. When a number, a boolean or a date is bound to a text
column, MySQL keeps that type for the statement and reads every later text parameter as it
([the manual](https://dev.mysql.com/doc/refman/8.4/en/prepare.html) says when it prepares again, and a string is not
a reason). `code = ?` after one `7` bound as a number answers `007` and `7.0` to the text `7`, and `abc` finds every
text that reads as 0. The cache is `sqlx`'s, the retention is MySQL's; `laravel-rust` 0.1.0 and 0.1.4 behave the same.

What this crate does:

- **Every filter marks its SQL** with `and 1 = 1` (text, dates and selects) or `and 1 = 1 and 1 = 1` (numbers), so a
  filter's statement is not one that another kind of binding prepared: not a number filter on the same column, not a
  query of yours, not another filter of the query builder.
- **The distinct cursor** is request data and names the type it binds, so each type writes its own statement. A cursor
  that does not hold exactly one readable value starts over.
- **A number filter never binds a double to a plain column.** In 0.1.1, after `price eq|1.5` a later
  `external_id eq|9007199254740993` with the same SQL found the row of `9007199254740992`.

What it cannot do, because it does not write the statement:

- **`AllowedFilter::exact` and `operator` of `spatie-laravel-query-builder` bind a boolean** when the request says
  `true` or `false`. One `filter[code]=true` changes what every later `filter[code]=..` of that filter finds on the
  connection, for every user. Use the filters of this crate for text columns.
- A query of your own that binds numbers or dates in one place and text in another, with the same SQL.
- The framework's `cursor_paginate` elsewhere takes the cursor's types from the request.

The marks add about 0.3 µs per filter (`cargo bench`). For those, turn the statement cache off with `?statement-cache-capacity=0` in the connection URL: each query is then
prepared again (one more round trip). On PostgreSQL `sqlx` also caches by SQL text alone; this has not been run.

### Date and date-time

`AdvancedFilter::date()` and `AdvancedFilter::date_time()`, default operator `eq`.

`eq neq lt lte gt gte`, `bw`, `in`, `relative`, `my`, `myn`, `bmy`, `null`, `nnull`.

- `relative`: `today`, `yesterday`, `last_7_days`, `last_30_days`, `this_week`, `last_week`, `this_month`, `last_month`,
  `this_year`, `last_year`. Weeks run Monday to Sunday. "Today" is read in `filters.boolean_expressions.timezone`, then
  `app.timezone`.
- `my`, `myn`, `bmy`: month and year (`02/2026`); `myn` also accepts `null`.
- Dates are read in the filter pattern (see [Date formats](#date-formats)). A value that is not a date in that pattern
  is a 400, and `31/02/2026` is not a date. A frontend sending ISO dates needs the pattern `Y-m-d`.

Days and months are compared as bounds on the bare column, never through `DATE()`, `MONTH()` or `YEAR()`, so an index
on the column can be used: `eq|10/02/2026` is `event_date >= '2026-02-10' AND event_date < '2026-02-11'`. They read the
rows `DATE(event_date)` reads, on DATE, DATETIME and TIMESTAMP columns alike.

`date_time()` compares the timestamp for `eq neq lt lte gt gte bw in`, to the precision of its pattern. A pattern with
seconds names one instant. One that stops at the minute, as the default `d/m/Y h:i a` does, names the whole minute:
`eq|10/03/2026 08:00 am` is `>= '2026-03-10 08:00:00' and < '2026-03-10 08:01:00'`, and `lte` includes `08:00:59`. The
same holds for an hour or a day. Relative periods cover whole days.

Bounds are written as local date text and compared with what is stored, without converting time zones. If you store UTC
and set another `timezone`, "today" is that zone's calendar day read against UTC timestamps. `bw` with the ends reversed
matches no row.

Explicit patterns: `AdvancedFilter::date_with(Some("Y-m-d"), Some("Y-m"))`.

### Select

`AdvancedFilter::select()` accepts any scalar. `AdvancedFilter::select_values(["active", "paused"])` limits the values
to a set the API owns; any other value is a 400.

`eq neq in nin null nnull`, default operator `eq`.

## Limits

`filters.limits` bounds what a request sends outside boolean expressions (which have `filters.boolean_expressions`):

| Setting | Default | Bounds |
|---|---|---|
| `max_values` | 500 | members of an `in`, `nin` or `bw` list, and the values of all `filter[field\|op]` conditions of one field |
| `max_value_length` | 2000 bytes | one list member, or a whole scalar value |
| `max_conditions` | 50 | `filter[field\|op]` conditions of one field |
| `max_payload_length` | 65536 bytes | the decoded `filter[field\|op]` conditions of one field |

Over a limit is a 400. A date `in` writes one `or` per date; SQLite refuses an expression about 1000 deep, so raise
`max_values` with that in mind. `RemoteSelect::max_search_length` (2000 bytes) bounds the search text. The page size is
whatever your code passes: cap it if it comes from the request. How many fields one request filters is bounded by your
allowlist.

## Configuration

### Service provider

The package is defined once with [`spatie-laravel-package-tools`](https://crates.io/crates/spatie-laravel-package-tools).
Add its provider and it registers a `Config` section built from the environment:

```rust
use query_builder_custom::{Config, service_provider};

let app = laravel::Application::configure()
    .with_providers(|providers| {
        providers.add(service_provider());
    })
    .with_config(|config, _| {
        // The application overrides any field after the environment.
        config.section_mut::<Config>().filters.operator_aliases.insert("contains".into(), "con".into());
    })
    .create();

let filter = AdvancedFilter::string().config(Config::from_app());
```

`Config::from_app` reads the application's section only inside a request or another application context. Outside one (a
bare `tokio::spawn`, for example) it returns the defaults: pass the `Config` along instead.

`config.validate()?` checks the settings a request would only trip over later (default operators, alias targets,
delimiter and separator, time zone, filter patterns). Call it when the application boots. A bad setting never widens a
query: the filter that meets it answers 500.

`Config::from_env` reads these variables; a missing, empty or invalid one keeps the default (an invalid value is also
reported by the application at startup). Operator aliases and addons have no variable: set them in code.

| Setting | Variable (prefix `QUERY_BUILDER_CUSTOM_`) |
|---|---|
| `filters.delimiter`, `filters.separator` | `FILTER_DELIMITER`, `FILTER_SEPARATOR` |
| `filters.defaults.{string,number,date,datetime,select}` | `DEFAULT_{STRING,NUMBER,DATE,DATETIME,SELECT}_OPERATOR` |
| `filters.spatie_v2.enabled` | `SPATIE_V2_ENABLED` |
| `filters.boolean_expressions.*` | `EXPRESSION_{OPERATOR,MAX_PAYLOAD_LENGTH,MAX_DEPTH,MAX_CONDITIONS,MAX_VALUES_PER_CONDITION,MAX_VALUE_LENGTH,TIMEZONE}` |
| `dates.{date,date_time,month}` | `DATE_FORMAT`, `DATETIME_FORMAT`, `MONTH_FORMAT` |
| `dates.value.*`, `dates.filter.*` | `{DATE,DATETIME,MONTH}_VALUE_FORMAT`, `{DATE,DATETIME,MONTH}_FILTER_FORMAT` |
| `app.timezone`, `dates.date_format_solo`, `dates.date_format` (legacy) | `TIMEZONE`, `APP_DATE_FORMAT_SOLO`, `APP_DATE_FORMAT` |
| `distinct.*` | `DISTINCT_{FIELD_KEY,FILTER_KEY,CURSOR_KEY,PER_PAGE,ORDER_BY,VALUE_ALIAS}` |
| `filters.limits.*` | `LIMIT_{MAX_VALUES,MAX_VALUE_LENGTH,MAX_CONDITIONS,MAX_PAYLOAD_LENGTH}` |

### Without the provider

`Config` implements `serde::Deserialize` and `Default`. Build it in code and give it to what needs it:

```rust
use query_builder_custom::Config;

let mut config = Config::default();
config.filters.delimiter = "::".into();
config.filters.separator = ";".into();
config.filters.operator_aliases.insert("contains".into(), "con".into());
config.filters.defaults.number = "gte".into();

let filter = AdvancedFilter::string().config(config);
```

| Setting | Default |
|---|---|
| `filters.delimiter` / `filters.separator` | `\|` / `,` |
| `filters.defaults.{string,number,date,datetime,select}` | `con`, `eq`, `eq`, `eq`, `eq` |
| `filters.operator_aliases` | none |
| `filters.spatie_v2.enabled` | `false` |
| `filters.boolean_expressions.*` | operator `expr`, 65536 bytes, depth 4, 25 conditions, 100 values, 2000 bytes per value |
| `filters.limits.*` | see [Limits](#limits) |
| `dates.*` (with the legacy `dates.date_format_solo`, `dates.date_format`), `app.timezone` | see [Date formats](#date-formats) |
| `distinct.*` | keys `_dist`, `_fdist`, `_dcur`, 50 per page, order by `value`, string filterer |
| `has_query_definition.addons` | `dates`: `created_at` and `updated_at`, date filter, sortable |

## The `filter[field|op]` contract and boolean expressions

The historical contract keeps the operator in the value: `filter[score]=gte|10`. It is unchanged.

An opt-in adapter also reads the operator from the key. Enable it and normalize the request before creating the
builder:

```rust
use query_builder_custom::{Config, normalize};

let mut config = Config::default();
config.filters.spatie_v2.enabled = true;

let request = normalize(&QueryBuilderRequest::from_request(&request)?, &config, &spatie_config.parameters)?;
let filter = AdvancedFilter::number().config(config.clone()).allowed("score");
```

```txt
# one condition
filter[score|gte]=10

# two OR conditions: indexed arrays keep repeated values
filter[score|or:neq][0]=20&filter[score|or:neq][1]=30

# a single `in` or `bw` condition
filter[score|in]=10,20
```

The adapter reduces the key to the canonical allowed-filter name before the allowlist validates it, so
`filter[score|gte]` still requires an allowed filter named `score`. Operators use `filters.delimiter`,
`filters.separator` and `filters.operator_aliases`.

All the conditions of one field form one group: an `or` joins that field's own conditions and never reaches the
constraints already on the query (`tenant = 1 AND (a OR b)`). Inside the group SQL precedence applies, as in Eloquent's
flat chain: `a or b and c` is `a OR (b AND c)`. Different fields combine with `AND`.

An operator named in the key that the column does not have is a 400, not a filter to drop.

### Nested boolean expressions

Send one expression under `filter[field|expr]`, as a JSON string or a nested object. It is scoped to that one field and
cannot contain a field name or SQL.

```json
{
  "type": "group",
  "operator": "or",
  "children": [
    { "type": "condition", "op": "relative", "value": "today" },
    { "type": "condition", "op": "eq", "value": "03/05/2007", "not": true }
  ]
}
```

A `group` has `operator` (`and` or `or`), a non-empty `children` list and an optional `not`. A `condition` has `op` (or
`operator`), `value` (a scalar, null or a list of scalars) and an optional `not`. Unknown keys, unknown operators,
invalid typed values, disallowed select values and anything over the configured limits are rejected with a 400. They
are never treated as an empty filter.

An expression cannot be mixed with flat or legacy conditions of the same field.

## Query definitions

A model declares its filters and sorts once by implementing `HasQueryDefinition` (the PHP trait of the same name). The
definition arrives bound to the model's table (`Model::META.table`) and to the registered `Config`.

```rust
use query_builder_custom::{AdvancedFilter, Field, HasQueryDefinition, QueryDefinition};

impl HasQueryDefinition for Client {
    fn query_definition(definition: QueryDefinition<Self>) -> QueryDefinition<Self> {
        definition
            .field(Field::simple("name"))                                  // string filter, sortable
            .field(Field::new("status").filter(AdvancedFilter::select()))  // filter only
            .field(Field::aliased("owner", "users.name"))                  // public name, internal column
            .field(Field::new("score").filter(AdvancedFilter::number()).sortable())
            .addon("extra", [Field::new("role")])
    }
}

// [$filters, $sorts] = Client::tableQueryDefinitionFilters('*');
let (filters, sorts) = Client::table_query_definition_filters("*")?; // or "dates, extra", or Addons::none()
let clients = QueryBuilder::new(Client::query(), request)
    .allowed_filters(filters)
    .allowed_sorts(sorts)
    .get()
    .await?;
```

- `Client::table_query_definition_filters(addons)` returns `(filters, sorts)`. `Client::definition()` returns the
  `QueryDefinition` itself, and `Client::query_definition_internal_name("owner")` the internal column of a public name.
- `Field::simple(name)`: default string filter and sortable. `Field::new(name)`: default string filter and no sort until
  you call `.sortable()`.
- `Field::aliased(name, internal)` maps a public name to an internal column for both the filter and the sort.
  `.internal("clients")` reads a name without a `.` as a table: field `name` becomes `clients.name`.
- `.filter(AdvancedFilter)`, `.callback_filter(..)`, `.sortable()`, `.callback_sort(..)`.
- A filter given its own `.config(..)` keeps it; otherwise it takes the definition's.
- A callback receives the value the query builder split on `,` (`spatie_query_builder::Config::delimiter`). The PHP
  trait switches that delimiter to `|`: use `.value_delimiter("|")` for a callback ported from PHP.
- `.distinct_values(bool)`: whether [distinct values](#distinct-values) may list the field.
- The `dates` addon of the configuration adds `created_at` and `updated_at` with the date filter. An addon of the same
  name replaces it. `"*"` includes every addon; an unknown addon name is an error (500: the names come from your code).
- Override `query_definition_config()` to give one model its own `Config`.
- Without a model, `QueryDefinition::<M>::new("table")` builds the same thing by hand.

## Distinct values

`DistinctValues` lists the distinct values of an allowed filter. The field is the public name of an allowed filter of
the definition, never a column from the request: an unknown name is a 400.

```rust
use query_builder_custom::{DistinctValues, RemoteSelectRequest};

let distinct = DistinctValues::new(&definition)
    .addons("extra") // the addons you give `build` for this user; none by default
    .pre_query(move |query| query.filter(Client::tenant_id.eq(tenant)));

// Page-based, for remote selects: `{data: [{label, value}], current_page, has_more, per_page}`
let request = RemoteSelectRequest::from_value(&serde_json::json!({ "search": "act", "page": 1 }));
let page = distinct.select_paginate(Client::query(), &request, "status", Some(20)).await?;

// The legacy cursor endpoint: GET /clients?_dist=status&_fdist=con|act&_dcur=...
if let Some(page) = distinct.paginate(Client::query(), &request_data, None).await? {
    return Ok(Json(page)); // `None` means: no `_dist`, list as usual
}
```

**What can be listed.** The definition's own fields, plus those of the addons you pass to `.addons(..)`. A field with a
`callback_filter` is not listed unless it says `.distinct_values(true)`; any field can be closed with
`.distinct_values(false)`. Distinct adds no constraint of its own: a tenant or visibility rule belongs in the query you
pass or in `pre_query`. `QueryDefinition::internal_name` is not an authorization check: it covers every addon.

**Values** keep their type: numbers are numbers, dates are `Y-m-d`, date-times `Y-m-d H:i:s`, and a decimal with a
scale is a string, in plain notation. A boolean column is `0` or `1` on SQLite. A date value is not in the date filter's default pattern
(`d/m/Y`), so convert it before sending it back as a filter.

**NULL** is an option of `select_paginate`. The cursor endpoint leaves it out: a cursor cannot page through it.

**The cursor** is the `_dcur` of the data you pass, so pass it on. The current HTTP request is not read for it, and one
that does not hold exactly one value starts over.

`.filterer(AdvancedFilter)` changes the filter that reads the search text; a search it cannot read is a 400. Values order
by `value`.

## Remote select

`RemoteSelect` builds the payload remote async selects consume. It does not register routes. It reads only `search` and
`page` from the request; search, label and value columns are declared by your code. An empty column name is a mistake of
the code and answers 500, as in PHP. `%`, `_` and `\` in the search match only themselves. A page is one query: no row
is counted.

```rust
use query_builder_custom::{RemoteSelect, RemoteSelectRequest};

let request = RemoteSelectRequest::from_value(&serde_json::json!({ "search": "north", "page": 2 }));
let page = RemoteSelect::new(&["name", "code"])
    .per_page(20)
    .label_value("name", "id")
    .paginate(Customer::query(), &request)
    .await?;
// { data: [{label, value}], current_page, has_more, per_page }
```

Order the query yourself, by something unique (`order_by` a name, then the key): without an order the database may repeat
or skip options between pages, as with the PHP helper.

Each item is the model's serialized form, read with a dotted path. For a model that implements `Selectable`, use
`.selector(Some("remote"))` and `paginate_selectable(..)`, with `label_value` naming keys of the selector's output.

## Selectable

Implement `Selectable` to shape models for selects, tables and data attributes. The PHP package finds `selector`,
`selectorFoo`, `selectorSingleFoo` and `content` by method name; here the model matches the optional `kind`.

```rust
use query_builder_custom::{Selectable, selectable};

impl Selectable for Client {
    fn selector(&self, kind: Option<&str>) -> serde_json::Value {
        match kind {
            Some("foo") => serde_json::json!({ "value": format!("foo-{}", self.name) }),
            _ => serde_json::json!({ "id": self.id, "name": self.name }),
        }
    }
    fn content(&self) -> Option<(String, serde_json::Value)> {
        Some((self.id.to_string(), self.name.clone().into()))
    }
}

selectable::to_select(&clients, None);          // toSelect()
selectable::to_select(&clients, Some("foo"));   // toSelect('foo')
selectable::to_select_single(&clients, None);   // toSelectSingle(): reads selector(), as PHP does
selectable::to_data_content(&clients);          // toDataContentAttribute()
selectable::to_select_paginate(Client::query(), 15, 1).await?; // toSelectPaginate(15)
```

Or straight from the model query, as the PHP builder macros do (`SelectableQuery`):

```rust
use query_builder_custom::SelectableQuery;

Client::query().to_select(None).await?;                 // ->toSelect()
Client::query().to_select_single(Some("foo")).await?;  // ->toSelectSingle('foo')
Client::query().to_data_content().await?;               // ->toDataContentAttribute()
Client::query().to_select_paginate(15, 1).await?;       // ->toSelectPaginate(15)
```

## Date formats

The pattern engine lives in its own framework-free crate, [`php-dates`](https://github.com/reynotech/php-dates-rust) (`PhpDatePattern`, the pattern
resolution and the Day.js export), which this crate re-exports.

Patterns are PHP `date()` tokens, and `php-dates` supports every token of `DateTime::format()` and of
`DateTime::createFromFormat()` (tested against PHP 8.5). A filter uses a stricter reading than PHP: a letter that is not
a token is rejected, instead of being read differently, and the text must read back to exactly the same text.

A pattern resolves in this order: `dates.<purpose>.<kind>` (purposes `value` and `filter`), then `dates.<kind>`, then
the legacy `dates.date_format_solo` (date) or `dates.date_format` (date-time), then the default (`d/m/Y`, `d/m/Y h:i a`,
`m/Y`). Dates are read strictly: the text must read back to exactly the same text, so `2/2026` is not `m/Y`.

`date_formats::frontend_config` exports the contract for a Quasar/Day.js frontend. Return it from your own settings
endpoint and pass the JSON to `configureUtilsDates()`:

```rust
let json = query_builder_custom::date_formats::frontend_config(&config)?;
```

It translates `Y y m n d j H G h g i s a A D l M F w v O P U` and escaped literals, and rejects tokens Day.js cannot
express (`B t S z L ...`).

## Errors

| `query_builder_custom::Error` | Status | Cause |
|---|---|---|
| `InvalidFilterOperator`, `InvalidFilterValue`, `InvalidArgument` | 400 | the request |
| `Configuration` | 500 | the application: settings, patterns, time zone, addon or column names |
| `Database` | 500 | a failure while running a query |

With `?` into a `laravel::Result`, an `Error` of this package keeps its status. An error of the query builder
(`spatie_query_builder::Error`) does not carry one there and becomes a 500, so map it with `http_error`:

```rust
let clients = builder.get().await.map_err(query_builder_custom::http_error)?;
```

It answers 400 for a filter, sort or parameter the client got wrong, and leaves database failures as 500. Do not wrap
every error as a 400: a 4xx response shows the message, and a database message carries SQL and table names.

## Differences from the PHP package

- **No global state.** `config('query_builder_custom.*')` becomes a typed `Config` section, set by the service provider
  (or built in code) and passed explicitly to filters.
- **No SQL text.** Conditions use the framework's typed query builder.
- **Wildcards are literal.** `%`, `_` and `\` in string filter values match only themselves. The PHP filters pass them to
  `LIKE`.
- **Number filters are strict.** A value that is not a number is a 400 (PHP lets MySQL coerce it), and numbers are bound
  as numbers. The `filters.json_casts` setting (`CAST(... AS CHAR)` and `CAST(... AS DECIMAL(20, 6))`) is not ported: the
  typed query builder has no `CAST`, and `db::raw!` takes SQL fixed at compile time, so a configurable cast type cannot be
  written. The query builder reads a JSON path as text, and MySQL compares text with a bound number as a number, in double
  precision.
- **Every malformed request is a 400.** `InvalidArgumentException` is a 500 in PHP.
- **An unreadable filter is never dropped.** PHP ignores an unreadable date, an unknown operator in a list and an empty
  `in`, and so returns rows the request meant to leave out. Here each is a 400. An empty string counts as not sent for
  number, date and `select_values` filters (see [the rules](#invalid-and-empty-values)).
- **Request values are limited** (see [Limits](#limits)).
- **Date-time patterns without seconds** name the whole minute, hour or day. PHP compares the first instant.
- **A value is split once.** The PHP model trait makes `|` split every value into a list, so `eq|A|B` compares with `A`,
  and `A|B` or a misspelt operator filters nothing. Here `eq|A|B` compares with `A|B`, and `A|B` is read whole.
- **Booleans are words**: `filter[name]=true` searches `true`; PHP searches `1`, and compares a select with the integer.
- **`bw`, `ew`, `nbw` and `new` work on a JSON path.** PHP writes every JSON pattern as `%value%`.
- **Number filters on a text column** compare numbers; PHP compares text (see [Number](#number)).
- **String matching ignores case on PostgreSQL** (`ilike`), as it does on MySQL. PHP writes `like`.
- **31/12/9999** is a day. PHP compares with year 10000, and finds nothing.
- **Distinct values are authorized**: only the chosen addons, and no callback field unless declared. PHP lists any
  allowed filter.
- **Remote select and select pages** count no rows (`has_more` is read from one extra row).
- **The distinct cursor has a next page.** In PHP, serializing a cursor page with more values to follow throws
  (`Only arrays and objects are supported when cursor paginating items`), because the page holds plain values.
- **Distinct values** keep the column's type. A `DECIMAL` is written as the database writes it, with its scale and never in
  scientific notation. The `_fdist` text is passed whole to the filterer, so `in|a,b` is a list.
  PHP splits it on `distinct.filter_separator` first and then reads the array as `[operator, value]`, which makes it
  apply no filter at all (checked against PHP 8.5: `act,pau`, `in|active,paused` and `bw|a,p` all return every value).
  `distinct.filter_separator` is not ported.
- **Definitions are built, not declared as arrays.** `Field` and `QueryDefinition` replace the `queryFilters()` and
  `queryAddons()` arrays. The `queryDefinition()` array form is not ported.
- **The adapter reads the query string only** (no request body), and a spatie configuration with no filter parameter
  (top-level filters) is left unchanged.
- **There is no config file to publish** (`vendor:publish`): the environment and `with_config` replace it.
- **Casts are a separate crate**, available with the `casts` feature. `DateCast` and `DateTimeCast` live in [`laravel-casts`](https://crates.io/crates/laravel-casts). The Mongo casts are not ported.
  `laravel_casts::dynamic` (casts chosen by name) is not reachable through this crate yet: the published
  `laravel-casts` 0.1.0 does not have it. An application can depend on a version that does, with its `dynamic` feature.

## Testing

Without a database server (SQLite in memory, the generated SQL and the HTTP error responses):

```sh
cargo test --features sqlite --lib --test fail_closed --test hardening --test http_errors --test provider
```

The whole suite needs MySQL, because SQLite does not behave the same (JSON paths, collations, date functions):

```sh
quay start tenancy-mysql   # MySQL 8.4 on 127.0.0.1:33081, root / secret
cargo test --features mysql
cargo test --features mysql,casts,schemaless   # also the re-exported crates
```

Each test binary creates its own database, `qbc_<pid>`, and drops the databases of earlier runs when it starts: do not
run two suites at once against one server. The relative date presets are tested with a fixed "today" (`Config::today`),
including the Monday-to-Sunday week.

Three more binaries create their own databases and drop them when they pass (a failed run leaves its database to be
looked at):

| Test | What it checks | Database |
|---|---|---|
| `mysql_isolation` | 3000 concurrent requests of six tenants with different settings; statement reuse | `qbc_isolation_<pid>` |
| `mysql_plans` | `EXPLAIN` of the filters on 200 000 rows, and the number of queries of each helper | `qbc_plans_<pid>` |
| `differential` | the answers of the PHP package, recorded in `tests/differential/fixture.json` | `qbc_diff_rust_<pid>` |

`tests/differential/oracle.php` writes the fixture again from a checkout of the PHP package; its first lines say how.
Where the port differs, the fixture also pins its answer: after the oracle, or an intended change, write them with
`QBC_DIFF_PIN=1 cargo test --features mysql --test differential` and review the diff.
The differential files are not part of the published crate.

PostgreSQL tests are written and compile, but **have never run**. They are ignored by default and work inside schemas
they create, `qbc_pg_<pid>_<test>`:

```sh
QUERY_BUILDER_CUSTOM_TEST_POSTGRES_URL=postgres://... cargo test --features postgres --test postgres -- --ignored
```

Benchmarks of the CPU cost of reading filters and building SQL, without a server:

```sh
cargo bench --features sqlite --bench filters
```

A fuzz target checks that any filter value gives a condition or a 400 (nightly and `cargo-fuzz`):

```sh
cargo +nightly fuzz run filter_value
cargo +nightly fuzz run --sanitizer none filter_value   # macOS: its linker rejects the build with AddressSanitizer
```

## License

MIT. See [LICENSE.md](LICENSE.md).
