#![allow(dead_code)]
//! Shared MySQL setup. SQLite does not behave the same (JSON paths, collations, `LIKE` escapes,
//! date comparisons), so the suite runs on MySQL only: Quay service `tenancy-mysql`
//! (`quay start tenancy-mysql`, 127.0.0.1:33081). Each test binary gets its own database,
//! `qbc_<pid>`; databases of earlier runs are dropped when a binary starts.

use laravel::config::database::{ConnectionConfig, Database};
use laravel::db::{self, Builder, col, sqlx::AssertSqlSafe};
use laravel::testing::prelude::*;
use query_builder_custom::{AdvancedFilter, Config};
use serde_json::{Value, json};

const SERVER_URL: &str = "mysql://root:secret@127.0.0.1:33081";
const SERVER_CONNECTION: &str = "qbc_server";
const CONNECTION: &str = "qbc";

static PREPARED: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();

fn database() -> String {
    format!("qbc_{}", std::process::id())
}

pub fn app() -> Application {
    let url = format!("{SERVER_URL}/{}", database());
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", CONNECTION)
        .with_config(move |config, _| {
            let databases = config.section_mut::<Database>();
            databases.add_connection(CONNECTION, ConnectionConfig::new(url.clone()));
            databases.add_connection(SERVER_CONNECTION, ConnectionConfig::new(SERVER_URL));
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

/// First line of every test: create this binary's database and seed `items` once.
pub async fn prepare() {
    PREPARED.get_or_init(create_and_seed).await;
}

async fn create_and_seed() {
    let rows = db::connection(SERVER_CONNECTION)
        .unwrap()
        .query(AssertSqlSafe(
            "SELECT schema_name AS name FROM information_schema.schemata WHERE schema_name REGEXP '^qbc_[0-9]+$'".to_owned(),
        ))
        .select()
        .await
        .unwrap();
    let mine = database();
    for row in rows {
        let name: String = row.try_get("name").unwrap();
        if name != mine {
            run(
                SERVER_CONNECTION,
                format!("DROP DATABASE IF EXISTS `{name}`"),
            )
            .await;
        }
    }
    run(
        SERVER_CONNECTION,
        format!("DROP DATABASE IF EXISTS `{mine}`"),
    )
    .await;
    run(
        SERVER_CONNECTION,
        format!("CREATE DATABASE `{mine}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"),
    )
    .await;
    run(
        CONNECTION,
        "CREATE TABLE items (
            id INT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
            name VARCHAR(255) NOT NULL,
            note VARCHAR(255) NULL,
            status VARCHAR(32) NULL,
            score DECIMAL(10,2) NULL,
            event_date DATE NULL,
            created_at DATETIME NULL,
            meta JSON NULL,
            numbers JSON NULL
        )",
    )
    .await;
    run(
        CONNECTION,
        "CREATE TABLE moments (
            id INT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
            day DATE NULL,
            at DATETIME(6) NULL,
            ts TIMESTAMP(6) NULL,
            INDEX day_index (day), INDEX at_index (at), INDEX ts_index (ts)
        )",
    )
    .await;
    for moment in [
        "2024-02-28 23:59:59.999999",
        "2024-02-29 00:00:00.000000",
        "2024-02-29 12:00:00.000000",
        "2024-02-29 23:59:59.999999",
        "2024-03-01 00:00:00.000000",
        "2025-12-31 23:59:59.999999",
        "2026-01-01 00:00:00.000000",
        "2026-01-31 23:59:59.000000",
        "2026-02-01 00:00:00.000000",
    ] {
        run(CONNECTION, format!("INSERT INTO moments (day, at, ts) VALUES (LEFT('{moment}', 10), '{moment}', '{moment}')")).await;
    }
    run(
        CONNECTION,
        "INSERT INTO moments (day, at, ts) VALUES (NULL, NULL, NULL)",
    )
    .await;
    run(
        CONNECTION,
        "CREATE TABLE bool_items (
            id INT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
            name VARCHAR(255) NOT NULL,
            status VARCHAR(32) NOT NULL,
            score DECIMAL(10,2) NOT NULL,
            event_date DATE NOT NULL
        )",
    )
    .await;
    run(
        CONNECTION,
        "INSERT INTO bool_items (name, status, score, event_date) VALUES
            ('Alpha', 'active', 10, '2026-09-06'), ('Beta', 'paused', 20, '2026-08-28'),
            ('Gamma', 'archived', 30, '2007-05-03'), ('Delta', 'paused', 40, '2026-09-06')",
    )
    .await;
    run(
        CONNECTION,
        "CREATE TABLE clients (
            id BIGINT AUTO_INCREMENT PRIMARY KEY,
            name VARCHAR(255) NOT NULL,
            code VARCHAR(255) NOT NULL,
            status VARCHAR(32) NULL,
            created_at DATETIME NULL
        )",
    )
    .await;
    run(
        CONNECTION,
        "INSERT INTO clients (name, code, status, created_at) VALUES
            ('Norte Componentes', 'north', 'active', '2026-02-10 08:00:00'),
            ('Sur Partes', 'south', 'paused', '2026-02-12 10:00:00'),
            ('Centro', 'center', 'active', '2026-03-01 00:00:00'),
            ('Norte 2', 'north2', 'archived', '2026-03-05 09:30:00'),
            ('100% Real', 'real_1', NULL, NULL)",
    )
    .await;
    run(
        CONNECTION,
        "CREATE TABLE invoices (
            id INT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
            issued_at DATE NOT NULL,
            due DATE NULL,
            paid_at DATETIME NULL,
            quantity INT NOT NULL
        )",
    )
    .await;
    run(
        CONNECTION,
        "INSERT INTO invoices (issued_at, due, paid_at, quantity) VALUES
            ('2026-02-10', '2026-02-20', '2026-02-10 08:00:00', 5),
            ('2026-02-12', '2026-03-01', '2026-02-12 10:00:00', 20),
            ('2026-03-01', NULL, NULL, 7),
            ('2026-03-05', '2026-03-10', '2026-03-05 09:30:00', 12)",
    )
    .await;
    run(
        CONNECTION,
        "CREATE TABLE docs (
            id INT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
            name VARCHAR(255) NOT NULL,
            data JSON NULL
        )",
    )
    .await;
    run(
        CONNECTION,
        r#"INSERT INTO docs (name, data) VALUES
            ('Ana', '{"department":"sales","address":{"city":"Reynosa","zip":88700},"age":31}'),
            ('Beto', '{"department":"support","address":{"city":"Matamoros","zip":87300},"age":45}'),
            ('Carla', '{"department":"sales","address":{"city":"Reynosa","zip":88500},"age":28}'),
            ('Dani', NULL)"#,
    )
    .await;
    // Four rows read by most tests (ids 1-4), then rows for the literal-wildcard, date-time and
    // status tests (ids 5+).
    run(
        CONNECTION,
        r#"INSERT INTO items (name, note, status, score, event_date, created_at, meta, numbers) VALUES
            ('Alpha', NULL,   'active',   10.50, '2026-02-10', '2026-02-10 08:00:00', '{"label":"Alpha"}', '{"value":5}'),
            ('Alina', '',     'paused',   15.00, '2026-02-12', '2026-02-12 23:59:59', '{"label":"Alina"}', '{"value":7}'),
            ('Bob',   'memo', 'active',   20.00, '2026-02-15', '2026-02-15 00:00:00', '{"label":"Bob"}',   '{"value":20}'),
            ('Carl',  'note', 'archived', 30.00, NULL,         NULL,                  '{"label":"Carl"}',  '{"value":25}'),
            ('100% sure', NULL, NULL, NULL, NULL, NULL, NULL, NULL),
            ('100xx sure', NULL, NULL, NULL, NULL, NULL, NULL, NULL),
            ('under_score', NULL, NULL, NULL, NULL, NULL, NULL, NULL),
            ('underXscore', NULL, NULL, NULL, NULL, NULL, NULL, NULL),
            ('A|B', NULL, NULL, NULL, NULL, NULL, NULL, NULL)"#,
    )
    .await;
}

