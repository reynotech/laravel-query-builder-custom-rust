//! Replays `tests/differential/fixture.json`, the answers of the original PHP package on MySQL
//! (written by `tests/differential/oracle.php`), with this crate on the same schema and rows. A case
//! that answers differently must match one of the named differences below, and answer what the
//! fixture pins for the port (`port`); every other one fails.
//!
//! After the oracle writes the fixture again, or after an intended change, `QBC_DIFF_PIN=1` writes
//! the `port` answers anew: review them in the diff.
//!
//! `cargo test --features mysql --test differential -- --nocapture` prints the count of each, and
//! `QBC_DIFF_REPORT=<file>` writes the unexplained ones there.

use laravel::config::database::{ConnectionConfig, Database};
use laravel::db::{self, Builder, col, sqlx::AssertSqlSafe};
use laravel::model::model;
use laravel::testing::prelude::*;
use query_builder_custom::{
    AdvancedFilter, Config, DistinctValues, Field, QueryDefinition, RemoteSelect,
    RemoteSelectRequest, http_error,
};
use serde_json::{Value, json};
use spatie_query_builder::{Parameters, QueryBuilder, QueryBuilderRequest};
use std::collections::BTreeMap;
use std::sync::LazyLock;

const SERVER_URL: &str = "mysql://root:secret@127.0.0.1:33081";
const SERVER: &str = "server";
const CONNECTION: &str = "differential";

static FIXTURE: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("differential/fixture.json")).unwrap());

#[model]
pub struct Record {
    pub id: i32,
    pub name: String,
}

