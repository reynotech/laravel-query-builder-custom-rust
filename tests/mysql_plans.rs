//! MySQL plans on a volume where the optimizer has a choice: 10 tenants, 200 000 orders, 400 000
//! order lines. Every query is explained with the bindings the application sends (a decimal or a
//! text parameter does not plan like a literal written into the SQL), and every helper of the crate
//! is held to the number of queries it sends.
//!
//! `cargo test --features mysql --test mysql_plans -- --nocapture` prints each plan.

use laravel::config::database::{ConnectionConfig, Database};
use laravel::db::{self, Builder, col, sqlx::AssertSqlSafe};
use laravel::model::{BelongsTo, HasMany, model};
use laravel::testing::prelude::*;
use query_builder_custom::{
    Addons, AdvancedFilter, Config, DistinctValues, Field, QueryDefinition, RemoteSelect,
    RemoteSelectRequest, Selectable, SelectableQuery,
};
use serde_json::{Value, json};
use spatie_query_builder::{QueryBuilder, QueryBuilderRequest};
use std::sync::{Arc, Mutex};

const SERVER_URL: &str = "mysql://root:secret@127.0.0.1:33081";
const SERVER: &str = "server";
const CONNECTION: &str = "plans";
const ORDERS: u32 = 200_000;
/// Rows of one tenant.
const TENANT_ROWS: u64 = ORDERS as u64 / 10;

#[model]
pub struct Customer {
    pub id: i64,
    pub tenant_id: i64,
    pub name: String,
}

#[model]
pub struct OrderItem {
    pub id: i64,
    pub order_id: i64,
    pub sku: String,
}

#[model]
pub struct Order {
    pub id: i64,
    pub tenant_id: i64,
    pub customer_id: i64,
    pub name: String,
    pub status: String,
    #[belongs_to]
    pub customer: BelongsTo<Customer>,
    #[has_many]
    pub order_items: HasMany<OrderItem>,
}

impl Selectable for Order {
    /// Reads a relation: an unloaded one panics, so it can never be queried row by row.
    fn selector(&self, _: Option<&str>) -> Value {
        json!({ "id": self.id, "name": self.name, "customer": self.customer.name })
    }
}

fn database() -> String {
    format!("qbc_plans_{}", std::process::id())
}

