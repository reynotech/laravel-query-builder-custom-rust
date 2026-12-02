//! Port of `SpatieV2FilterRequestAdapterTest`, plus the whole path through the spatie
//! `QueryBuilder` allowlist on MySQL.

mod common;
use common::*;
use laravel::db::{self, col};
use query_builder_custom::{
    AdvancedFilter, BooleanFilterExpression, ConditionJoin, Config, Error, FilterCondition,
    SpatieV2FilterConditions, normalize,
};
use serde_json::{Value, json};
use spatie_query_builder::{Config as SpatieConfig, QueryBuilder, QueryBuilderRequest};

fn enabled() -> Config {
    config_with(|c| {
        c.filters.spatie_v2.enabled = true;
        c.filters
            .operator_aliases
            .insert("minimum".into(), "gte".into());
    })
}

fn request(query: &str) -> QueryBuilderRequest {
    QueryBuilderRequest::from_query(query).unwrap()
}

fn normalized(query: &str) -> QueryBuilderRequest {
    normalize(
        &request(query),
        &enabled(),
        &SpatieConfig::default().parameters,
    )
    .unwrap()
}

fn conditions_of(request: &QueryBuilderRequest, field: &str) -> Vec<FilterCondition> {
    let filters = request.filters(&SpatieConfig::default());
    SpatieV2FilterConditions::from_encoded(&filters[field])
        .unwrap()
        .all()
        .to_vec()
}

fn condition(
    join: ConditionJoin,
    operator: &str,
    value: &str,
    index: Option<usize>,
) -> FilterCondition {
    FilterCondition {
        join,
        operator: Some(operator.into()),
        value: json!(value),
        index: index.map(|i| json!(i)),
    }
}

#[test]
fn the_legacy_contract_is_left_unchanged() {
    let request = normalized("filter[score]=gte|10");
    assert_eq!(request.data()["filter"]["score"], "gte|10");
}

#[test]
fn it_is_off_by_default() {
    let original = request("filter[score|gte]=10");
    let out = normalize(
        &original,
        &Config::default(),
        &SpatieConfig::default().parameters,
    )
    .unwrap();
    assert_eq!(out.data(), original.data());
}

#[test]
fn normalizes_scalar_and_indexed_or_conditions_in_order() {
    let request =
        normalized("filter[score|gte]=10&filter[score|or:neq][0]=20&filter[score|or:neq][1]=30");
    assert_eq!(
        conditions_of(&request, "score"),
        [
            condition(ConditionJoin::And, "gte", "10", None),
            condition(ConditionJoin::Or, "neq", "20", Some(0)),
            condition(ConditionJoin::Or, "neq", "30", Some(1)),
        ]
    );
    let keys: Vec<_> = request
        .filters(&SpatieConfig::default())
        .keys()
        .cloned()
        .collect();
    assert_eq!(keys, ["score"]);
}

#[test]
fn preserves_mixed_and_or_conditions_and_operator_aliases() {
    let request = normalized(
        "filter[score|minimum]=10&filter[score|or:neq][0]=20&filter[score|or:neq][1]=30&filter[score|lte]=50",
    );
    assert_eq!(
        conditions_of(&request, "score"),
        [
            condition(ConditionJoin::And, "minimum", "10", None),
            condition(ConditionJoin::Or, "neq", "20", Some(0)),
            condition(ConditionJoin::Or, "neq", "30", Some(1)),
            condition(ConditionJoin::And, "lte", "50", None),
        ]
    );
}

#[test]
fn keeps_scalar_in_and_bw_values() {
    let request = normalized(
        "filter[name|bw]=Al&filter[score|in]=10,20&filter[event_date|bw]=10/02/2026,15/02/2026",
    );
    assert_eq!(
        conditions_of(&request, "name"),
        [condition(ConditionJoin::And, "bw", "Al", None)]
    );
    assert_eq!(
        conditions_of(&request, "score"),
        [condition(ConditionJoin::And, "in", "10,20", None)]
    );
    assert_eq!(
        conditions_of(&request, "event_date"),
        [condition(
            ConditionJoin::And,
            "bw",
            "10/02/2026,15/02/2026",
            None
        )]
    );
}

#[test]
fn a_legacy_value_of_the_same_field_joins_the_conditions() {
    let request = normalized("filter[score]=gte|10&filter[score|lte]=50");
    let conditions = conditions_of(&request, "score");
    assert_eq!(conditions[0].operator, None);
    assert_eq!(conditions[0].value, json!("gte|10"));
    assert_eq!(
        conditions[1],
        condition(ConditionJoin::And, "lte", "50", None)
    );
}

