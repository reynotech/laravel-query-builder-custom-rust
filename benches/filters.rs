//! CPU cost of reading request filters and of building their SQL: `cargo bench --bench filters`.
//!
//! No query is sent and no server is needed; the connection is only asked for its SQL dialect.
//! Each line is the best of seven samples of about 20 ms. Compare runs of one machine only.

use laravel::config::database::{ConnectionConfig, Database};
use laravel::db::{Builder, col};
use laravel::model::model;
use laravel::testing::prelude::*;
use query_builder_custom::{
    Addons, AdvancedFilter, Config, Field, QueryDefinition, RemoteSelectRequest, normalize,
};
use serde_json::{Value, json};
use spatie_query_builder::{Parameters, QueryBuilder, QueryBuilderRequest};
use std::hint::black_box;
use std::time::{Duration, Instant};

const SAMPLE: Duration = Duration::from_millis(20);

/// Nanoseconds per call: the best of seven samples, each long enough to hide the clock.
fn measure<T>(name: &str, mut work: impl FnMut() -> T) {
    let mut rounds = 1_u32;
    let mut sample = |rounds: u32| {
        let start = Instant::now();
        for _ in 0..rounds {
            black_box(work());
        }
        start.elapsed()
    };
    while sample(rounds) < SAMPLE {
        rounds *= 2;
    }
    let best = (0..7).map(|_| sample(rounds)).min().unwrap();
    println!(
        "{name:<48} {:>12.0} ns/op",
        best.as_nanos() as f64 / f64::from(rounds)
    );
}

fn app() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", "bench")
        .with_config(|config, _| {
            config
                .section_mut::<Database>()
                .add_connection("bench", ConnectionConfig::new("sqlite::memory:"));
        })
        .create()
}

fn config(spatie_v2: bool) -> Config {
    let mut settings = Config {
        today: Some(laravel::time::civil::date(2026, 3, 10)),
        ..Config::default()
    };
    settings.filters.spatie_v2.enabled = spatie_v2;
    settings
}

fn list(count: u32, member: impl Fn(u32) -> String) -> String {
    (0..count).map(member).collect::<Vec<_>>().join(",")
}

/// A request value to the condition it stands for.
fn parsing() {
    println!("-- one filter value to its condition");
    let plain = config(false);
    for (name, filter, value) in [
        ("string con", AdvancedFilter::string(), json!("con|alpha")),
        ("number gte", AdvancedFilter::number(), json!("gte|10")),
        (
            "number eq, a fraction",
            AdvancedFilter::number(),
            json!("10.50"),
        ),
        (
            "number in, 100 values",
            AdvancedFilter::number(),
            json!(format!("in|{}", list(100, |n| n.to_string()))),
        ),
        ("select eq", AdvancedFilter::select(), json!("active")),
        ("date eq", AdvancedFilter::date(), json!("eq|10/03/2026")),
        (
            "date in, 100 days",
            AdvancedFilter::date(),
            json!(format!(
                "in|{}",
                list(100, |n| format!("{:02}/{:02}/2026", n % 28 + 1, n / 28 + 1))
            )),
        ),
    ] {
        let filter = filter.config(plain.clone());
        measure(name, || filter.condition(&value, "column").unwrap());
    }

    let v2 = config(true);
    let expression = json!({
        "type": "group",
        "operator": "or",
        "children": (0..10)
            .map(|n| json!({ "type": "condition", "op": "eq", "value": n }))
            .collect::<Vec<_>>(),
    });
    let keyed = QueryBuilderRequest::new(json!({
        "filter": { "qty|gte": "10", "qty|lte": "20", "total|expr": expression.to_string() }
    }))
    .unwrap();
    let parameters = Parameters::default();
    measure("normalize: 2 keys and a 10-condition expression", || {
        normalize(&keyed, &v2, &parameters).unwrap()
    });
    let normalized = normalize(&keyed, &v2, &parameters).unwrap();
    let Some(Value::Object(filters)) = normalized.data().get("filter") else {
        panic!("the adapter kept the filters");
    };
    let number = AdvancedFilter::number().config(v2);
    for (name, field) in [
        ("condition: 2 adapted conditions", "qty"),
        ("condition: 10-condition expression", "total"),
    ] {
        let value = filters[field].clone();
        measure(name, || number.condition(&value, "column").unwrap());
    }

    let query = "filter[name]=con|al&filter[qty]=gte|10&filter[status]=in|a,b\
                 &filter[day]=my|03/2026&sort=-day&page=2";
    println!("-- the query string");
    measure("QueryBuilderRequest::from_query, 4 filters", || {
        QueryBuilderRequest::from_query(query).unwrap()
    });
    measure("RemoteSelectRequest::from_query", || {
        RemoteSelectRequest::from_query("search=al&page=2").unwrap()
    });
}

#[model]
pub struct Order {
    pub id: i64,
    pub name: String,
}

fn definition() -> QueryDefinition<Order> {
    QueryDefinition::<Order>::new("orders")
        .config(config(false))
        .fields([
            Field::simple("name"),
            Field::simple("reference"),
            Field::new("status").filter(AdvancedFilter::select()),
            Field::new("qty").filter(AdvancedFilter::number()),
            Field::new("amount").filter(AdvancedFilter::number()),
            Field::new("day").filter(AdvancedFilter::date()).sortable(),
            Field::new("created_at").filter(AdvancedFilter::date_time()),
            Field::aliased("customer", "customers.name"),
        ])
}

fn orders() -> Builder<Order> {
    Order::query().filter(col("tenant_id").eq(3))
}

/// The allowlist, and a request to the SQL text with its bindings.
fn building() {
    println!("-- building");
    let definition = definition();
    measure("QueryDefinition::build, 8 fields", || {
        definition.build(Addons::none()).unwrap()
    });
    measure("model query to SQL, no filter", || {
        orders().to_sql().unwrap()
    });
    for (name, query) in [
        ("allowlist and request to SQL, no filter sent", ""),
        (
            "allowlist and request to SQL, 4 filters",
            "filter[name]=con|al&filter[qty]=gte|10&filter[status]=in|a,b&filter[day]=my|03/2026&sort=-day",
        ),
    ] {
        let request = QueryBuilderRequest::from_query(query).unwrap();
        measure(name, || {
            let built = definition.build(Addons::none()).unwrap();
            QueryBuilder::new(orders(), request.clone())
                .allowed_filters(built.filters)
                .allowed_sorts(built.sorts)
                .build()
                .unwrap()
                .to_sql()
                .unwrap()
        });
    }
}

fn main() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let app = app();
    runtime.block_on(app.scope(async || {
        parsing();
        building();
    }));
}