fn app() -> Application {
    let url = format!("{SERVER_URL}/{}", database());
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", CONNECTION)
        .with_config(move |config, _| {
            let databases = config.section_mut::<Database>();
            databases.add_connection(CONNECTION, ConnectionConfig::new(url.clone()));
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

/// `0..count` as a derived table of one column `n`, without raising any session limit.
fn numbers(count: u32) -> String {
    let digits = "(select 0 d union all select 1 union all select 2 union all select 3 union all \
                  select 4 union all select 5 union all select 6 union all select 7 union all \
                  select 8 union all select 9)";
    format!(
        "(select a.d + b.d * 10 + c.d * 100 + d.d * 1000 + e.d * 10000 + f.d * 100000 as n \
         from {digits} a, {digits} b, {digits} c, {digits} d, {digits} e, {digits} f) numbers \
         where n < {count}"
    )
}

async fn seed() {
    let database = database();
    run(SERVER, format!("drop database if exists `{database}`")).await;
    run(
        SERVER,
        format!("create database `{database}` character set utf8mb4 collate utf8mb4_unicode_ci"),
    )
    .await;
    run(
        CONNECTION,
        "create table customers (
            id bigint primary key, tenant_id bigint not null, name varchar(100) not null,
            index customers_tenant_name (tenant_id, name))",
    )
    .await;
    run(
        CONNECTION,
        "create table orders (
            id bigint primary key, tenant_id bigint not null, customer_id bigint not null,
            name varchar(100) not null, reference varchar(40) null, status varchar(20) not null,
            active tinyint(1) not null, quantity int not null, amount decimal(12,2) not null,
            weight double not null, external_id bigint not null, day date not null,
            created_at datetime not null, meta json not null,
            index orders_tenant_name (tenant_id, name),
            index orders_tenant_reference (tenant_id, reference),
            index orders_tenant_status (tenant_id, status),
            index orders_tenant_quantity (tenant_id, quantity),
            index orders_tenant_amount (tenant_id, amount),
            index orders_tenant_weight (tenant_id, weight),
            index orders_tenant_external (tenant_id, external_id),
            index orders_tenant_day (tenant_id, day),
            index orders_tenant_created (tenant_id, created_at),
            index orders_customer (customer_id))",
    )
    .await;
    run(
        CONNECTION,
        "create table order_items (
            id bigint primary key, order_id bigint not null, sku varchar(20) not null,
            index order_items_order_sku (order_id, sku), index order_items_sku (sku))",
    )
    .await;
    run(
        CONNECTION,
        format!(
            "insert into customers select n + 1, n % 10 + 1, concat('Customer ', lpad(n, 5, '0')) from {}",
            numbers(2000)
        ),
    )
    .await;
    // Ten tenants, three years, distinct names, and five statuses of which four are rare: with
    // values of 1% the optimizer has no doubt about the index of the column.
    run(
        CONNECTION,
        format!(
            "insert into orders select
                n + 1, n % 10 + 1, n % 2000 + 1,
                concat('Order ', lpad(n, 7, '0')),
                if(n % 50 < 5, null, concat('REF-', lpad(n % 5000, 5, '0'))),
                elt(1 + least((n div 10) % 100, 4), 'paused', 'archived', 'draft', 'void', 'active'),
                (n div 10) % 2, (n div 10) % 1000, ((n div 10) % 10000) / 4,
                ((n div 10) % 10000) / 4, 9007199254740000 + n,
                date_add('2024-01-01', interval (n div 10) % 1095 day),
                timestamp(date_add('2024-01-01', interval (n div 10) % 1095 day), sec_to_time((n * 37) % 86400)),
                json_object('value', n % 1000)
            from {}",
            numbers(ORDERS)
        ),
    )
    .await;
    run(
        CONNECTION,
        format!(
            "insert into order_items select n + 1, n div 2 + 1, concat('SKU-', lpad(n % 3000, 5, '0')) from {}",
            numbers(ORDERS * 2)
        ),
    )
    .await;
    run(CONNECTION, "analyze table customers, orders, order_items").await;
}

/// The constraint every query keeps.
fn tenant() -> Builder<Order> {
    Order::query().filter(col("orders.tenant_id").eq(3))
}

fn config() -> Config {
    Config {
        today: Some(laravel::time::civil::date(2026, 3, 10)),
        ..Config::default()
    }
}

#[derive(Debug)]
struct Plan {
    table: String,
    access: String,
    key: String,
    rows: u64,
    extra: String,
}

