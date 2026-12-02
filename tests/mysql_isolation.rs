//! Nothing crosses from one request to another: not through the crate's settings or definitions,
//! not through a tenant's constraint, and not through the pooled MySQL connections, whose prepared
//! statements every request that writes the same SQL shares.
//!
//! Runs on a multi-thread runtime, with fewer connections than requests in flight.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use laravel::config::database::{ConnectionConfig, Database};
use laravel::db::{self, Builder, col, sqlx::AssertSqlSafe};
use laravel::model::model;
use laravel::testing::prelude::*;
use query_builder_custom::{
    AdvancedFilter, Config, DistinctValues, Field, QueryDefinition, RemoteSelect,
    RemoteSelectRequest, normalize,
};
use serde_json::json;
use spatie_query_builder::{AllowedFilter, Parameters, QueryBuilder, QueryBuilderRequest};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const SERVER_URL: &str = "mysql://root:secret@127.0.0.1:33081";
const SERVER: &str = "server";
/// A pool shared by every concurrent request.
const POOL: &str = "isolation";
/// One physical connection: each statement is the one the last request of the same SQL prepared.
const SINGLE: &str = "single";

/// The first id beyond the integers a `DOUBLE` tells apart.
const BEYOND_DOUBLE: i64 = 9_007_199_254_740_992;
const TENANTS: i64 = 6;
const ROWS: i64 = 120;
const REQUESTS: usize = 3_000;

#[model]
pub struct Item {
    pub id: i64,
    pub tenant_id: i64,
    pub name: String,
    pub status: String,
    pub qty: i64,
    pub external_id: i64,
}

/// One seeded row, which the expected answers are computed from.
#[derive(Clone)]
struct Row {
    id: i64,
    tenant: i64,
    name: String,
    status: &'static str,
    qty: i64,
    day: u32,
    external: i64,
}

fn rows() -> Vec<Row> {
    let mut rows = vec![];
    for tenant in 1..=TENANTS {
        for n in 0..ROWS {
            rows.push(Row {
                id: tenant * 1000 + n,
                tenant,
                name: format!("T{tenant}-item-{n:03}"),
                status: ["active", "paused", "void"][(n % 3) as usize],
                qty: (n * 7) % 100,
                day: 1 + (n % 28) as u32,
                external: BEYOND_DOUBLE + n,
            });
        }
    }
    rows
}

/// `7`, `007` and `7.0` are the same number and three different texts.
fn code(id: i64) -> &'static str {
    ["7", "007", "7.0"][(id % 3) as usize]
}

fn database() -> String {
    format!("qbc_isolation_{}", std::process::id())
}

fn app() -> Application {
    let url = format!("{SERVER_URL}/{}", database());
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", POOL)
        .with_config(move |config, _| {
            let databases = config.section_mut::<Database>();
            let mut pool = ConnectionConfig::new(url.clone());
            pool.max_connections = 8;
            databases.add_connection(POOL, pool);
            let mut single = ConnectionConfig::new(url.clone());
            single.max_connections = 1;
            databases.add_connection(SINGLE, single);
            databases.add_connection(SERVER, ConnectionConfig::new(SERVER_URL));
        })
        .create()
}

async fn run(connection: &str, sql: impl Into<String>) {
    db::connection(connection)
        .unwrap()
        .query(AssertSqlSafe(sql.into()))
        .unprepared()
        .await
        .unwrap();
}