/// All items by id; filters only read, so tests share the rows.
pub fn items() -> Builder<()> {
    db::table("items").order_by(col("id").asc())
}

pub async fn names(query: Builder<()>) -> Vec<String> {
    query.pluck::<String>("name").await.unwrap()
}

/// The names `filter` keeps of the four main rows, for `value` on `property`.
pub async fn filtered(
    filter: &AdvancedFilter,
    value: impl Into<Value>,
    property: &str,
) -> Vec<String> {
    let query = filter
        .apply(items().filter(col("id").le(4)), &value.into(), property)
        .unwrap();
    names(query).await
}

pub fn op(operator: &str, value: &str) -> Value {
    json!([operator, value])
}

pub fn config_with(change: impl FnOnce(&mut Config)) -> Config {
    let mut config = Config::default();
    change(&mut config);
    config
}

/// Run SQL the test trusts and return the ids it selects.
pub async fn ids_of(sql: String) -> Vec<u32> {
    let rows = db::connection(CONNECTION)
        .unwrap()
        .query(AssertSqlSafe(sql))
        .select()
        .await
        .unwrap();
    rows.iter()
        .map(|row| row.try_get::<u32>("id").unwrap())
        .collect()
}

pub async fn ids(query: Builder<()>) -> Vec<u32> {
    query.pluck::<u32>("id").await.unwrap()
}

/// `EXPLAIN` of a query whose bindings are all text, as `possible_keys`.
pub async fn possible_keys(query: Builder<()>) -> Option<String> {
    let sql = query.to_sql().unwrap();
    let mut text = String::new();
    let mut bindings = sql.bindings().iter();
    for part in sql.text().split('?').enumerate() {
        if part.0 > 0 {
            match bindings.next() {
                Some(db::Value::Text(Some(value))) => text.push_str(&format!("'{value}'")),
                other => panic!("unexpected binding {other:?}"),
            }
        }
        text.push_str(part.1);
    }
    let rows = db::connection(CONNECTION)
        .unwrap()
        .query(AssertSqlSafe(format!("EXPLAIN {text}")))
        .select()
        .await
        .unwrap();
    rows[0].try_get::<Option<String>>("possible_keys").unwrap()
}

pub fn today(year: i16, month: i8, day: i8) -> laravel::time::civil::Date {
    laravel::time::civil::date(year, month, day)
}