fn database() -> String {
    format!("qbc_diff_rust_{}", std::process::id())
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

fn merge(into: &mut Value, from: &Value) {
    match (into, from) {
        (Value::Object(into), Value::Object(from)) => {
            for (key, value) in from {
                merge(into.entry(key.clone()).or_insert(Value::Null), value);
            }
        }
        (into, from) => *into = from.clone(),
    }
}

/// The settings of one of the fixture's variants: the defaults with its overrides.
fn config(variant: &str) -> Config {
    let mut settings = serde_json::to_value(Config::default()).unwrap();
    merge(&mut settings, &FIXTURE["configs"][variant]);
    let mut config: Config = serde_json::from_value(settings).unwrap();
    config.today = Some(FIXTURE["today"].as_str().unwrap().parse().unwrap());
    config
}

fn filter(name: &str) -> AdvancedFilter {
    match name {
        "string" => AdvancedFilter::string(),
        "number" => AdvancedFilter::number(),
        "select" => AdvancedFilter::select(),
        "select_values" => AdvancedFilter::select_values(["active", "paused"]),
        "date" => AdvancedFilter::date(),
        "datetime" => AdvancedFilter::date_time(),
        other => panic!("unknown filter {other}"),
    }
}

/// A binding as the PHP side writes it.
fn binding(value: &db::Value<'_>) -> Value {
    use db::Value as Bound;
    let text = match value {
        Bound::Text(Some(text)) => text.to_string(),
        Bound::Boolean(Some(value)) => u8::from(*value).to_string(),
        Bound::Integer(Some(value)) => value.to_string(),
        Bound::BigInteger(Some(value)) => value.to_string(),
        Bound::Double(Some(value)) => value.to_string(),
        Bound::Decimal(Some(value)) => value.to_string(),
        Bound::Date(Some(value)) => value.to_string(),
        Bound::DateTime(Some(value)) => value.to_string().replace('T', " "),
        other => panic!("unexpected binding {other:?}"),
    };
    Value::String(text)
}

/// The rows the extra constraint of [`answer_filter`] keeps.
const FIRST_ROWS: i32 = 8;

async fn answer_filter(case: &Value) -> Value {
    let text = |key: &str| case[key].as_str().unwrap();
    let config = config(text("config"));
    let build = |base: Builder<Record>| {
        QueryBuilderRequest::from_query(text("query")).and_then(|request| {
            let request =
                query_builder_custom::normalize(&request, &config, &Parameters::default())
                    .map_err(spatie_query_builder::Error::from)?;
            QueryBuilder::new(base, request)
                .allowed_filters([filter(text("filter"))
                    .config(config.clone())
                    .allowed_as("x", text("column"))])
                .build()
        })
    };
    let query: Builder<Record> = match build(Record::query()) {
        Ok(query) => query.order_by(col("id").asc()),
        Err(error) => return failure(http_error(error)),
    };
    let sql = query.to_sql().unwrap();
    let (statement, bindings) = (
        sql.text().to_owned(),
        sql.bindings().iter().map(binding).collect::<Vec<_>>(),
    );
    match query.get().await {
        Ok(rows) => {
            let ids: Vec<i32> = rows.iter().map(|row| row.id).collect();
            // A constraint already on the query stays: an `or` of the filter must not reach it.
            let constrained = build(Record::query().filter(col("id").le(FIRST_ROWS)))
                .unwrap()
                .order_by(col("id").asc())
                .get()
                .await
                .unwrap();
            let expected: Vec<i32> = ids.iter().copied().filter(|id| *id <= FIRST_ROWS).collect();
            assert_eq!(
                constrained.iter().map(|row| row.id).collect::<Vec<_>>(),
                expected,
                "{case}"
            );
            json!({ "ids": ids, "sql": statement, "bindings": bindings })
        }
        Err(error) => json!({ "status": 500, "message": error.to_string(), "sql": statement }),
    }
}

fn failure(error: laravel::Error) -> Value {
    json!({ "status": error.status().as_u16(), "message": error.to_string() })
}

fn scalar(value: &Value) -> Value {
    match value {
        Value::Null => Value::Null,
        Value::String(text) => Value::String(text.clone()),
        other => Value::String(other.to_string()),
    }
}

/// The fields of the PHP model's `queryFilters`.
fn definition(config: Config) -> QueryDefinition<Record> {
    QueryDefinition::<Record>::new("records")
        .config(config)
        .fields([
            Field::simple("name"),
            Field::simple("note"),
            Field::simple("code"),
            Field::new("status").filter(AdvancedFilter::select()),
            Field::new("qty").filter(AdvancedFilter::number()),
            Field::new("amount").filter(AdvancedFilter::number()),
            Field::new("day").filter(AdvancedFilter::date()),
        ])
}

async fn answer(case: &Value) -> Value {
    let text = |key: &str| case[key].as_str().unwrap();
    let kind = text("kind");
    if kind == "filter" {
        return answer_filter(case).await;
    }
    if kind == "remote_select" {
        let request = RemoteSelectRequest::from_value(
            &json!({ "search": case["search"], "page": case["page"] }),
        );
        let page = RemoteSelect::new(&["name", "note"])
            .per_page(5)
            .paginate(Record::query().order_by(col("id").asc()), &request)
            .await;
        return match page {
            Ok(page) => json!({
                "values": page.data.iter().map(|option| scalar(&option.value)).collect::<Vec<_>>(),
                "page": page.current_page,
                "has_more": page.has_more,
            }),
            Err(error) => failure(error.into()),
        };
    }
    let definition = definition(config(text("config")));
    let distinct = DistinctValues::new(&definition);
    if kind == "distinct_select" {
        let request = RemoteSelectRequest::from_value(&json!({ "search": case["search"] }));
        return match distinct
            .select_paginate(Record::query(), &request, text("field"), Some(50))
            .await
        {
            Ok(page) => json!({
                "values": page.data.iter().map(|option| scalar(&option.value)).collect::<Vec<_>>(),
            }),
            Err(error) => failure(error.into()),
        };
    }
    // The cursor endpoint, walked to its end with pages of three.
    let mut values = Vec::new();
    let mut cursor = Value::Null;
    for _ in 0..20 {
        let request = json!({ "_dist": case["field"], "_fdist": case["search"], "_dcur": cursor });
        match distinct.paginate(Record::query(), &request, Some(3)).await {
            Ok(page) => {
                let page = page.unwrap();
                values.extend(page.data.iter().map(scalar));
                match page.next_cursor {
                    Some(next) => cursor = Value::String(next),
                    None => return json!({ "values": values }),
                }
            }
            Err(error) => return failure(error.into()),
        }
    }
    panic!("the cursor did not end: {case}")
}

/// What the two answers must share to count as the same.
fn outcome(answer: &Value) -> Value {
    match answer.get("status") {
        Some(status) if status != 200 => json!({ "status": status }),
        _ => {
            let mut shared = answer.as_object().unwrap().clone();
            for key in [
                "sql",
                "bindings",
                "error",
                "message",
                "short_page_serialises",
            ] {
                shared.remove(key);
            }
            Value::Object(shared)
        }
    }
}

/// `a=1&b=%7C` with its escapes read.
fn decoded(query: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = query.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        if first == b'%' && tail.len() >= 2 {
            let hex = std::str::from_utf8(&tail[..2]).unwrap();
            bytes.push(u8::from_str_radix(hex, 16).unwrap());
            rest = &tail[2..];
        } else {
            bytes.push(first);
            rest = tail;
        }
    }
    String::from_utf8(bytes).unwrap()
}