#[test]
fn normalizes_a_boolean_expression_to_the_canonical_filter_name() {
    let payload = json!({"type": "group", "operator": "or", "children": [
        {"type": "condition", "op": "eq", "value": "active"},
        {"type": "condition", "op": "eq", "value": "paused"}]});
    let mut data = json!({"filter": {}});
    data["filter"]["status|expr"] = Value::String(payload.to_string());
    let request = normalize(
        &QueryBuilderRequest::new(data).unwrap(),
        &enabled(),
        &SpatieConfig::default().parameters,
    )
    .unwrap();
    let filters = request.filters(&SpatieConfig::default());
    assert_eq!(filters.keys().collect::<Vec<_>>(), ["status"]);
    let expression = BooleanFilterExpression::from_encoded(&filters["status"], &enabled())
        .unwrap()
        .unwrap();
    assert_eq!(
        expression,
        BooleanFilterExpression::from_payload(&payload, &enabled()).unwrap()
    );
}

#[test]
fn rejects_mixing_an_expression_with_flat_conditions() {
    let mut data = json!({"filter": {"status|neq": "archived"}});
    data["filter"]["status|expr"] =
        json!(json!({"type": "condition", "op": "eq", "value": "active"}).to_string());
    let error = normalize(
        &QueryBuilderRequest::new(data).unwrap(),
        &enabled(),
        &SpatieConfig::default().parameters,
    )
    .unwrap_err();
    assert!(matches!(error, Error::InvalidArgument(_)), "{error}");
}

fn builder(query: &str) -> QueryBuilder<()> {
    let request = normalize(
        &request(query),
        &enabled(),
        &SpatieConfig::default().parameters,
    )
    .unwrap();
    QueryBuilder::new(items(), request).allowed_filters([
        AdvancedFilter::number()
            .config(enabled())
            .allowed_as("score", "score"),
        AdvancedFilter::string().config(enabled()).allowed("name"),
        AdvancedFilter::select_values(["active", "paused", "archived"])
            .config(enabled())
            .allowed("status"),
    ])
}

async fn run(query: &str) -> Vec<String> {
    names(builder(query).build().unwrap().filter(col("id").le(4))).await
}

#[laravel::test(app = common::app)]
async fn flat_v2_keys_filter_through_the_allowlist() {
    prepare().await;
    assert_eq!(run("filter[score|gte]=15").await, ["Alina", "Bob", "Carl"]);
    assert_eq!(
        run("filter[score|gte]=15&filter[score|lte]=20").await,
        ["Alina", "Bob"]
    );
    // `score < 11 OR score > 25`
    assert_eq!(
        run("filter[score|lt]=11&filter[score|or:gt]=25").await,
        ["Alpha", "Carl"]
    );
    assert_eq!(
        run("filter[score|or:eq][0]=10.5&filter[score|or:eq][1]=30").await,
        ["Alpha", "Carl"]
    );
    assert_eq!(run("filter[score|in]=10.50,30").await, ["Alpha", "Carl"]);
    assert_eq!(
        run("filter[name|con]=Al&filter[score|gte]=15").await,
        ["Alina"]
    );
}

#[laravel::test(app = common::app)]
async fn legacy_keys_still_work_next_to_v2_ones() {
    prepare().await;
    assert_eq!(run("filter[score]=gte|20").await, ["Bob", "Carl"]);
    assert_eq!(run("filter[name]=li&filter[score|gte]=15").await, ["Alina"]);
}

#[laravel::test(app = common::app)]
async fn an_expression_under_the_expr_key_filters() {
    prepare().await;
    let payload = json!({"type": "group", "operator": "or", "children": [
        {"type": "condition", "op": "eq", "value": "active"},
        {"type": "condition", "op": "eq", "value": "archived", "not": true}]});
    let query = format!("filter[status|expr]={}", payload);
    // active OR NOT archived: NULL status is neither (NOT NULL is unknown).
    assert_eq!(run(&query).await, ["Alpha", "Alina", "Bob"]);
}

#[laravel::test(app = common::app)]
async fn an_unknown_logical_filter_still_reaches_the_allowlist() {
    prepare().await;
    let error = builder("filter[private_score|gte]=10").build().unwrap_err();
    assert!(error.to_string().contains("private_score"), "{error}");
    let error = builder(
        "filter[private_status|expr]={\"type\":\"condition\",\"op\":\"eq\",\"value\":\"a\"}",
    )
    .build()
    .unwrap_err();
    assert!(error.to_string().contains("private_status"), "{error}");
}

#[laravel::test(app = common::app)]
async fn an_operator_the_column_lacks_is_a_400_through_the_builder() {
    prepare().await;
    let error = builder("filter[status|con]=act").build().unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Operator \"con\" is not supported by SelectAdvancedFilter"),
        "{error}"
    );
    let error = builder("filter[status|eq]=bogus").build().unwrap_err();
    assert!(error.to_string().contains("not allowed"), "{error}");
    let _ = db::table("items");
}
