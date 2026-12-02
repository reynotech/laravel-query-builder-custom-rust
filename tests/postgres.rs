//! PostgreSQL. **Never run yet**: prepared for a disposable server.
//!
//! ```sh
//! QUERY_BUILDER_CUSTOM_TEST_POSTGRES_URL=postgres://... \
//!     cargo test --features postgres --test postgres -- --ignored
//! ```
//!
//! Each test creates one schema, `qbc_pg_<pid>_<test>`, works only inside it through `search_path`,
//! and drops it at the end. Nothing else is created, changed or dropped.
//!
//! The tests state what the filters should answer. `dates_compare_with_date_columns`,
//! `selects_compare_with_typed_columns` (both QB-11) and
//! `a_statement_serves_every_type_a_request_can_send` are expected to fail until the crate or the
//! driver changes; a failure there is the finding, not a broken test.
#![cfg(feature = "postgres")]

use laravel::config::database::{ConnectionConfig, Database};
use laravel::db::{self, Builder, col, sqlx::AssertSqlSafe};
use laravel::model::model;
use laravel::testing::prelude::*;
use query_builder_custom::{
    AdvancedFilter, Config, DistinctValues, Field, QueryDefinition, RemoteSelect,
    RemoteSelectRequest,
};
use serde_json::{Value, json};
use spatie_query_builder::{Parameters, QueryBuilder, QueryBuilderRequest};

const URL_VARIABLE: &str = "QUERY_BUILDER_CUSTOM_TEST_POSTGRES_URL";
const CONNECTION: &str = "pg";
const SERVER: &str = "pg_server";

#[model]
pub struct Record {
    pub id: i64,
    pub name: String,
}

async fn run(connection: &str, sql: impl Into<String>) {
    db::connection(connection)
        .unwrap()
        .query(AssertSqlSafe(sql.into()))
        .unprepared()
        .await
        .unwrap();
}

/// Run `body` against a schema of its own, with the two tenants of [`seed`], and drop the schema
/// whether the body passed or not.
fn in_a_schema<F>(name: &str, body: impl FnOnce() -> F + Send + 'static)
where
    F: Future<Output = ()> + Send + 'static,
{
    let url = std::env::var(URL_VARIABLE).unwrap_or_else(|_| panic!("set {URL_VARIABLE}"));
    let schema = format!("qbc_pg_{}_{name}", std::process::id());
    let separator = if url.contains('?') { '&' } else { '?' };
    let scoped = format!("{url}{separator}options[search_path]={schema}");
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", CONNECTION)
        .with_config(move |config, _| {
            let databases = config.section_mut::<Database>();
            // One connection: every statement of a test is prepared and reused on it.
            let mut one = ConnectionConfig::new(scoped.clone());
            one.max_connections = 1;
            databases.add_connection(CONNECTION, one);
            databases.add_connection(SERVER, ConnectionConfig::new(url.clone()));
        })
        .create();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(app.scope(async move || {
        // No `if not exists`: an existing schema is not ours, and the test must not drop it.
        run(SERVER, format!("create schema \"{schema}\"")).await;
        let result = laravel::task::spawn(async move {
            seed().await;
            body().await;
        })
        .await;
        run(SERVER, format!("drop schema \"{schema}\" cascade")).await;
        if let Err(error) = result {
            std::panic::resume_unwind(error.into_panic());
        }
    }));
}

async fn seed() {
    run(
        CONNECTION,
        "create table records (
            id bigint primary key, tenant_id bigint not null, name text not null, status text null,
            flag boolean not null, qty integer null, big bigint null, amount numeric(12,2) null,
            weight double precision null, day date null, at timestamp null, meta jsonb null)",
    )
    .await;
    run(
        CONNECTION,
        r#"insert into records values
            (1, 1, 'Alpha', 'active', true, 5, 9007199254740992, 10.50, 10.5, '2026-01-10', '2026-01-10 08:00:00', '{"label":"Alpha","n":5}'),
            (2, 1, '50% off', 'paused', false, 20, 9007199254740993, 20.00, 20, '2026-02-10', '2026-02-10 08:00:00', '{"label":"Beta","n":7}'),
            (3, 1, 'a_b', null, true, null, null, null, null, null, null, null),
            (4, 1, 'axb', '', false, 30, 1, 0.00, 0, '2026-03-10', '2026-03-10 23:59:59', '{"label":"","n":25}'),
            (5, 2, 'Alpha', 'active', true, 5, 9007199254740993, 10.50, 10.5, '2026-03-10', '2026-03-10 08:00:00', '{"label":"Alpha","n":5}')"#,
    )
    .await;
}