/// The PHP trait makes `|` split every filter value into a list, whatever the package's delimiter:
/// `A|B` is then an unknown operator `A`, which filters nothing, and `eq|A|B` compares with `A`.
/// The port reads a value as the PHP filters read a string: split once, and only at an operator of
/// the filter followed by the configured delimiter.
fn split_by_the_trait(case: &Value, query: &str) -> bool {
    let Some(value) = query.strip_prefix("filter[x]=") else {
        return false;
    };
    let Some((operator, _)) = value.split_once('|') else {
        return false;
    };
    let operator = operator.to_lowercase();
    let aliases = config(case["config"].as_str().unwrap())
        .filters
        .operator_aliases;
    let operator = aliases
        .iter()
        .find(|(alias, _)| alias.to_lowercase() == operator)
        .map_or(operator.as_str(), |(_, name)| name);
    case["config"] == "delimiters"
        || value.matches('|').count() > 1
        || !filter(case["filter"].as_str().unwrap())
            .operators()
            .contains(&operator)
}

/// The PHP string filter writes every pattern on a JSON path as `%value%`, so `bw`, `ew`, `nbw`
/// and `new` answer as `con` and `ncon` there.
fn json_pattern(case: &Value, query: &str) -> bool {
    case["filter"] == "string"
        && case["column"].as_str().unwrap().contains("->")
        && [
            "=bw|",
            "=ew|",
            "=nbw|",
            "=new|",
            r#""op":"bw""#,
            r#""op":"ew""#,
        ]
        .iter()
        .any(|operator| query.contains(operator))
}

fn wildcard(case: &Value, query: &str) -> bool {
    case["filter"] == "string"
        && query
            .split_once('=')
            .is_some_and(|(_, value)| value.contains(['%', '_', '\\']))
}

/// Why a filter answers differently on purpose. Each reason is in the README.
fn filter_reason(case: &Value, rust: &Value) -> Option<&'static str> {
    let php = &case["php"];
    let query = decoded(case["query"].as_str().unwrap());
    let filter = case["filter"].as_str().unwrap();
    let text = matches!(filter, "string" | "select" | "select_values");
    let refused = rust["status"] == 400;
    if php["status"] == 500 {
        return Some("PHP fails with a 500");
    }
    if split_by_the_trait(case, &query) {
        return Some("a value with `|` is not split by the model trait");
    }
    let blank = query == "filter[x]=" || query.starts_with("filter[x]=&");
    if blank && filter != "string" && !refused {
        return Some("a blank value counts as not sent");
    }
    if query.contains("31/12/9999") {
        return Some("the day after 31/12/9999 is not a date");
    }
    if refused {
        return php.get("ids").is_some().then_some(
            "an unreadable value is a 400, where PHP drops the filter or lets MySQL coerce it",
        );
    }
    if wildcard(case, &query) {
        return Some("wildcards are literal");
    }
    if json_pattern(case, &query) {
        return Some("begins and ends with are not read as contains on a JSON path");
    }
    if text && boolean(case, &query) {
        return Some("a boolean is text, not the integer 1 or 0");
    }
    if filter == "number" && case["column"] == "code" {
        return Some("a number filter on a text column compares numbers, not strings");
    }
    if filter == "datetime" {
        return Some("a time without seconds names the whole minute");
    }
    if query.contains(r#""op":"myn","value":null"#) {
        return Some("`myn` with null is `is null`, where PHP drops the filter");
    }
    None
}

/// `true` or `false`, which the query builder turns into booleans before the filter sees them.
fn boolean(case: &Value, query: &str) -> bool {
    case["filter"] != "number"
        && ["=true", "=false", r#""value":true"#, r#""value":false"#]
            .iter()
            .any(|value| query.contains(value))
}

/// Why a remote select or distinct answer differs: the list of reasons that together turn the PHP
/// values into the port's, or none.
fn values_reasons(case: &Value, rust: &Value) -> Option<Vec<&'static str>> {
    let search = case["search"].as_str().unwrap();
    if case["kind"] == "remote_select" {
        return None;
    }
    if search.contains('%') {
        return Some(vec!["wildcards are literal"]);
    }
    if search.contains(',') || search.starts_with("in|") {
        return Some(vec![
            "a distinct search with `,` is not split into a list PHP then ignores",
        ]);
    }
    let mut values = case["php"]["values"].as_array()?.clone();
    let mut reasons = Vec::new();
    if case["kind"] == "distinct_cursor" && values.contains(&Value::Null) {
        values.retain(|value| !value.is_null());
        reasons.push("a distinct cursor does not list NULL");
    }
    (rust["values"] == Value::Array(values)).then_some(reasons)
}