async fn seed(rows: &[Row]) {
    let database = database();
    run(SERVER, format!("drop database if exists `{database}`")).await;
    run(
        SERVER,
        format!("create database `{database}` character set utf8mb4 collate utf8mb4_unicode_ci"),
    )
    .await;
    run(
        POOL,
        "create table items (id bigint primary key, tenant_id bigint not null, name varchar(40) not null,
            status varchar(10) not null, qty bigint not null, day date not null, external_id bigint not null,
            price decimal(30,2) not null, code varchar(20) not null, balance bigint not null,
            meta json not null, index (tenant_id, name), index (tenant_id, balance), index (tenant_id, day), index (tenant_id, qty), index (tenant_id, external_id),
            index (tenant_id, price))",
    )
    .await;
    let values = rows
        .iter()
        .map(|row| {
            format!(
                "({}, {}, '{}', '{}', {}, '2026-03-{:02}', {}, 1234567890123456.{:02}, '{}', {}, '{{\"code\": \"{}\"}}')",
                row.id,
                row.tenant,
                row.name,
                row.status,
                row.qty,
                row.day,
                row.external,
                row.id % 100,
                code(row.id),
                // Negative and positive.
                row.id % 1000 - 60,
                code(row.id),
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    run(POOL, format!("insert into items values {values}")).await;
}

/// A request value that binds another type must not change what a later value of the same SQL reads.
async fn earlier_statements_do_not_change_a_later_answer() {
    let rows = |column: &str, filter: AdvancedFilter, value: &str| {
        let query: Builder<()> = db::table("items")
            .connection(SINGLE)
            .filter(col("tenant_id").eq(1))
            .order_by(col("id").asc());
        let query = filter.apply(query, &json!(value), column).unwrap();
        async move { query.pluck::<i64>("id").await.unwrap() }
    };
    let number = AdvancedFilter::number;
    // Fractions, with and without an exponent, then values a `DOUBLE` cannot tell apart.
    for primer in ["1.5", "1.0", "1.2e1", "15E-1"] {
        rows("external_id", number(), primer).await;
        assert_eq!(
            rows("external_id", number(), "9007199254740993").await,
            [1001],
            "after {primer}"
        );
        assert_eq!(
            rows("external_id", AdvancedFilter::select(), "9007199254740993").await,
            [1001],
            "select after {primer}"
        );
        rows("price", number(), primer).await;
        assert_eq!(
            rows("price", number(), "1234567890123456.01").await,
            [1001, 1101],
            "price after {primer}"
        );
    }
}

/// Numbers past what the column or a `DECIMAL` holds: an answer, never a database error.
async fn extreme_numbers_answer() {
    let items: Builder<()> = db::table("items")
        .connection(SINGLE)
        .filter(col("tenant_id").eq(1));
    let total = items.clone().count().await.unwrap();
    let long = "9".repeat(80);
    // Larger than every value of the column, or smaller than all of them.
    let values = [
        (long.clone(), total),
        (format!("{long}.5"), total),
        ("1e64".to_owned(), total),
        (format!("0.{}1", "0".repeat(60)), 0),
        ("1e-30".to_owned(), 0),
        ("+.5".to_owned(), 0),
        ("5.".to_owned(), 0),
    ];
    for column in ["external_id", "price"] {
        for (value, below) in &values {
            for (operator, expected) in [("eq", 0), ("lt", *below)] {
                let request = json!(format!("{operator}|{value}"));
                let found = AdvancedFilter::number()
                    .apply(items.clone(), &request, column)
                    .unwrap()
                    .count()
                    .await
                    .unwrap_or_else(|error| panic!("{column} {request}: {error}"));
                assert_eq!(found, expected, "{column} {request}");
            }
        }
    }
}

/// The rows every statement of [`a_filter_keeps_its_own_statement`] starts from.
fn first_tenant(connection: &'static str) -> Builder<()> {
    db::table("items")
        .connection(connection)
        .filter(col("tenant_id").eq(1))
        .order_by(col("id").asc())
        .limit(3)
}

async fn codes(query: Builder<()>) -> Vec<String> {
    query.pluck::<String>("code").await.unwrap()
}

/// MySQL reads a later text parameter of a statement as the number, date or boolean an earlier
/// execution bound there, so `7` would find `007` and `7.0`. A filter's statement must not be one
/// that anything else prepared: not a number filter, not a query of the application, not a filter of
/// the query builder, which binds `true` as a boolean.
async fn a_filter_keeps_its_own_statement() {
    let text = |value: &str, filter: AdvancedFilter| {
        let query = first_tenant(SINGLE);
        codes(filter.apply(query, &json!(value), "code").unwrap())
    };
    let exact = |value: &str| {
        let request = QueryBuilderRequest::from_query(&format!("filter[code]={value}")).unwrap();
        codes(
            QueryBuilder::new(first_tenant(SINGLE), request)
                .allowed_filters([AllowedFilter::exact("code")])
                .build()
                .unwrap(),
        )
    };
    for (operator, expected) in [("eq", ["7", "7", "7"]), ("in", ["7", "7", "7"])] {
        let request = format!("{operator}|7");
        for filter in [AdvancedFilter::string, AdvancedFilter::select] {
            // The same column as a number filter.
            codes(
                AdvancedFilter::number()
                    .apply(first_tenant(SINGLE), &json!(request), "code")
                    .unwrap(),
            )
            .await;
            assert_eq!(
                text(&request, filter()).await,
                expected,
                "after number {request}"
            );
        }
    }
    // A JSON path, as a column.
    let json_path = |filter: AdvancedFilter| {
        let query = filter
            .apply(first_tenant(SINGLE), &json!("eq|7"), "meta->code")
            .unwrap();
        codes(query)
    };
    json_path(AdvancedFilter::number()).await;
    assert_eq!(
        json_path(AdvancedFilter::string()).await,
        ["7", "7", "7"],
        "after number, JSON path"
    );
    // The query builder's exact filter, which a client makes bind a boolean. Its own statement is
    // what the crate cannot reach: the README says what to do.
    exact("true").await;
    assert_eq!(
        exact("7").await,
        ["007", "7.0", "7"],
        "the query builder's exact filter is fixed upstream: update the README"
    );
    for filter in [AdvancedFilter::string, AdvancedFilter::select] {
        assert_eq!(
            text("eq|7", filter()).await,
            ["7", "7", "7"],
            "after exact true"
        );
    }
    // The application's own query, with a number and with a date.
    for primer in [
        col("code").eq(7),
        col("code").eq(laravel::time::civil::date(2026, 3, 10)),
    ] {
        codes(first_tenant(SINGLE).filter(primer)).await;
        assert_eq!(
            text("eq|7", AdvancedFilter::string()).await,
            ["7", "7", "7"]
        );
    }
}

/// The distinct cursor is request data and names the type it binds.
async fn a_forged_cursor_changes_no_later_page() {
    let definition = QueryDefinition::<Item>::new("items").fields([
        Field::simple("name"),
        Field::new("external_id").filter(AdvancedFilter::number()),
        Field::new("balance").filter(AdvancedFilter::number()),
        Field::new("price").filter(AdvancedFilter::number()),
        Field::new("day").filter(AdvancedFilter::date()),
    ]);
    let tenant = || {
        Item::query()
            .connection(SINGLE)
            .filter(col("tenant_id").eq(1))
    };
    let page = async |field: &str, cursor: Option<String>| {
        DistinctValues::new(&definition)
            .paginate(
                tenant(),
                &json!({ "_dist": field, "_dcur": cursor }),
                Some(3),
            )
            .await
            .unwrap()
            .unwrap()
    };
    let forged = |value: serde_json::Value| {
        let cursor = json!({ "value": value, "_pointsToNextItems": true });
        Some(URL_SAFE_NO_PAD.encode(cursor.to_string()))
    };
    for field in ["name", "external_id", "balance", "price", "day"] {
        let next = page(field, None).await.next_cursor;
        let second = page(field, next.clone()).await.data;
        assert_eq!(second.len(), 3, "{field}");
        for value in [
            json!("zzz"),
            json!(-5),
            json!(5),
            json!(1.5),
            json!(true),
            json!(18_446_744_073_709_551_615_u64),
            json!({ "date": "2026-03-10" }),
            json!({ "datetime": "2026-03-10T08:00:00" }),
            json!({ "decimal": "7.5" }),
            json!({ "time": "08:00:00" }),
            json!({ "timestamp": "2026-03-10T08:00:00Z" }),
            json!({ "uuid": "67e55044-10b1-426f-9247-bb680e5fe0c8" }),
            json!({ "ulid": "01ARZ3NDEKTSV4RRFFQ69G5FAV" }),
        ] {
            // A forged cursor may be an error of the database; it must not outlive its request.
            let request = json!({ "_dist": field, "_dcur": forged(value.clone()) });
            let _ = DistinctValues::new(&definition)
                .paginate(tenant(), &request, Some(3))
                .await;
            assert_eq!(
                page(field, next.clone()).await.data,
                second,
                "{field} after {value}"
            );
        }
    }
    // A cursor that does not hold exactly one value starts over.
    let two = json!({ "value": "T", "other": 1, "_pointsToNextItems": true });
    let first = page("name", None).await.data;
    for cursor in [
        URL_SAFE_NO_PAD.encode(two.to_string()),
        "not a cursor".into(),
    ] {
        assert_eq!(page("name", Some(cursor)).await.data, first);
    }
}

/// How one tenant writes its requests, and what each must answer.
struct Case {
    tenant: i64,
    query: String,
    keeps: Box<dyn Fn(&Row) -> bool + Send + Sync>,
}

/// Every tenant reads values with its own settings.
fn settings(tenant: i64) -> Config {
    let mut config = Config::default();
    match tenant {
        2 => {
            config.filters.delimiter = "::".into();
            config.filters.separator = ";".into();
        }
        3 | 6 => config.filters.spatie_v2.enabled = true,
        4 => {
            config
                .filters
                .operator_aliases
                .insert("contiene".into(), "con".into());
            config
                .filters
                .operator_aliases
                .insert("mayor".into(), "gt".into());
            config.filters.defaults.string = "bw".into();
        }
        5 => {
            config.dates.filter.date = Some("Y-m-d".into());
            config.filters.defaults.number = "gte".into();
        }
        _ => {}
    }
    config
}

fn definition(tenant: i64) -> QueryDefinition<Item> {
    let status = if tenant == 6 {
        AdvancedFilter::select_values(["active"])
    } else {
        AdvancedFilter::select_values(["active", "paused", "void"])
    };
    let definition = QueryDefinition::<Item>::new("items")
        .config(settings(tenant))
        .fields([
            Field::simple("name"),
            Field::new("status").filter(status),
            Field::new("qty")
                .filter(AdvancedFilter::number())
                .sortable(),
            Field::new("day").filter(AdvancedFilter::date()),
            Field::new("external_id").filter(AdvancedFilter::number()),
        ]);
    // The same public name, another column per tenant.
    match tenant {
        2 => definition.field(Field::aliased("label", "name")),
        4 => definition.field(Field::aliased("label", "status")),
        _ => definition,
    }
}

fn cases() -> Vec<Case> {
    let mut cases = vec![];
    let mut add = |tenant: i64, query: String, keeps: Box<dyn Fn(&Row) -> bool + Send + Sync>| {
        cases.push(Case {
            tenant,
            query,
            keeps,
        });
    };
    for n in [0_i64, 1, 7, 33, 118] {
        let exact = BEYOND_DOUBLE + n;
        let name = format!("item-{n:03}");
        let part = name.clone();
        add(
            1,
            format!("filter[name]={name}"),
            Box::new(move |r| r.name.contains(&part)),
        );
        add(
            1,
            format!("filter[external_id]=eq|{exact}"),
            Box::new(move |r| r.external == exact),
        );
        add(
            1,
            format!("filter[qty]=gt|{n}.5"),
            Box::new(move |r| r.qty > n),
        );
        add(
            1,
            format!("filter[day]=gte|{:02}/03/2026", 1 + n % 28),
            Box::new(move |r| r.day > (n % 28) as u32),
        );

        let part = name.clone();
        add(
            2,
            format!("filter[label]=con::{name}&filter[status]=in::active;void"),
            Box::new(move |r| r.name.contains(&part) && r.status != "paused"),
        );
        add(
            2,
            format!("filter[qty]=bw::{n};{}", n + 20),
            Box::new(move |r| (n..=n + 20).contains(&r.qty)),
        );
        // The default delimiter means nothing to this tenant: the whole text is searched.
        add(2, "filter[name]=eq|T2-item-001".into(), Box::new(|_| false));

        add(
            3,
            format!("filter[qty|gte]={n}&filter[qty|lt]={}", n + 10),
            Box::new(move |r| r.qty >= n && r.qty < n + 10),
        );
        add(
            3,
            format!(
                "filter[external_id|eq]={exact}&filter[external_id|or:eq]={}",
                exact + 1
            ),
            Box::new(move |r| r.external == exact || r.external == exact + 1),
        );

        let prefix = format!("T4-item-{:02}", n / 10);
        let bare = prefix.clone();
        add(
            4,
            format!("filter[name]={bare}"),
            Box::new(move |r| r.name.starts_with(&prefix)),
        );
        add(
            4,
            format!("filter[qty]=mayor|{n}&filter[label]=paused"),
            Box::new(move |r| r.qty > n && r.status.starts_with("paused")),
        );
        add(
            4,
            format!("filter[name]=contiene|item-{n:03}"),
            Box::new(move |r| r.name.contains(&format!("item-{n:03}"))),
        );

        add(5, format!("filter[qty]={n}"), Box::new(move |r| r.qty >= n));
        add(
            5,
            format!("filter[day]=eq|2026-03-{:02}", 1 + n % 28),
            Box::new(move |r| r.day == 1 + (n % 28) as u32),
        );

        let payload = json!({"type": "group", "operator": "or", "children": [
            {"type": "condition", "op": "eq", "value": exact},
            {"type": "condition", "op": "eq", "value": 1.5},
        ]});
        add(
            6,
            format!("filter[external_id|expr]={payload}"),
            Box::new(move |r| r.external == exact),
        );
        add(
            6,
            "filter[status]=active".into(),
            Box::new(|r| r.status == "active"),
        );
    }
    cases
}

async fn listing(tenant: i64, query: &str) -> Result<Vec<Item>, String> {
    let request = QueryBuilderRequest::from_query(query).map_err(|error| error.to_string())?;
    let request = normalize(&request, &settings(tenant), &Parameters::default())
        .map_err(|error| error.to_string())?;
    let built = definition(tenant)
        .build("")
        .map_err(|error| error.to_string())?;
    QueryBuilder::new(of(tenant), request)
        .allowed_filters(built.filters)
        .allowed_sorts(built.sorts)
        .get()
        .await
        .map_err(|error| error.to_string())
}

fn of(tenant: i64) -> Builder<Item> {
    Item::query()
        .filter(col("tenant_id").eq(tenant))
        .order_by(col("id").asc())
}

/// A refusal that belongs to one tenant's definition or settings.
async fn refusals(tenant: i64) {
    match tenant {
        // `label` exists for tenants 2 and 4 only.
        1 => assert!(listing(1, "filter[label]=x").await.is_err()),
        // Only tenant 6 limits `status` to `active`.
        6 => assert!(listing(6, "filter[status]=paused").await.is_err()),
        _ => assert!(listing(tenant, "filter[status]=paused").await.is_ok()),
    }
}

async fn helpers(tenant: i64) {
    let page = DistinctValues::new(&definition(tenant))
        .paginate(of(tenant), &json!({"_dist": "name"}), Some(200))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(page.data.len(), ROWS as usize);
    let prefix = format!("T{tenant}-");
    for value in &page.data {
        assert!(value.as_str().unwrap().starts_with(&prefix), "{value}");
    }
    let page = RemoteSelect::new(&["name"])
        .per_page(200)
        .paginate(
            of(tenant),
            &RemoteSelectRequest::from_value(&json!({"search": "item-00"})),
        )
        .await
        .unwrap();
    assert_eq!(page.data.len(), 10);
    for option in &page.data {
        assert!(option.label.as_str().unwrap().starts_with(&prefix));
    }
}

async fn concurrent_requests_do_not_cross(rows: Arc<Vec<Row>>) {
    let cases = Arc::new(cases());
    let in_flight = Arc::new(AtomicUsize::new(0));
    let most = Arc::new(AtomicUsize::new(0));
    let mut tasks = Vec::with_capacity(REQUESTS);
    for n in 0..REQUESTS {
        let cases = Arc::clone(&cases);
        let rows = Arc::clone(&rows);
        let in_flight = Arc::clone(&in_flight);
        let most = Arc::clone(&most);
        tasks.push(laravel::task::spawn(async move {
            most.fetch_max(
                in_flight.fetch_add(1, Ordering::SeqCst) + 1,
                Ordering::SeqCst,
            );
            // A fixed scramble, so neighbouring tasks belong to different tenants.
            let case = &cases[(n * 7919) % cases.len()];
            let found = listing(case.tenant, &case.query)
                .await
                .unwrap_or_else(|error| panic!("tenant {} {}: {error}", case.tenant, case.query));
            assert!(found.iter().all(|item| item.tenant_id == case.tenant));
            let expected: Vec<i64> = rows
                .iter()
                .filter(|row| row.tenant == case.tenant && (case.keeps)(row))
                .map(|row| row.id)
                .collect();
            let found: Vec<i64> = found.iter().map(|item| item.id).collect();
            assert_eq!(found, expected, "tenant {} {}", case.tenant, case.query);
            if n % 25 == 0 {
                let tenant = 1 + (n / 25) as i64 % TENANTS;
                helpers(tenant).await;
                refusals(tenant).await;
            }
            in_flight.fetch_sub(1, Ordering::SeqCst);
        }));
    }
    let mut failures = vec![];
    for task in tasks {
        if let Err(error) = task.await {
            failures.push(error.to_string());
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {REQUESTS} requests failed, first: {}",
        failures.len(),
        failures[0]
    );
    let most = most.load(Ordering::SeqCst);
    assert!(most >= 64, "only {most} requests were in flight at once");
    println!("{REQUESTS} requests, up to {most} in flight");
}

#[test]
fn requests_do_not_cross() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(8)
        .enable_all()
        .build()
        .unwrap();
    let app = app();
    runtime.block_on(app.scope(async || {
        let rows = Arc::new(rows());
        seed(&rows).await;
        earlier_statements_do_not_change_a_later_answer().await;
        a_filter_keeps_its_own_statement().await;
        a_forged_cursor_changes_no_later_page().await;
        extreme_numbers_answer().await;
        concurrent_requests_do_not_cross(rows).await;
        run(SERVER, format!("drop database `{}`", database())).await;
    }));
}
