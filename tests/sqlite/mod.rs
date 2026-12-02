#![allow(dead_code)]
//! SQLite in memory, for the tests that need no server. Two tenants share the table, so every test
//! can tell whether a filter reached past the constraint already on the query.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use laravel::config::database::{ConnectionConfig, Database};
use laravel::db::{self, Builder, col, sqlx::AssertSqlSafe};
use laravel::model::model;
use laravel::testing::prelude::*;
use query_builder_custom::{AdvancedFilter, Config};
use serde_json::{Value, json};

pub const CONNECTION: &str = "memory";

#[model]
pub struct Client {
    pub id: i64,
    pub tenant_id: i64,
    pub name: String,
    pub status: Option<String>,
    pub active: bool,
    pub score: Option<f64>,
    pub day: Option<String>,
    pub seen_at: Option<String>,
    pub meta: Option<String>,
}

pub fn app() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", CONNECTION)
        .with_config(|config, _| {
            config
                .section_mut::<Database>()
                .add_connection(CONNECTION, ConnectionConfig::new("sqlite::memory:"));
        })
        .create()
}

pub async fn run(sql: &str) {
    db::connection(CONNECTION)
        .unwrap()
        .query(AssertSqlSafe(sql.to_owned()))
        .unprepared()
        .await
        .unwrap();
}

pub async fn seed() {
    run("CREATE TABLE clients (id INTEGER PRIMARY KEY, tenant_id INTEGER NOT NULL, name TEXT NOT NULL,
            status TEXT NULL, active BOOLEAN NOT NULL, score REAL NULL, day DATE NULL,
            seen_at DATETIME NULL, meta TEXT NULL)")
    .await;
    run(r#"INSERT INTO clients (id, tenant_id, name, status, active, score, day, seen_at, meta) VALUES
        (1, 1, 'Alpha', 'active', 1, 10.5, '2026-01-10', '2026-01-10 08:00:00', '{"value":5}'),
        (2, 1, '50% off', 'paused', 0, 20, '2026-02-10', '2026-02-10 08:00:00', '{"value":7}'),
        (3, 1, 'a_b', NULL, 1, NULL, NULL, NULL, NULL),
        (4, 1, 'true story', 'active', 1, 30, '2026-03-10', '2026-03-10 08:00:30', '{"value":20}'),
        (5, 1, 'Beta', '', 0, 5, '2026-03-10', '2026-03-10 23:59:59', '{"value":25}'),
        (6, 2, 'SECRET', 'paused', 1, 99, '2026-03-10', '2026-03-10 08:00:00', '{"value":1}')"#)
    .await;
}

/// The rows of tenant 1: the constraint every filtered query must keep.
pub fn tenant() -> Builder<Client> {
    Client::query().filter(col("tenant_id").eq(1))
}

pub const TENANT_SQL: &str = "select * from `clients` where `tenant_id` = ?";

pub fn sql<M>(query: &Builder<M>) -> String {
    query.to_sql().unwrap().text().to_owned()
}

pub fn bindings<M>(query: &Builder<M>) -> String {
    format!("{:?}", query.to_sql().unwrap().bindings())
}

pub async fn ids(query: Builder<Client>) -> Vec<i64> {
    query
        .order_by(col("id").asc())
        .get()
        .await
        .unwrap()
        .into_iter()
        .map(|client| client.id)
        .collect()
}

/// The ids of tenant 1 that `filter` keeps.
pub async fn kept(filter: &AdvancedFilter, value: Value, property: &str) -> Vec<i64> {
    ids(filter.apply(tenant(), &value, property).unwrap()).await
}

pub fn config_with(change: impl FnOnce(&mut Config)) -> Config {
    let mut config = Config::default();
    change(&mut config);
    config
}

pub fn v2() -> Config {
    config_with(|c| {
        c.filters.spatie_v2.enabled = true;
        c.today = Some(laravel::time::civil::date(2026, 3, 10));
    })
}

/// A boolean expression as the adapter hands it to a filter.
pub fn expression(payload: Value) -> Value {
    Value::String(format!(
        "__reynotech_boolean_filter_expression__:{}",
        URL_SAFE_NO_PAD.encode(payload.to_string())
    ))
}

/// A `spatie-v2` conditions marker, as a client could also forge it.
pub fn conditions(list: Value) -> Value {
    Value::String(format!(
        "__reynotech_spatie_v2_conditions__:{}",
        URL_SAFE_NO_PAD.encode(list.to_string())
    ))
}

pub fn condition(operator: &str, value: Value) -> Value {
    json!({"type": "condition", "op": operator, "value": value})
}

/// The queries sent while the application runs, in order.
pub fn record_queries() -> std::sync::Arc<std::sync::Mutex<Vec<String>>> {
    let queries = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = std::sync::Arc::clone(&queries);
    db::listen(move |query| log.lock().unwrap().push(query.sql.clone()));
    queries
}
