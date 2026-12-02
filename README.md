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
- `laravel-rust` 0.1.0 and `spatie-laravel-query-builder` 0.1.0
- MySQL is the reference database. See [Differences from the PHP package](#differences-from-the-php-package).

## Installation

```toml
[dependencies]
reynotech-laravel-query-builder-custom = { git = "https://github.com/reynotech/laravel-query-builder-custom-rust" }
spatie-laravel-query-builder = "0.1.0"
laravel = { package = "laravel-rust", version = "=0.1.0", features = ["database-mysql"] }
```

The package does not pick a database driver. Your application chooses it on its own `laravel` dependency.

```rust
use query_builder_custom::{AdvancedFilter, Config};
```

### Optional features

The sister crates are re-exported, so one dependency brings what the PHP package has in one:

| Feature | Re-exports | What it adds |
|---|---|---|
| `casts` | [`laravel-casts`](https://crates.io/crates/laravel-casts) as `query_builder_custom::casts` | `DateCast`, `DateTimeCast`. The service provider configures them from the `dates` section of `Config` at boot, so the casts and the date filters share one set of formats. |
| `schemaless` | [`laravel-schemaless-attributes`](https://crates.io/crates/laravel-schemaless-attributes) as `query_builder_custom::schemaless` | `Schemaless`, a JSON column read and written with dot paths. |

```toml
reynotech-laravel-query-builder-custom = { git = "...", features = ["casts", "schemaless"] }
```

The date engine, [`php-dates`](https://crates.io/crates/php-dates), is always a dependency.

### Fields that know their type

`Field::column(Model::column)` reads the type of the column from the model and picks the filter, so a definition does
not repeat what the model already says:

| Column type | Filter |
|---|---|
| `String` | text |
| `i8` to `i64`, `u8` to `u64`, `f32`, `f64` | number |
| `Date`, `DateCast` | whole days |
| `DateTime`, `Timestamp`, `DateTimeCast` | date and time |
| `Option<T>` | as `T` |
| any other type | not accepted: use `Field::new(name).filter(..)` |

A cast with its own pattern (`DateCast<MonthYear>`, or one made with `date_format!`) reads the filter value in that
pattern, so the client sends the date the way the API shows it. A value that is not a date in the filter format filters
nothing, as in PHP. Without the `casts` feature the cast types are not known and `DateCast` is not accepted.

```rust
#[model]
pub struct Invoice { pub id: i64, pub issued_at: DateCast, pub paid_at: Option<DateTimeCast>, pub quantity: i64 }

QueryDefinition::<Invoice>::new("invoices")
    .field(Field::column(Invoice::issued_at).sortable())   // filter[issued_at]=gte|01/03/2026
    .field(Field::column(Invoice::paid_at))                // filter[paid_at]=10/02/2026 08:00 am
    .field(Field::column(Invoice::quantity));              // filter[quantity]=gte|12
```

With the `schemaless` feature, a `Schemaless` JSON column takes filters on the keys you allow, in dot notation:

```rust
#[model]
pub struct User { pub id: i64, pub name: String, pub data: Option<Schemaless> }

QueryDefinition::<User>::new("users")
    .field(Field::simple("name"))
    .fields(
        Field::schemaless(User::data)
            .path("department")                                  // filter[data.department]=sales
            .path("address.city")                                // filter[data.address.city]=bw|Rey
            .path_with("address.zip", AdvancedFilter::number())  // filter[data.address.zip]=gte|88500
            .sortable_path("age"),                               // sort=data.age
    );
```

Only the keys you list are filterable, as with every field: `filter[data.secret]` is a 400. A key is a JSON path
(`data.address.city` is `data->address->city`), so the same operators work as on any column.

## Quick start

```rust
use query_builder_custom::AdvancedFilter;
use spatie_query_builder::{QueryBuilder, QueryBuilderRequest};

async fn clients(request: laravel::http::Request) -> laravel::Result<laravel::http::Json<Vec<Client>>> {
    let clients = QueryBuilder::new(Client::query(), QueryBuilderRequest::from_request(&request)?)
        .allowed_filters([
            AdvancedFilter::string().allowed("name"),
            AdvancedFilter::number().allowed_as("score", "clients.score"),
            AdvancedFilter::date().allowed("created_at"),
            AdvancedFilter::select_values(["active", "paused"]).allowed("status"),
        ])
        .allowed_sorts(["name", "score"])
        .get()
        .await
        .map_err(|error| laravel::Error::new(400, error))?;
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
an operator of the filter, such as `A|B`, is read whole with the default operator.

The value may also be a list `["gte", "10"]` (`filter[score][]=gte&filter[score][]=10`).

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

`%`, `_` and `\` in the value match only themselves. Only `bw` and `nbw` (`Ali%`) can use an index on the column;
`con`, `ncon`, `ew` and `new` read every row the rest of the query leaves.

```txt
filter[name]=con|Ali        filter[name]=in|Alice,Bob        filter[note]=missing|
```

### Number

`AdvancedFilter::number()`, default operator `eq`.

`eq neq lt lte gt gte`, `bw` (between, `10,20`; one value is a range of one), `in`, `nin`, `null`, `nnull`.

Values are bound as numbers, so a JSON path column compares as a number: `filter[numbers->value]=gt|9`. A value that is
not a number is a 400.

### Date and date-time

`AdvancedFilter::date()` and `AdvancedFilter::date_time()`, default operator `eq`.

`eq neq lt lte gt gte`, `bw`, `in`, `relative`, `my`, `myn`, `bmy`, `null`, `nnull`.

- `relative`: `today`, `yesterday`, `last_7_days`, `last_30_days`, `this_week`, `last_week`, `this_month`, `last_month`,
  `this_year`, `last_year`. Weeks run Monday to Sunday. "Today" is read in `filters.boolean_expressions.timezone`, then
  `app.timezone`.
- `my`, `myn`, `bmy`: month and year (`02/2026`); `myn` also accepts `null`.
- Dates are read in the filter pattern (see [Date formats](#date-formats)). A value that is not a date in that pattern
  filters nothing, and `31/02/2026` is not a date.

Days and months are compared as bounds on the bare column, never through `DATE()`, `MONTH()` or `YEAR()`, so an index
on the column can be used: `eq|10/02/2026` is `event_date >= '2026-02-10' AND event_date < '2026-02-11'`. They read the
rows `DATE(event_date)` reads, on DATE, DATETIME and TIMESTAMP columns alike.

`date_time()` compares the full timestamp for `eq neq lt lte gt gte bw in`. Relative periods still cover whole days.

Explicit patterns: `AdvancedFilter::date_with(Some("Y-m-d"), Some("Y-m"))`.

### Select

`AdvancedFilter::select()` accepts any scalar. `AdvancedFilter::select_values(["active", "paused"])` limits the values
to a set the API owns; any other value is a 400.

`eq neq in nin null nnull`, default operator `eq`.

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
- The `dates` addon of the configuration adds `created_at` and `updated_at` with the date filter. An addon of the same
  name replaces it. `"*"` includes every addon; an unknown addon name is an error.
- Override `query_definition_config()` to give one model its own `Config`.
- Without a model, `QueryDefinition::<M>::new("table")` builds the same thing by hand.

## Distinct values

`DistinctValues` lists the distinct values of an allowed filter. The field is the public name of an allowed filter of
the definition, never a column from the request: an unknown name is a 400.

```rust
use query_builder_custom::{DistinctValues, RemoteSelectRequest};

let distinct = DistinctValues::new(&definition).pre_query(|query| query.filter(Client::active.eq(true)));

// Page-based, for remote selects: `{data: [{label, value}], current_page, has_more, per_page}`
let request = RemoteSelectRequest::from_value(&serde_json::json!({ "search": "act", "page": 1 }));
let page = distinct.select_paginate(Client::query(), &request, "status", Some(20)).await?;

// The legacy cursor endpoint: GET /clients?_dist=status&_fdist=con|act&_dcur=...
if let Some(page) = distinct.paginate(Client::query(), &request_data, None).await? {
    return Ok(Json(page)); // `None` means: no `_dist`, list as usual
}
```

`.filterer(AdvancedFilter)` changes the filter that reads the search text. Values are read as text, and order by
`value`.

## Remote select

`RemoteSelect` builds the payload remote async selects consume. It does not register routes. It reads only `search` and
`page` from the request; search, label and value columns are declared by your code. An empty column name is rejected, as in PHP (here it answers 400).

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

`query_builder_custom::Error` is a malformed request: `InvalidFilterOperator`, `InvalidFilterValue` or
`InvalidArgument`. All answer `status() == 400`. `Database` is a failure while running a query (500). An `Error` that
happens inside the query builder is converted to the query builder's error and, through `laravel::Error`, keeps its
status.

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
- **Distinct values** are read as text. The `_fdist` text is passed whole to the filterer, so `in|a,b` is a list.
  PHP splits it on `distinct.filter_separator` first and then reads the array as `[operator, value]`, which makes it
  apply no filter at all (checked against PHP 8.5: `act,pau`, `in|active,paused` and `bw|a,p` all return every value).
  `distinct.filter_separator` is not ported.
- **Definitions are built, not declared as arrays.** `Field` and `QueryDefinition` replace the `queryFilters()` and
  `queryAddons()` arrays. The `queryDefinition()` array form is not ported.
- **The adapter reads the query string only** (no request body), and a spatie configuration with no filter parameter
  (top-level filters) is left unchanged.
- **There is no config file to publish** (`vendor:publish`): the environment and `with_config` replace it.
- **Casts are a separate crate**, available with the `casts` feature. `DateCast` and `DateTimeCast` live in [`laravel-casts`](https://crates.io/crates/laravel-casts). The Mongo casts are not ported.

## Testing

The test suite runs on MySQL: SQLite does not behave the same (JSON paths, collations, `LIKE` escapes and date
comparisons).

```sh
quay start tenancy-mysql   # MySQL 8.4 on 127.0.0.1:33081, root / secret
cargo test
cargo test --features casts,schemaless   # also the re-exported crates
```

Each test binary creates its own database, `qbc_<pid>`, and drops the databases of earlier runs when it starts. The
relative date presets are tested with a fixed "today" (`Config::today`), including the Monday-to-Sunday week.

## License

MIT. See [LICENSE.md](LICENSE.md).