async fn explain(sql: &str, bindings: &[db::Value<'static>]) -> Vec<Plan> {
    let mut query = db::connection(CONNECTION)
        .unwrap()
        .query(AssertSqlSafe(format!("explain format=traditional {sql}")));
    for binding in bindings {
        query = query.bind(binding.clone());
    }
    let plans: Vec<Plan> = query
        .select()
        .await
        .unwrap()
        .iter()
        .map(|row| {
            let text = |name: &str| {
                row.try_get::<Option<String>>(name)
                    .unwrap()
                    .unwrap_or_default()
            };
            Plan {
                table: text("table"),
                access: text("type"),
                key: text("key"),
                rows: row.try_get::<Option<u64>>("rows").unwrap().unwrap_or(0),
                extra: text("Extra"),
            }
        })
        .collect();
    println!("   {sql:.300}");
    for plan in &plans {
        println!(
            "   {:12} {:8} key={} rows={} {}",
            plan.table, plan.access, plan.key, plan.rows, plan.extra
        );
    }
    plans
}

/// What the plan of a filtered query must do.
#[derive(Clone, Copy)]
enum Reads {
    /// Only the part of this index the condition names.
    Index(&'static str),
    /// Every row of the tenant: nothing an index could narrow (a leading wildcard, a negation, a
    /// value of most rows, a JSON path, a text column compared with a number).
    Tenant,
}

async fn assert_plan(label: &str, query: Builder<Order>, reads: Reads) {
    println!("== {label}");
    let sql = query.to_sql().unwrap();
    let text = sql.text().to_lowercase();
    // A function around a column stops MySQL from using its index.
    for function in ["date(", "month(", "year(", "cast(", "lower(", "concat("] {
        assert!(!text.contains(function), "{label}: {text}");
    }
    let plans = explain(sql.text(), sql.bindings()).await;
    let plan = plans.iter().find(|plan| plan.table == "orders").unwrap();
    match reads {
        Reads::Index(index) => {
            assert_eq!(plan.key, index, "{label}: {plan:?}");
            assert!(
                ["range", "ref", "ref_or_null"].contains(&plan.access.as_str()),
                "{label}: {plan:?}"
            );
            assert!(plan.rows < TENANT_ROWS, "{label}: {plan:?}");
        }
        Reads::Tenant => {
            assert_eq!(plan.access, "ref", "{label}: {plan:?}");
            assert!(plan.rows >= TENANT_ROWS / 2, "{label}: {plan:?}");
        }
    }
}

fn filtered(filter: AdvancedFilter, value: Value, column: &str) -> Builder<Order> {
    filter
        .config(config())
        .apply(tenant(), &value, column)
        .unwrap()
}

/// Dates are bounds on the bare column, DATE and DATETIME alike.
async fn date_plans() {
    use Reads::{Index, Tenant};
    for (value, selective) in [
        ("eq|10/03/2025", true),
        ("neq|10/03/2025", false),
        ("lt|10/01/2024", true),
        ("lte|10/01/2024", true),
        ("gt|20/12/2026", true),
        ("gte|20/12/2026", true),
        ("bw|01/03/2025,07/03/2025", true),
        ("in|01/03/2025,07/04/2025,09/05/2026", true),
        ("relative|last_week", true),
        ("my|03/2025", true),
        ("bmy|03/2025,04/2025", true),
        ("null|", true),
        ("nnull|", false),
    ] {
        for (column, index) in [
            ("day", "orders_tenant_day"),
            ("created_at", "orders_tenant_created"),
        ] {
            let reads = if selective { Index(index) } else { Tenant };
            let query = filtered(AdvancedFilter::date(), json!(value), column);
            assert_plan(&format!("date {column} {value}"), query, reads).await;
        }
    }
    // A date `in` writes one range per date: the default limit of 500 still plans as ranges.
    let many = (2024..=2025)
        .flat_map(|year| (1..=12).map(move |month| (year, month)))
        .flat_map(|(year, month)| (1..=28).map(move |day| format!("{day:02}/{month:02}/{year}")))
        .take(500)
        .collect::<Vec<_>>()
        .join(",");
    let query = filtered(AdvancedFilter::date(), json!(format!("in|{many}")), "day");
    assert_plan("date day in (500 days)", query, Index("orders_tenant_day")).await;
    for value in [
        "eq|10/03/2025 08:00 am",
        "bw|10/03/2025 08:00 am,11/03/2025 08:00 am",
        "in|10/03/2025 08:00 am,11/03/2025 08:00 am",
    ] {
        let query = filtered(AdvancedFilter::date_time(), json!(value), "created_at");
        let label = format!("date-time {value}");
        assert_plan(&label, query, Index("orders_tenant_created")).await;
    }
}

/// An equality, a prefix and a list use the index; a leading wildcard or a negation cannot.
async fn string_plans() {
    use Reads::{Index, Tenant};
    let name = Index("orders_tenant_name");
    let reference = Index("orders_tenant_reference");
    for (value, column, reads) in [
        ("eq|Order 0000012", "name", name),
        ("bw|Order 000001", "name", name),
        ("in|Order 0000012,Order 0000022", "name", name),
        ("neq|Order 0000012", "name", Tenant),
        ("con|000012", "name", Tenant),
        ("ncon|000012", "name", Tenant),
        ("ew|012", "name", Tenant),
        ("nbw|Order 000001", "name", Tenant),
        ("new|012", "name", Tenant),
        ("nin|Order 0000012", "name", Tenant),
        ("eq|REF-00012", "reference", reference),
        ("null|", "reference", reference),
        ("nnull|", "reference", Tenant),
        ("con|12", "meta->value", Tenant),
    ] {
        let query = filtered(AdvancedFilter::string(), json!(value), column);
        assert_plan(&format!("string {column} {value}"), query, reads).await;
    }
}

async fn number_and_select_plans() {
    use Reads::{Index, Tenant};
    let quantity = Index("orders_tenant_quantity");
    let amount = Index("orders_tenant_amount");
    let weight = Index("orders_tenant_weight");
    let external = Index("orders_tenant_external");
    for (value, column, reads) in [
        ("eq|12", "quantity", quantity),
        ("gte|995", "quantity", quantity),
        ("bw|10,12", "quantity", quantity),
        ("in|1,2,3", "quantity", quantity),
        ("gt|997.5", "quantity", quantity),
        ("nin|1,2,3", "quantity", Tenant),
        // Fractions are bound as decimals: DECIMAL and DOUBLE columns keep their index.
        ("eq|12", "amount", amount),
        ("eq|12.25", "amount", amount),
        ("lt|2.5", "amount", amount),
        ("bw|10.25,11.75", "amount", amount),
        ("in|10.25,11.75", "amount", amount),
        ("eq|1.225e1", "amount", amount),
        ("eq|12.25", "weight", weight),
        ("lt|2.5", "weight", weight),
        ("in|10.25,11.75", "weight", weight),
        ("eq|9007199254740992", "external_id", external),
        (
            "in|9007199254740992,9007199254741002",
            "external_id",
            external,
        ),
        ("eq|12", "meta->value", Tenant),
        // A number filter on a text column: MySQL converts every row. Use a string filter.
        ("eq|12", "reference", Tenant),
    ] {
        let query = filtered(AdvancedFilter::number(), json!(value), column);
        assert_plan(&format!("number {column} {value}"), query, reads).await;
    }

    let status = Index("orders_tenant_status");
    for (value, column, reads) in [
        (json!("paused"), "status", status),
        (json!("in|paused,void"), "status", status),
        (json!("nin|paused,void"), "status", Tenant),
        (json!("12"), "quantity", quantity),
        (json!("in|1,2,3"), "quantity", quantity),
        (json!("12.25"), "amount", amount),
        (json!("9007199254740992"), "external_id", external),
        (json!("2025-03-10"), "day", Index("orders_tenant_day")),
    ] {
        let label = format!("select {column} {value}");
        let query = filtered(AdvancedFilter::select(), value, column);
        assert_plan(&label, query, reads).await;
    }

    // One field's `or` stays inside the tenant, over one index.
    let mut v2 = config();
    v2.filters.spatie_v2.enabled = true;
    let request =
        QueryBuilderRequest::from_query("filter[quantity|lt]=3&filter[quantity|or:gt]=996")
            .unwrap();
    let request = query_builder_custom::normalize(&request, &v2, &Default::default()).unwrap();
    let query = QueryBuilder::new(tenant(), request)
        .allowed_filters([AdvancedFilter::number().config(v2).allowed("quantity")])
        .build()
        .unwrap();
    assert_plan("spatie-v2 quantity or", query, quantity).await;
}

/// A related column: through a join the application wrote, and through `exists` from a condition.
async fn relation_plans() {
    println!("== join customers.name");
    let joined = tenant().join(
        "customers",
        col("customers.id").eq(col("orders.customer_id")),
    );
    let query = AdvancedFilter::string()
        .apply(joined, &json!("bw|Customer 0001"), "customers.name")
        .unwrap();
    let sql = query.to_sql().unwrap();
    for plan in explain(sql.text(), sql.bindings()).await {
        assert!(!plan.key.is_empty(), "{plan:?}");
        assert_ne!(plan.access, "ALL", "{plan:?}");
    }

    for value in ["eq|SKU-00012", "bw|SKU-0001"] {
        println!("== exists order_items.sku {value}");
        let sku = AdvancedFilter::string()
            .condition(&json!(value), "sku")
            .unwrap()
            .unwrap();
        let sql = tenant()
            .has_where(Order::order_items, sku)
            .to_sql()
            .unwrap();
        let plans = explain(sql.text(), sql.bindings()).await;
        let items = plans
            .iter()
            .find(|plan| plan.table == "order_items")
            .unwrap();
        assert_eq!(items.key, "order_items_sku", "{items:?}");
    }
}

type Log = Arc<Mutex<Vec<String>>>;

fn record() -> Log {
    let queries = Log::default();
    let log = Arc::clone(&queries);
    db::listen(move |query| {
        if !query.sql.starts_with("explain") {
            log.lock().unwrap().push(query.sql.clone());
        }
    });
    queries
}

/// The queries sent since the last call.
fn sent(queries: &Log) -> Vec<String> {
    std::mem::take(&mut *queries.lock().unwrap())
}

fn definition() -> QueryDefinition<Order> {
    QueryDefinition::<Order>::new("orders")
        .config(config())
        .fields([
            Field::simple("name"),
            Field::new("status").filter(AdvancedFilter::select()),
            Field::new("day").filter(AdvancedFilter::date()).sortable(),
            Field::new("quantity").filter(AdvancedFilter::number()),
            Field::new("reference"),
        ])
}

/// No count the answer does not need, and no query per row.
async fn query_counts(queries: &Log) {
    let built = definition().build(Addons::none()).unwrap();
    let request = QueryBuilderRequest::from_query(
        "filter[status]=in|paused,active&filter[day]=my|03/2025&sort=-day&page=2",
    )
    .unwrap();
    let page = QueryBuilder::new(tenant().with(Order::customer), request)
        .allowed_filters(built.filters)
        .allowed_sorts(built.sorts)
        .paginate(25, 2)
        .await
        .unwrap();
    assert_eq!(page.items().len(), 25);
    // The application asked for totals: the count, the page and one query for the relation.
    let listing = sent(queries);
    assert_eq!(listing.len(), 3, "{listing:#?}");

    let uncounted = |label: &str| {
        let sql = sent(queries);
        assert_eq!(sql.len(), 2, "{label}: {sql:#?}");
        assert!(!sql[0].contains("count("), "{label}: {sql:#?}");
        assert!(sql[1].contains("from `customers`"), "{label}: {sql:#?}");
    };
    let remote = RemoteSelect::new(&["name", "reference"])
        .per_page(25)
        .selector(None)
        .label_value("customer", "id");
    for (search, page) in [("", 1), ("00012", 1), ("", 400)] {
        let request = RemoteSelectRequest {
            search: search.into(),
            page,
        };
        let query = tenant().with(Order::customer).order_by(col("name").asc());
        let options = remote.paginate_selectable(query, &request).await.unwrap();
        assert!(!options.data.is_empty());
        uncounted("remote select");
    }
    let query = tenant().with(Order::customer).order_by(col("id").asc());
    assert_eq!(
        query.to_select_paginate(25, 3).await.unwrap().data.len(),
        25
    );
    uncounted("to_select_paginate");
    let query = tenant().with(Order::customer).limit(50);
    assert_eq!(query.to_select(None).await.unwrap().len(), 50);
    uncounted("to_select");
}

/// One query per page of distinct values, read from the index of the column without sorting.
async fn distinct_plans(queries: &Log) {
    let definition = definition();
    let text = |value: &str| db::Value::Text(Some(value.to_owned().into()));
    for (field, index, after) in [
        ("status", "orders_tenant_status", text("archived")),
        ("name", "orders_tenant_name", text("Order 0100002")),
        ("reference", "orders_tenant_reference", text("REF-00100")),
        (
            "quantity",
            "orders_tenant_quantity",
            db::Value::BigInteger(Some(500)),
        ),
        (
            "day",
            "orders_tenant_day",
            db::Value::Date(Some(laravel::time::civil::date(2025, 1, 1))),
        ),
    ] {
        println!("== distinct {field}");
        let distinct = DistinctValues::new(&definition);
        let first = distinct
            .paginate(tenant(), &json!({"_dist": field}), Some(3))
            .await
            .unwrap()
            .unwrap();
        let next = json!({"_dist": field, "_dcur": first.next_cursor});
        distinct.paginate(tenant(), &next, Some(3)).await.unwrap();
        let page = RemoteSelectRequest {
            search: String::new(),
            page: 2,
        };
        distinct
            .select_paginate(tenant(), &page, field, Some(3))
            .await
            .unwrap();
        let statements = sent(queries);
        assert_eq!(statements.len(), 3, "{field}: {statements:#?}");
        let tenant = db::Value::Integer(Some(3));
        let bindings = [
            vec![tenant.clone()],
            vec![tenant.clone(), after],
            vec![tenant],
        ];
        for (statement, bindings) in statements.iter().zip(bindings) {
            assert!(!statement.contains("count("), "{statement}");
            let plans = explain(statement, &bindings).await;
            let plan = &plans[0];
            assert_eq!(plan.key, index, "{field}: {plan:?}");
            assert!(plan.extra.contains("Using index"), "{field}: {plan:?}");
            assert!(!plan.extra.contains("filesort"), "{field}: {plan:?}");
            assert!(!plan.extra.contains("temporary"), "{field}: {plan:?}");
        }
    }
    // A search is a `like` with a leading wildcard: it reads the tenant's entries of the index.
    DistinctValues::new(&definition)
        .paginate(tenant(), &json!({"_dist": "name", "_fdist": "00012"}), None)
        .await
        .unwrap();
    assert_eq!(sent(queries).len(), 1);
}

/// Milliseconds of the best of five runs: printed for the record, not asserted.
async fn time(label: &str, sql: &str) {
    let mut best = f64::MAX;
    for _ in 0..5 {
        let start = std::time::Instant::now();
        db::connection(CONNECTION)
            .unwrap()
            .query(AssertSqlSafe(sql.to_owned()))
            .select()
            .await
            .unwrap();
        best = best.min(start.elapsed().as_secs_f64() * 1000.0);
    }
    println!("{label:32} {best:8.2} ms");
}

async fn timings() {
    println!(
        "== bounds on the bare column against the wrapped column, one tenant of {TENANT_ROWS}"
    );
    let from = "select * from orders where tenant_id = 3 and";
    for (label, condition) in [
        (
            "month: bounds",
            "day >= '2025-03-01' and day < '2025-04-01'",
        ),
        (
            "month: MONTH() and YEAR()",
            "month(day) = 3 and year(day) = 2025",
        ),
        (
            "day: bounds",
            "created_at >= '2025-03-10' and created_at < '2025-03-11'",
        ),
        ("day: DATE()", "date(created_at) = '2025-03-10'"),
        ("prefix like", "name like 'Order 000001%'"),
        ("contains like", "name like '%000012%'"),
    ] {
        time(label, &format!("{from} {condition}")).await;
    }
}

#[laravel::test(app = app)]
async fn plans() {
    seed().await;
    date_plans().await;
    string_plans().await;
    number_and_select_plans().await;
    relation_plans().await;
    let queries = record();
    query_counts(&queries).await;
    distinct_plans(&queries).await;
    timings().await;
    run(SERVER, format!("drop database `{}`", database())).await;
}