fn tenant() -> Builder<Record> {
    Record::query().filter(col("tenant_id").eq(1))
}

fn config() -> Config {
    Config {
        today: Some(laravel::time::civil::date(2026, 3, 10)),
        ..Config::default()
    }
}

/// Assert the ids of tenant 1 a filter keeps, reporting the database error of one that fails.
async fn keeps(filter: &AdvancedFilter, value: &str, column: &str, expected: &[i64]) {
    let query = filter
        .clone()
        .config(config())
        .apply(tenant(), &json!(value), column)
        .unwrap();
    let rows = query
        .order_by(col("id").asc())
        .get()
        .await
        .unwrap_or_else(|error| panic!("{column} {value}: {error}"));
    let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
    assert_eq!(ids, expected, "{column} {value}");
}

#[test]
#[ignore = "needs a PostgreSQL URL in QUERY_BUILDER_CUSTOM_TEST_POSTGRES_URL"]
fn strings_match_without_case_and_wildcards_are_literal() {
    in_a_schema("strings", || async {
        let string = AdvancedFilter::string();
        for (value, expected) in [
            ("eq|Alpha", &[1][..]),
            ("neq|Alpha", &[2, 3, 4]),
            // `ilike`: the PHP package writes `like`, which is case-sensitive here.
            ("con|ALPHA", &[1]),
            ("bw|a", &[1, 3, 4]),
            ("ew|B", &[3, 4]),
            ("ncon|a", &[2]),
            ("con|%", &[2]),
            ("con|_", &[3]),
            ("in|Alpha,a_b", &[1, 3]),
            ("nin|Alpha,a_b", &[2, 4]),
        ] {
            keeps(&string, value, "name", expected).await;
        }
        keeps(&string, "null|", "status", &[3, 4]).await;
        keeps(&string, "nnull|", "status", &[1, 2]).await;
        keeps(&string, "con|alp", "meta->label", &[1]).await;
        keeps(&string, "null|", "meta->label", &[3, 4]).await;
    });
}

#[test]
#[ignore = "needs a PostgreSQL URL in QUERY_BUILDER_CUSTOM_TEST_POSTGRES_URL"]
fn integers_compare_with_numeric_columns() {
    in_a_schema("integers", || async {
        let number = AdvancedFilter::number();
        keeps(&number, "eq|5", "qty", &[1]).await;
        keeps(&number, "gt|5", "qty", &[2, 4]).await;
        keeps(&number, "bw|5,20", "qty", &[1, 2]).await;
        keeps(&number, "in|5,30", "qty", &[1, 4]).await;
        keeps(&number, "eq|9007199254740993", "big", &[2]).await;
        keeps(&number, "eq|20", "amount", &[2]).await;
        keeps(&number, "lt|15", "weight", &[1, 4]).await;
        keeps(&number, "null|", "qty", &[3]).await;
    });
}

#[test]
#[ignore = "needs a PostgreSQL URL in QUERY_BUILDER_CUSTOM_TEST_POSTGRES_URL"]
fn fractions_compare_with_numeric_columns() {
    in_a_schema("fractions", || async {
        let number = AdvancedFilter::number();
        keeps(&number, "eq|10.50", "amount", &[1]).await;
        keeps(&number, "gt|10.25", "amount", &[1, 2]).await;
        keeps(&number, "eq|10.5", "weight", &[1]).await;
        keeps(&number, "in|10.5,1e1", "weight", &[1]).await;
    });
}

#[test]
#[ignore = "needs a PostgreSQL URL in QUERY_BUILDER_CUSTOM_TEST_POSTGRES_URL"]
fn numbers_compare_with_a_json_path() {
    in_a_schema("json_numbers", || async {
        let number = AdvancedFilter::number();
        keeps(&number, "gt|6", "meta->n", &[2, 4]).await;
        keeps(&number, "eq|7", "meta->n", &[2]).await;
    });
}

/// QB-11: the values are bound as text.
#[test]
#[ignore = "needs a PostgreSQL URL in QUERY_BUILDER_CUSTOM_TEST_POSTGRES_URL"]
fn dates_compare_with_date_columns() {
    in_a_schema("dates", || async {
        let date = AdvancedFilter::date();
        for column in ["day", "at"] {
            keeps(&date, "eq|10/03/2026", column, &[4]).await;
            keeps(&date, "lt|01/02/2026", column, &[1]).await;
            keeps(&date, "bw|01/01/2026,28/02/2026", column, &[1, 2]).await;
            keeps(&date, "my|02/2026", column, &[2]).await;
            keeps(&date, "relative|today", column, &[4]).await;
            keeps(&date, "null|", column, &[3]).await;
        }
        let moment = AdvancedFilter::date_time();
        keeps(&moment, "eq|10/01/2026 08:00 am", "at", &[1]).await;
    });
}

