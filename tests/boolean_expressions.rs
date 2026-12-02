//! Ports of `BooleanFilterExpressionTest` and `BooleanExpressionsSqliteTest` (on MySQL).

mod common;
use common::*;
use laravel::db::{self, col};
use query_builder_custom::{
    AdvancedFilter, BooleanFilterExpression, Config, Error, ExpressionJoin as Join, Node,
};
use serde_json::{Value, json};

fn limited() -> Config {
    config_with(|c| {
        let limits = &mut c.filters.boolean_expressions;
        limits.max_depth = 4;
        limits.max_conditions = 3;
        limits.max_values_per_condition = 3;
        limits.max_value_length = 20;
        limits.max_payload_length = 1000;
    })
}

#[test]
fn validates_normalizes_and_round_trips_an_expression() {
    let config = limited();
    let payload = json!({
        "type": "group", "operator": "OR",
        "children": [
            {"type": "condition", "operator": "EQ", "value": "active"},
            {"type": "condition", "op": "in", "value": ["paused", "archived"], "not": true},
        ],
    });
    let expression =
        BooleanFilterExpression::from_payload(&Value::String(payload.to_string()), &config)
            .unwrap();
    assert_eq!(
        expression.root(),
        &Node::Group {
            operator: Join::Or,
            not: false,
            children: vec![
                Node::Condition {
                    op: "eq".into(),
                    value: json!("active"),
                    not: false
                },
                Node::Condition {
                    op: "in".into(),
                    value: json!(["paused", "archived"]),
                    not: true
                },
            ],
        }
    );
    let decoded = BooleanFilterExpression::from_encoded(&expression.encode().into(), &config)
        .unwrap()
        .unwrap();
    assert_eq!(decoded, expression);
    assert!(
        BooleanFilterExpression::from_encoded(&json!("plain"), &config)
            .unwrap()
            .is_none()
    );
}

fn rejects(config: &Config, payload: Value) {
    let error = BooleanFilterExpression::from_payload(&payload, config).unwrap_err();
    assert!(matches!(error, Error::InvalidArgument(_)), "{payload}");
    assert_eq!(error.status(), 400);
}

