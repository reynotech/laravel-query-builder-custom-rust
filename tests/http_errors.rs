//! What a client receives for a failed filter, through the framework's request pipeline. The
//! request is handled in process: nothing listens on a port.

mod sqlite;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use laravel::routing::Router;
use laravel::testing::prelude::*;
use query_builder_custom::{
    AdvancedFilter, DistinctValues, Error, Field, QueryDefinition, http_error,
};
use serde_json::{Value, json};
use spatie_query_builder::{QueryBuilder, QueryBuilderRequest};
use sqlite::*;

async fn listing(query: &str, property: &'static str) -> laravel::Result<String> {
    let clients = QueryBuilder::new(
        tenant(),
        QueryBuilderRequest::from_query(query).map_err(http_error)?,
    )
    .allowed_filters([AdvancedFilter::string().allowed_as("name", property)])
    .get()
    .await
    .map_err(http_error)?;
    Ok(clients.len().to_string())
}

/// A page of two names, read from `data` alone.
async fn distinct(data: Value) -> laravel::Result<String> {
    let definition = QueryDefinition::<Client>::new("clients").field(Field::simple("name"));
    let page = DistinctValues::new(&definition)
        .paginate(tenant(), &data, Some(2))
        .await
        .map_err(laravel::Error::from)?
        .map(|page| page.data);
    Ok(Value::from(page.unwrap_or_default()).to_string())
}

fn web_app() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("APP_DEBUG", "false")
        .with_env("DB_CONNECTION", CONNECTION)
        .with_config(|config, _| {
            config
                .section_mut::<laravel::config::database::Database>()
                .add_connection(
                    CONNECTION,
                    laravel::config::database::ConnectionConfig::new("sqlite::memory:"),
                );
        })
        .with_routing(|routing, _| {
            routing.api(|route: &mut Router| {
                route.get("/filter", |request: laravel::http::Request| async move {
                    listing(request.uri().query().unwrap_or(""), "name").await
                });
                route.get(
                    "/broken-column",
                    |request: laravel::http::Request| async move {
                        listing(request.uri().query().unwrap_or(""), "no_such_column").await
                    },
                );
                // The application's own request data, without `_dcur`.
                route.get("/distinct/own-data", || async {
                    distinct(json!({ "_dist": "name" })).await
                });
                // And with the `_dcur` it passes on.
                route.get(
                    "/distinct/passed-on",
                    |request: laravel::http::Request| async move {
                        let cursor = request.uri().query().unwrap_or("").split_once('=');
                        let cursor = cursor.map(|(_, value)| value);
                        distinct(json!({ "_dist": "name", "_dcur": cursor })).await
                    },
                );
                route.get("/question-mark", || async {
                    AdvancedFilter::number()
                        .apply(tenant(), &"x".into(), "score")
                        .map(|_| "unreachable")
                        .map_err(laravel::Error::from)
                });
                route.get("/configuration", || async {
                    Err::<String, laravel::Error>(
                        Error::Configuration("secret setting".into()).into(),
                    )
                });
            });
        })
        .create()
}

#[laravel::test(app = web_app)]
async fn a_client_sees_why_its_filter_failed_and_nothing_of_the_server(app: Application) {
    seed().await;
    let get = |uri: &'static str| app.get(uri).header("accept", "application/json");

    let response = get("/api/filter?filter[name]=Alpha").await;
    response.assert_status(200);

    let response = get("/api/filter?filter[name]=in|").await;
    response.assert_status(400);
    response.assert_see("requires at least one value");

    let response = get("/api/filter?filter[password]=1").await;
    response.assert_status(400);
    response.assert_see("password");

    let response = get("/api/question-mark").await;
    response.assert_status(400);
    response.assert_see("requires a numeric value");

    for uri in ["/api/broken-column?filter[name]=a", "/api/configuration"] {
        let response = get(uri).await;
        response.assert_status(500);
        for secret in ["no_such_column", "select", "clients", "secret setting"] {
            response.assert_dont_see(secret);
        }
    }
}

/// The framework reads `_dcur` from the current HTTP request when it is given no cursor: the
/// cursor of a distinct page is the one in the data, which the crate has checked, or none.
#[laravel::test(app = web_app)]
async fn a_distinct_page_reads_no_cursor_from_the_http_request(app: Application) {
    seed().await;
    let encode = |cursor: Value| URL_SAFE_NO_PAD.encode(cursor.to_string());
    let next = encode(json!({ "value": "Alpha", "_pointsToNextItems": true }));
    // The framework would read it; the crate refuses its extra key.
    let refused = encode(json!({ "value": "Alpha", "other": 1, "_pointsToNextItems": true }));
    let first = r#"["50% off","Alpha"]"#;
    let get = |uri: String| app.get(&uri).header("accept", "application/json");

    for cursor in [&next, &refused] {
        let response = get(format!("/api/distinct/own-data?_dcur={cursor}")).await;
        response.assert_status(200);
        response.assert_see(first);
    }
    let response = get(format!("/api/distinct/passed-on?_dcur={next}")).await;
    response.assert_see(r#"["Beta","a_b"]"#);
    let response = get(format!("/api/distinct/passed-on?_dcur={refused}")).await;
    response.assert_see(first);
}