/// SQL without what two query builders write differently for the same condition. Grouping is left
/// out too: [`answer_filter`] checks it by running each filter under another constraint.
fn shape(sql: &str, bindings: &Value) -> (String, Vec<String>) {
    let mut sql = sql.to_lowercase();
    sql = sql
        .replace(" order by `id` asc", "")
        .replace("!=", "<>")
        .replace(", ", ",");
    for cast in [" as char)", " as decimal(20,6))"] {
        sql = sql.replace(cast, ")");
    }
    sql = sql
        .replace("cast(", "(")
        .replace(" collate utf8mb4_unicode_ci", "")
        .replace(['(', ')'], "");
    let bindings = bindings
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap().to_owned())
        .collect();
    (sql, bindings)
}

/// Why the same rows come from different SQL.
fn sql_reason(case: &Value, rust: &Value) -> Option<&'static str> {
    let php = &case["php"];
    // The `1 = 1` that marks the statement of each filter (see the README) changes no row.
    let written = rust["sql"].as_str().unwrap().replace(" and 1 = 1", "");
    let (php_sql, php_bindings) = shape(php["sql"].as_str().unwrap(), &php["bindings"]);
    let (sql, bindings) = shape(&written, &rust["bindings"]);
    if php_sql == sql && php_bindings == bindings {
        return Some(if php["sql"] == written.as_str() {
            "identical"
        } else {
            "case, grouping, CAST or collation only"
        });
    }
    let query = decoded(case["query"].as_str().unwrap());
    if php_sql.contains("''") && bindings.iter().any(String::is_empty) {
        return Some("the empty string is bound, not written into the SQL");
    }
    if sql.contains("json_typejson_extract") {
        return Some("JSON null is read as SQL NULL");
    }
    let numbers = |values: &[String]| {
        values
            .iter()
            .map(|value| value.trim().parse::<f64>().ok())
            .collect::<Option<Vec<_>>>()
    };
    if php_sql == sql
        && numbers(&php_bindings).is_some()
        && numbers(&php_bindings) == numbers(&bindings)
    {
        return Some("a number is bound as a number, not as its text");
    }
    if split_by_the_trait(case, &query) {
        return Some("a value with `|` is not split by the model trait");
    }
    if wildcard(case, &query) {
        return Some("wildcards are literal");
    }
    if json_pattern(case, &query) {
        return Some("begins and ends with are not read as contains on a JSON path");
    }
    if case["filter"] == "string" && boolean(case, &query) {
        return Some("a boolean is text, not the integer 1 or 0");
    }
    if case["filter"] == "datetime" {
        return Some("a time without seconds names the whole minute");
    }
    if query.contains("31/12/9999") {
        return Some("the day after 31/12/9999 is not a date");
    }
    None
}

/// Write the port's answer on every case that differs from PHP's, keeping the one case per line the
/// oracle writes.
fn pin(ports: &[Option<Value>]) {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/differential/fixture.json"
    );
    let fixture = std::fs::read_to_string(path).unwrap();
    let (header, rest) = fixture.split_once("\"cases\": [\n").unwrap();
    let (cases, end) = rest.rsplit_once("\n    ]").unwrap();
    let lines: Vec<&str> = cases.split(",\n").collect();
    assert_eq!(lines.len(), ports.len(), "one case per line");
    let lines: Vec<String> = lines
        .into_iter()
        .zip(ports)
        .map(|(line, port)| {
            let case = match line.rsplit_once(",\"port\":") {
                Some((case, _)) => case,
                None => line.strip_suffix('}').unwrap(),
            };
            match port {
                Some(port) => format!("{case},\"port\":{port}}}"),
                None => format!("{case}}}"),
            }
        })
        .collect();
    let lines = lines.join(",\n");
    std::fs::write(path, format!("{header}\"cases\": [\n{lines}\n    ]{end}")).unwrap();
}