#[test]
fn rejects_what_exceeds_the_limits_or_the_grammar() {
    let config = limited();
    let eq = |value: Value| json!({"type": "condition", "op": "eq", "value": value});
    let mut shallow = limited();
    shallow.filters.boolean_expressions.max_depth = 2;
    rejects(
        &shallow,
        json!({"type": "group", "children": [{"type": "group", "children": [eq(json!("a"))]}]}),
    );
    let mut single = limited();
    single.filters.boolean_expressions.max_conditions = 1;
    rejects(
        &single,
        json!({"type": "group", "children": [eq(json!("a")), eq(json!("b"))]}),
    );
    rejects(
        &config,
        json!({"type": "condition", "op": "in", "value": ["1", "2", "3", "4"]}),
    );
    let mut small = limited();
    small.filters.boolean_expressions.max_payload_length = 10;
    rejects(
        &small,
        json!(r#"{"type":"condition","op":"eq","value":"active"}"#),
    );
    rejects(
        &config,
        json!({"type": "condition", "op": "eq", "value": "active", "field": "private_column"}),
    );
    rejects(&config, eq(json!({"unexpected": "object"})));
    rejects(&config, eq(json!("x".repeat(21))));
    rejects(
        &config,
        json!({"type": "condition", "op": "EQ UAL", "value": "a"}),
    );
    rejects(
        &config,
        json!({"type": "condition", "op": "eq", "operator": "eq", "value": "a"}),
    );
    rejects(&config, json!({"type": "condition", "op": "eq"}));
    rejects(
        &config,
        json!({"type": "condition", "op": "eq", "value": "a", "not": "yes"}),
    );
    rejects(
        &config,
        json!({"type": "group", "operator": "xor", "children": [eq(json!("a"))]}),
    );
    rejects(&config, json!({"type": "group", "children": []}));
    rejects(&config, json!({"type": "leaf"}));
    rejects(&config, json!("not json"));
    rejects(&config, json!([1, 2]));
}

fn expression(payload: Value) -> Value {
    BooleanFilterExpression::from_payload(&payload, &Config::default())
        .unwrap()
        .encode()
        .into()
}

fn with_v2() -> Config {
    config_with(|c| {
        c.filters.spatie_v2.enabled = true;
        c.today = Some(today(2026, 9, 6));
    })
}

async fn run(filter: AdvancedFilter, value: Value, property: &str) -> Vec<String> {
    let query = filter.config(with_v2()).apply(
        db::table("bool_items").order_by(col("id").asc()),
        &value,
        property,
    );
    names(query.unwrap()).await
}

fn select() -> AdvancedFilter {
    AdvancedFilter::select_values(["active", "paused", "archived"])
}

#[laravel::test(app = common::app)]
async fn select_filter_supports_or_groups_and_in_lists() {
    prepare().await;
    let or = expression(json!({"type": "group", "operator": "or", "children": [
        {"type": "condition", "op": "eq", "value": "active"},
        {"type": "condition", "op": "eq", "value": "paused"}]}));
    let list = expression(json!({"type": "condition", "op": "in", "value": ["active", "paused"]}));
    assert_eq!(
        run(select(), or, "status").await,
        ["Alpha", "Beta", "Delta"]
    );
    assert_eq!(
        run(select(), list, "status").await,
        ["Alpha", "Beta", "Delta"]
    );
}

#[laravel::test(app = common::app)]
async fn a_whole_group_can_be_negated() {
    prepare().await;
    let negated = expression(
        json!({"type": "group", "operator": "or", "not": true, "children": [
        {"type": "condition", "op": "eq", "value": "active"},
        {"type": "condition", "op": "eq", "value": "archived"}]}),
    );
    assert_eq!(run(select(), negated, "status").await, ["Beta", "Delta"]);
}

#[laravel::test(app = common::app)]
async fn nested_date_groups_support_relative_periods_and_not() {
    prepare().await;
    let nested = expression(json!({"type": "group", "operator": "and", "children": [
        {"type": "group", "operator": "or", "children": [
            {"type": "condition", "op": "relative", "value": "today"},
            {"type": "condition", "op": "relative", "value": "last_week"}]},
        {"type": "condition", "op": "eq", "value": "03/05/2007", "not": true}]}));
    assert_eq!(
        run(AdvancedFilter::date(), nested, "event_date").await,
        ["Alpha", "Beta", "Delta"]
    );
}

#[laravel::test(app = common::app)]
async fn number_and_string_filters_share_the_boolean_compiler() {
    prepare().await;
    let number = expression(json!({"type": "group", "operator": "and", "children": [
        {"type": "condition", "op": "gte", "value": 20},
        {"type": "condition", "op": "eq", "value": 30, "not": true}]}));
    let string = expression(json!({"type": "group", "operator": "or", "children": [
        {"type": "condition", "op": "bw", "value": "Al"},
        {"type": "condition", "op": "eq", "value": "Beta"}]}));
    assert_eq!(
        run(AdvancedFilter::number(), number, "score").await,
        ["Beta", "Delta"]
    );
    assert_eq!(
        run(AdvancedFilter::string(), string, "name").await,
        ["Alpha", "Beta"]
    );
}

#[laravel::test(app = common::app)]
async fn lists_in_and_out_and_empty_or_not() {
    prepare().await;
    let list =
        |op: &str, value: Value| expression(json!({"type": "condition", "op": op, "value": value}));
    assert_eq!(
        run(
            AdvancedFilter::string(),
            list("in", json!(["Alpha", "Gamma"])),
            "name"
        )
        .await,
        ["Alpha", "Gamma"]
    );
    assert_eq!(
        run(
            AdvancedFilter::string(),
            list("nin", json!(["Alpha", "Gamma"])),
            "name"
        )
        .await,
        ["Beta", "Delta"]
    );
    assert_eq!(
        run(
            AdvancedFilter::number(),
            list("nin", json!([10, 30])),
            "score"
        )
        .await,
        ["Beta", "Delta"]
    );
    assert_eq!(
        run(
            AdvancedFilter::number(),
            list("nnull", Value::Null),
            "score"
        )
        .await,
        ["Alpha", "Beta", "Gamma", "Delta"]
    );
    assert_eq!(
        run(AdvancedFilter::string(), list("ne", Value::Null), "name").await,
        ["Alpha", "Beta", "Gamma", "Delta"]
    );
}

#[laravel::test(app = common::app)]
async fn the_condition_group_stays_inside_the_constraints_already_on_the_query() {
    prepare().await;
    use query_builder_custom::{ConditionJoin, FilterCondition, SpatieV2FilterConditions};
    let condition = |join, value: &str| FilterCondition {
        join,
        operator: Some("eq".into()),
        value: json!(value),
        index: None,
    };
    let conditions = SpatieV2FilterConditions::new(vec![
        condition(ConditionJoin::And, "active"),
        condition(ConditionJoin::Or, "archived"),
    ]);
    // A scope (a tenant, a visibility rule) is already on the query: the `or` must not reach
    // past it to Gamma, which the scope excludes.
    let scoped = db::table("bool_items")
        .filter(col("score").lt(25))
        .order_by(col("id").asc());
    let query = select()
        .config(with_v2())
        .apply(scoped, &conditions.encode().into(), "status")
        .unwrap();
    assert_eq!(names(query).await, ["Alpha"]);
}

#[laravel::test(app = common::app)]
async fn conditions_follow_sql_precedence_inside_the_field_group() {
    prepare().await;
    use query_builder_custom::{ConditionJoin, FilterCondition, SpatieV2FilterConditions};
    let condition = |join, operator: &str, value: i64| FilterCondition {
        join,
        operator: Some(operator.into()),
        value: json!(value),
        index: None,
    };
    // score < 15 OR score >= 30 AND score <= 30  =  score < 15 OR (score = 30)
    let conditions = SpatieV2FilterConditions::new(vec![
        condition(ConditionJoin::And, "lt", 15),
        condition(ConditionJoin::Or, "gte", 30),
        condition(ConditionJoin::And, "lte", 30),
    ]);
    assert_eq!(
        run(
            AdvancedFilter::number(),
            conditions.encode().into(),
            "score"
        )
        .await,
        ["Alpha", "Gamma"]
    );
}

#[laravel::test(app = common::app)]
async fn an_operator_the_column_lacks_is_a_bad_request() {
    prepare().await;
    let by_expression =
        expression(json!({"type": "condition", "op": "contains", "value": "active"}));
    let filter = AdvancedFilter::select().config(with_v2());
    let error = filter
        .apply(db::table("bool_items"), &by_expression, "status")
        .unwrap_err();
    assert_eq!(
        error,
        Error::InvalidFilterOperator {
            operator: "contains".into(),
            filter: "SelectAdvancedFilter"
        }
    );
    assert_eq!(
        error.to_string(),
        "Operator \"contains\" is not supported by SelectAdvancedFilter."
    );
    assert_eq!(error.status(), 400);
}

#[laravel::test(app = common::app)]
async fn invalid_typed_values_are_rejected_instead_of_skipped() {
    prepare().await;
    let invalid = |filter: AdvancedFilter, payload: Value, property: &str| {
        filter
            .config(with_v2())
            .apply(db::table("bool_items"), &expression(payload), property)
            .unwrap_err()
    };
    let date = invalid(
        AdvancedFilter::date(),
        json!({"type": "condition", "op": "eq", "value": "31/02/2026"}),
        "event_date",
    );
    assert!(matches!(date, Error::InvalidFilterValue(_)), "{date}");
    let range = invalid(
        AdvancedFilter::number(),
        json!({"type": "condition", "op": "bw", "value": [20]}),
        "score",
    );
    assert!(matches!(range, Error::InvalidFilterValue(_)), "{range}");
    let allowed = invalid(
        AdvancedFilter::select_values(["active", "paused"]),
        json!({"type": "condition", "op": "eq", "value": "archived"}),
        "status",
    );
    assert_eq!(
        allowed.to_string(),
        "Select filter value \"archived\" is not allowed."
    );
}

#[laravel::test(app = common::app)]
async fn text_with_the_delimiter_in_it_is_read_whole() {
    prepare().await;
    // Not an operator called "A": a text search for `A|B`.
    let query = AdvancedFilter::string()
        .apply(items(), &json!("A|B"), "name")
        .unwrap();
    assert_eq!(names(query).await, ["A|B"]);
}