/// QB-11: the values are bound as text.
#[test]
#[ignore = "needs a PostgreSQL URL in QUERY_BUILDER_CUSTOM_TEST_POSTGRES_URL"]
fn selects_compare_with_typed_columns() {
    in_a_schema("selects", || async {
        let select = AdvancedFilter::select();
        keeps(&select, "active", "status", &[1]).await;
        keeps(&select, "in|active,paused", "status", &[1, 2]).await;
        keeps(&select, "5", "qty", &[1]).await;
        keeps(&select, "9007199254740993", "big", &[2]).await;
        keeps(&select, "true", "flag", &[1, 3]).await;
        keeps(&select, "2026-03-10", "day", &[4]).await;
    });
}

/// The driver caches a prepared statement under its SQL text alone, with the parameter types of the
/// first request (`sqlx-postgres` 0.9.1, `get_or_prepare`). The same SQL binds an integer or a
/// decimal as the request writes its number, so a later request may not be readable. If this fails,
/// `?statement-cache-capacity=0` in the connection URL is the setting to try.
#[test]
#[ignore = "needs a PostgreSQL URL in QUERY_BUILDER_CUSTOM_TEST_POSTGRES_URL"]
fn a_statement_serves_every_type_a_request_can_send() {
    in_a_schema("statement_types", || async {
        let number = AdvancedFilter::number();
        for _ in 0..2 {
            keeps(&number, "eq|20", "amount", &[2]).await;
            keeps(&number, "eq|10.50", "amount", &[1]).await;
            keeps(&number, "eq|0.0", "amount", &[4]).await;
            keeps(&number, "eq|20", "amount", &[2]).await;
        }
        for _ in 0..2 {
            keeps(&number, "gt|10.25", "weight", &[1, 2]).await;
            keeps(&number, "gt|10", "weight", &[1, 2]).await;
        }
    });
}

#[test]
#[ignore = "needs a PostgreSQL URL in QUERY_BUILDER_CUSTOM_TEST_POSTGRES_URL"]
fn distinct_values_and_remote_select_stay_in_the_tenant() {
    in_a_schema("listing", || async {
        let definition = QueryDefinition::<Record>::new("records")
            .config(config())
            .fields([Field::simple("name"), Field::simple("status")]);
        let distinct = DistinctValues::new(&definition);
        let first = distinct
            .paginate(tenant(), &json!({ "_dist": "name" }), Some(2))
            .await
            .unwrap()
            .unwrap();
        let next = json!({ "_dist": "name", "_dcur": first.next_cursor });
        let second = distinct
            .paginate(tenant(), &next, Some(2))
            .await
            .unwrap()
            .unwrap();
        let mut values: Vec<Value> = first.data;
        values.extend(second.data);
        assert_eq!(values.len(), 4, "{values:?}");
        assert_eq!(second.next_cursor, None);

        let request = RemoteSelectRequest {
            search: "ALPHA".into(),
            page: 1,
        };
        let page = distinct
            .select_paginate(tenant(), &request, "name", Some(5))
            .await
            .unwrap();
        assert_eq!(page.data.len(), 1);
        let page = RemoteSelect::new(&["name"])
            .paginate(tenant(), &request)
            .await
            .unwrap();
        assert_eq!(page.data.len(), 1);
        assert_eq!(page.data[0].value, json!(1));
    });
}

#[test]
#[ignore = "needs a PostgreSQL URL in QUERY_BUILDER_CUSTOM_TEST_POSTGRES_URL"]
fn an_or_of_one_field_stays_inside_the_tenant() {
    in_a_schema("tenant", || async {
        let mut settings = config();
        settings.filters.spatie_v2.enabled = true;
        let request =
            QueryBuilderRequest::from_query("filter[qty|eq]=5&filter[qty|or:eq]=30").unwrap();
        let request =
            query_builder_custom::normalize(&request, &settings, &Parameters::default()).unwrap();
        let rows = QueryBuilder::new(tenant(), request)
            .allowed_filters([AdvancedFilter::number().config(settings).allowed("qty")])
            .build()
            .unwrap()
            .order_by(col("id").asc())
            .get()
            .await
            .unwrap();
        assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), [1, 4]);
    });
}