#[laravel::test(app = app)]
async fn the_port_answers_as_the_php_package_or_for_a_known_reason() {
    let database = database();
    run(SERVER, format!("drop database if exists `{database}`")).await;
    run(
        SERVER,
        format!("create database `{database}` character set utf8mb4 collate utf8mb4_unicode_ci"),
    )
    .await;
    for statement in FIXTURE["schema"].as_array().unwrap() {
        run(CONNECTION, statement.as_str().unwrap()).await;
    }
    let mut answers = BTreeMap::<&str, usize>::new();
    let mut statements = BTreeMap::<&str, usize>::new();
    let mut unexplained = Vec::new();
    let mut php_cursor_failures = 0;
    let mut ports = Vec::new();
    for case in FIXTURE["cases"].as_array().unwrap() {
        let rust = answer(case).await;
        let php = &case["php"];
        if php["short_page_serialises"] == false {
            php_cursor_failures += 1;
        }
        // A reason says why an answer differs, not which answer: that is pinned case by case.
        ports.push((outcome(&rust) != outcome(php)).then(|| outcome(&rust)));
        if outcome(&rust) == outcome(php) {
            *answers.entry("same answer").or_default() += 1;
            if rust.get("sql").is_some() && php.get("sql").is_some() {
                match sql_reason(case, &rust) {
                    Some(reason) => *statements.entry(reason).or_default() += 1,
                    None => unexplained.push(json!({ "sql of": case, "rust": rust })),
                }
            }
            continue;
        }
        let reasons = if case["kind"] == "filter" {
            filter_reason(case, &rust).map(|reason| vec![reason])
        } else {
            values_reasons(case, &rust)
        };
        match reasons {
            Some(reasons) => {
                for reason in reasons {
                    *answers.entry(reason).or_default() += 1;
                }
            }
            None => unexplained.push(json!({ "case": case, "rust": rust })),
        }
    }
    run(SERVER, format!("drop database `{database}`")).await;
    let pinning = std::env::var_os("QBC_DIFF_PIN").is_some();

    println!("answers: {answers:#?}\nSQL where the answers match: {statements:#?}");
    println!("PHP cannot name a second distinct cursor page in {php_cursor_failures} cases");
    if let Ok(path) = std::env::var("QBC_DIFF_REPORT") {
        std::fs::write(path, serde_json::to_string(&unexplained).unwrap()).unwrap();
    }
    assert!(
        unexplained.is_empty(),
        "{} unexplained differences, the first: {:#?}",
        unexplained.len(),
        &unexplained[..unexplained.len().min(5)]
    );
    if pinning {
        pin(&ports);
    } else {
        let cases = FIXTURE["cases"].as_array().unwrap();
        let changed: Vec<Value> = cases
            .iter()
            .zip(&ports)
            .filter(|(case, port)| case.get("port") != port.as_ref())
            .map(|(case, port)| json!({ "case": case, "answers now": port }))
            .collect();
        assert!(
            changed.is_empty(),
            "{} cases do not answer what is pinned, the first: {:#?}",
            changed.len(),
            &changed[..changed.len().min(5)]
        );
    }
    // Exact counts: a case that starts to differ for a reason already known is still a change.
    assert_eq!(
        answers,
        BTreeMap::from(ANSWERS),
        "regenerated fixture or changed behaviour"
    );
}

/// How many cases answer the same, and how many differ for each reason. A case may have more than
/// one reason.
const ANSWERS: [(&str, usize); 14] = [
    ("same answer", 3214),
    ("PHP fails with a 500", 113),
    (
        "`myn` with null is `is null`, where PHP drops the filter",
        1,
    ),
    ("a blank value counts as not sent", 15),
    ("a boolean is text, not the integer 1 or 0", 35),
    ("a distinct cursor does not list NULL", 6),
    (
        "a distinct search with `,` is not split into a list PHP then ignores",
        28,
    ),
    (
        "a number filter on a text column compares numbers, not strings",
        72,
    ),
    ("a time without seconds names the whole minute", 19),
    ("a value with `|` is not split by the model trait", 486),
    (
        "an unreadable value is a 400, where PHP drops the filter or lets MySQL coerce it",
        1178,
    ),
    (
        "begins and ends with are not read as contains on a JSON path",
        2,
    ),
    ("the day after 31/12/9999 is not a date", 10),
    ("wildcards are literal", 115),
];
