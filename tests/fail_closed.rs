//! A filter that is present restricts the query or is a 400: never a wider query in silence.
//! Generated SQL and SQLite in memory; no server.

mod sqlite;

use query_builder_custom::{
    AdvancedFilter, Error, Field, QueryDefinition, drop_empty_filters, normalize,
};
use serde_json::{Value, json};
use spatie_query_builder::{QueryBuilder, QueryBuilderRequest};
use sqlite::*;

fn kinds() -> Vec<(&'static str, AdvancedFilter, &'static str)> {
    vec![
        ("string", AdvancedFilter::string(), "name"),
        ("number", AdvancedFilter::number(), "score"),
        ("select", AdvancedFilter::select(), "status"),
        (
            "select_values",
            AdvancedFilter::select_values(["active", "paused"]),
            "status",
        ),
        ("date", AdvancedFilter::date(), "day"),
        ("date_time", AdvancedFilter::date_time(), "seen_at"),
    ]
}

/// A 400, or `None` after saying what the query became.
fn refused(filter: &AdvancedFilter, value: &Value, property: &str) -> Option<String> {
    match filter.apply(tenant(), value, property) {
        Err(error) if error.status() == 400 => None,
        Err(error) => Some(format!("{value} => {} {error}", error.status())),
        Ok(query) => Some(format!("{value} => {} {}", sql(&query), bindings(&query))),
    }
}

fn assert_refused(filter: &AdvancedFilter, property: &str, values: &[Value]) {
    let accepted: Vec<_> = values
        .iter()
        .filter_map(|value| refused(filter, value, property))
        .collect();
    assert!(accepted.is_empty(), "expected a 400: {accepted:#?}");
}

#[laravel::test(app = app)]
async fn an_unreadable_date_is_a_400_on_every_operator() {
    let invalid: Vec<Value> = [
        " ",
        "eq|31/02/2026",
        "eq|2026-03-10",
        "eq|",
        "neq|zzz",
        "lt|1/1/2026",
        "lte|",
        "gt|x",
        "gte|10/03/2026 ",
        "gtee|10/03/2026",
        "10/03/2026|zzz",
        "bw|",
        "bw|01/01/2026,zzz",
        "bw|01/01/2026,02/01/2026,03/01/2026",
        "in|",
        "in|10/01/2026,zzz",
        "in|10/01/2026,",
        "relative|",
        "relative|last_week_",
        "my|",
        "my|2026-03",
        "myn|",
        "bmy|",
        "bmy|03/2026,3/2026",
        "bmy|01/2026,02/2026,03/2026",
        "2026-03-10 08:00:00",
    ]
    .iter()
    .map(|value| json!(value))
    .collect();
    assert_refused(&AdvancedFilter::date(), "day", &invalid);
    assert_refused(&AdvancedFilter::date_time(), "seen_at", &invalid);
}

#[laravel::test(app = app)]
async fn lists_objects_and_unknown_operators_are_a_400_on_every_kind() {
    for (name, filter, property) in kinds() {
        let invalid = [
            json!([]),
            json!(["paused"]),
            json!(["6"]),
            json!(["zzz", "active"]),
            json!(["eq", "active", "paused"]),
            json!(["in", "a", "b"]),
            json!([null]),
            json!([6, "active"]),
            json!([["eq"], "active"]),
            json!({}),
            json!({"op": "eq"}),
            json!(["eq", {"a": 1}]),
            json!(["in", []]),
            json!(["in", ""]),
            json!(["nin", []]),
            json!("in|"),
            json!("nin|"),
            json!(["in"]),
        ];
        let accepted: Vec<_> = invalid
            .iter()
            .filter_map(|value| refused(&filter, value, property))
            // `nin` is not an operator of dates: refused all the same.
            .collect();
        assert!(accepted.is_empty(), "{name}: {accepted:#?}");
    }
    let error = AdvancedFilter::select()
        .apply(tenant(), &json!(["paused"]), "status")
        .unwrap_err();
    assert_eq!(
        error,
        Error::InvalidFilterOperator {
            operator: "paused".into(),
            filter: "SelectAdvancedFilter"
        }
    );
}

/// The kinds that cannot compare with an empty string: for them it counts as not sent.
const IGNORE_BLANK: [&str; 4] = ["number", "select_values", "date", "date_time"];

/// Whatever else a request carries, a filter answers with a narrower query or an error.
#[laravel::test(app = app)]
async fn only_a_blank_string_leaves_the_query_as_it_was() {
    let operators = [
        "eq", "neq", "lt", "lte", "gt", "gte", "bw", "ew", "nbw", "new", "con", "ncon", "e", "ne",
        "missing", "null", "nnull", "in", "nin", "relative", "my", "myn", "bmy", "zzz", "",
    ];
    let operands = [
        "",
        " ",
        ",",
        "|",
        "x",
        "1",
        "1,2",
        "1,2,3",
        "true",
        "false",
        "null",
        "today",
        "10/03/2026",
        "10/03/2026,11/03/2026",
        "03/2026",
        "31/02/2026",
    ];
    let mut values = vec![
        json!(null),
        json!(true),
        json!(false),
        json!(1),
        json!(1.5),
        json!([]),
        json!([null]),
        json!([[]]),
        json!({}),
        conditions(json!([])),
    ];
    for operator in operators {
        for operand in operands {
            values.push(json!(format!("{operator}|{operand}")));
            values.push(json!([operator, operand]));
            values.push(json!(operand));
        }
        values.push(json!([operator]));
        values.push(json!([operator, null]));
        values.push(json!([operator, []]));
        values.push(json!([operator, [null]]));
        values.push(conditions(json!([
            {"join": "and", "operator": operator, "value": "", "index": null}
        ])));
        values.push(expression(condition(operator, json!(null))));
        values.push(expression(condition(operator, json!([]))));
    }
    for (name, filter, property) in kinds() {
        let filter = filter.config(v2());
        for value in &values {
            match filter.apply(tenant(), value, property) {
                Ok(query) if *value == json!("") && IGNORE_BLANK.contains(&name) => {
                    assert_eq!(sql(&query), TENANT_SQL, "{name}");
                }
                Ok(query) => {
                    let text = sql(&query);
                    assert!(
                        text.starts_with(&format!("{TENANT_SQL} and ")),
                        "{name} {value}: {text}"
                    );
                }
                Err(error) => assert_eq!(error.status(), 400, "{name} {value}: {error}"),
            }
        }
    }
}

#[laravel::test(app = app)]
async fn empty_and_forged_conditions_are_a_400() {
    seed().await;
    let invalid = [
        conditions(json!([])),
        conditions(json!([{"join": "xor", "operator": "eq", "value": "a", "index": null}])),
        json!("__reynotech_spatie_v2_conditions__:not base64"),
    ];
    for (name, filter, property) in kinds() {
        let filter = filter.config(v2());
        let accepted: Vec<_> = invalid
            .iter()
            .filter_map(|value| refused(&filter, value, property))
            .collect();
        assert!(accepted.is_empty(), "{name}: {accepted:#?}");
    }
    // One readable condition does not excuse the other.
    let mixed = conditions(json!([
        {"join": "and", "operator": "gte", "value": "01/01/2026", "index": null},
        {"join": "and", "operator": "lte", "value": "2026-03-10", "index": null},
    ]));
    assert_refused(&AdvancedFilter::date().config(v2()), "day", &[mixed]);
}

#[laravel::test(app = app)]
async fn a_default_cannot_be_annulled_by_an_unreadable_value() {
    seed().await;
    let build = |query: &str| {
        QueryBuilder::new(tenant(), QueryBuilderRequest::from_query(query).unwrap())
            .allowed_filters([
                AdvancedFilter::select_values(["active", "paused"])
                    .allowed("status")
                    .default("eq|paused"),
                AdvancedFilter::date()
                    .allowed("day")
                    .default("eq|10/02/2026"),
            ])
            .build()
    };
    assert_eq!(ids(build("").unwrap()).await, [2]);
    for query in [
        "filter[status][]=x",
        "filter[status][0]=paused",
        "filter[status]=in|",
        "filter[status]=nin|",
        "filter[status]=eq|",
        "filter[day]=eq|",
        "filter[day]=eq|31/02/2026",
        "filter[day][]=x",
    ] {
        let result = build(query).map(|query| bindings(&query));
        assert!(result.is_err(), "{query}: {result:?}");
    }
}

/// An `or` inside one field never reaches past the tenant.
#[laravel::test(app = app)]
async fn or_groups_stay_inside_the_tenant() {
    seed().await;
    let or = |a: Value, b: Value| json!({"type": "group", "operator": "or", "children": [a, b]});
    let not = |a: Value| json!({"type": "group", "operator": "or", "not": true, "children": [a]});
    let string = AdvancedFilter::string().config(v2());
    let date = AdvancedFilter::date().config(v2());
    let cases: Vec<(&AdvancedFilter, &str, Value)> = vec![
        (
            &string,
            "name",
            expression(or(
                condition("eq", json!("SECRET")),
                condition("eq", json!("Alpha")),
            )),
        ),
        (
            &string,
            "name",
            expression(or(
                condition("con", json!("")),
                condition("eq", json!("SECRET")),
            )),
        ),
        (
            &string,
            "name",
            expression(not(condition("eq", json!("Alpha")))),
        ),
        (
            &string,
            "name",
            expression(json!({"type": "condition", "op": "eq", "value": "Alpha", "not": true})),
        ),
        (
            &string,
            "name",
            conditions(json!([
                {"join": "and", "operator": "eq", "value": "SECRET", "index": null},
                {"join": "or", "operator": "eq", "value": "Alpha", "index": null},
                {"join": "or", "operator": "neq", "value": "zzz", "index": null},
            ])),
        ),
        (&string, "status", json!("null|")),
        (&string, "status", json!("nnull|")),
        (&date, "day", json!("neq|10/01/2026")),
        (&date, "day", json!("in|10/01/2026,10/03/2026")),
        (
            &date,
            "day",
            expression(or(
                condition("null", json!(null)),
                condition("relative", json!("today")),
            )),
        ),
    ];
    for (filter, property, value) in cases {
        let query = filter.apply(tenant(), &value, property).unwrap();
        let text = sql(&query);
        let rest = text
            .strip_prefix(&format!("{TENANT_SQL} and "))
            .unwrap_or_else(|| panic!("{value}: {text}"));
        assert!(
            is_one_term(rest),
            "{value}: an `or` escapes its group: {text}"
        );
        assert!(!ids(query).await.contains(&6), "{value}: {text}");
    }
}

/// Whether every `or` of a condition sits inside parentheses.
fn is_one_term(condition: &str) -> bool {
    let mut depth = 0;
    condition.split_inclusive([' ', '(', ')']).all(|piece| {
        if piece.ends_with('(') {
            depth += 1;
        }
        if piece.ends_with(')') {
            depth -= 1;
        }
        depth > 0 || piece != "or "
    })
}

#[laravel::test(app = app)]
async fn null_compares_with_is_null() {
    seed().await;
    let string = AdvancedFilter::string().config(v2());
    let select = AdvancedFilter::select().config(v2());
    for filter in [&string, &select] {
        let eq = expression(condition("eq", json!(null)));
        let neq = expression(condition("neq", json!(null)));
        let query = filter.apply(tenant(), &eq, "status").unwrap();
        // The mark of the filter's statement follows its condition.
        assert_eq!(
            sql(&query),
            format!("{TENANT_SQL} and `status` is null and 1 = 1")
        );
        assert_eq!(ids(query).await, [3]);
        assert_eq!(kept(filter, neq, "status").await, [1, 2, 4, 5]);
    }
    let limited = AdvancedFilter::select_values(["active"]).config(v2());
    for value in [json!(null), json!([null])] {
        assert_refused(&limited, "status", &[expression(condition("eq", value))]);
    }
    for op in ["con", "ncon", "bw", "ew", "nbw", "new", "in", "nin"] {
        let value = if matches!(op, "in" | "nin") {
            json!([null, "active"])
        } else {
            json!(null)
        };
        assert_refused(&string, "status", &[expression(condition(op, value))]);
    }
}

/// The query builder turns `true` and `false` into booleans before a filter sees them.
#[laravel::test(app = app)]
async fn booleans_of_the_query_string_keep_their_meaning() {
    seed().await;
    async fn through(query: &str) -> Result<Vec<i64>, String> {
        let built = QueryBuilder::new(tenant(), QueryBuilderRequest::from_query(query).unwrap())
            .allowed_filters([
                AdvancedFilter::string().allowed("name"),
                AdvancedFilter::select().allowed("active"),
                AdvancedFilter::number().allowed("score"),
                AdvancedFilter::date().allowed("day"),
            ])
            .build()
            .map_err(|error| error.to_string())?;
        Ok(ids(built).await)
    }
    assert_eq!(through("filter[name]=true").await, Ok(vec![4]));
    assert_eq!(through("filter[name]=false").await, Ok(vec![]));
    assert_eq!(through("filter[active]=true").await, Ok(vec![1, 3, 4]));
    assert_eq!(through("filter[active]=false").await, Ok(vec![2, 5]));
    assert!(through("filter[score]=true").await.is_err());
    assert!(through("filter[score]=false").await.is_err());
    assert!(through("filter[day]=true").await.is_err());
    // A select whose allowed values are the words binds the words.
    let words = AdvancedFilter::select_values(["true", "false"]);
    let query = words.apply(tenant(), &json!(false), "status").unwrap();
    assert!(
        bindings(&query).contains("\"false\""),
        "{}",
        bindings(&query)
    );
}

#[laravel::test(app = app)]
async fn a_default_operator_no_filter_has_is_a_server_error() {
    let config = config_with(|c| c.filters.defaults.string = "contains".into());
    let error = AdvancedFilter::string()
        .config(config)
        .apply(tenant(), &json!("SECRET"), "name")
        .map(|query| sql(&query))
        .unwrap_err();
    assert_eq!(error.status(), 500, "{error}");
}

/// With a negated default, a misspelt operator read as text would keep almost every row.
#[laravel::test(app = app)]
async fn a_misspelt_operator_is_refused_under_a_negated_default() {
    let config = config_with(|c| c.filters.defaults.string = "ncon".into());
    let filter = AdvancedFilter::string().config(config);
    assert_refused(&filter, "name", &[json!("conn|Alpha")]);
}

/// The filter keys of a definition read the same way.
#[laravel::test(app = app)]
async fn a_definition_refuses_an_unreadable_value() {
    let definition = QueryDefinition::<Client>::new("clients").field(Field::new("name"));
    for query in ["filter[created_at]=eq|2026-03-10", "filter[name]=in|"] {
        let result = QueryBuilder::new(tenant(), QueryBuilderRequest::from_query(query).unwrap())
            .allowed_filters(definition.build("*").unwrap().filters)
            .build()
            .map(|query| sql(&query));
        assert!(result.is_err(), "{query}: {result:?}");
    }
}

/// A blank box of a number, date or limited select counts as not sent.
#[laravel::test(app = app)]
async fn a_blank_value_counts_as_not_sent() {
    seed().await;
    for (name, filter, property) in kinds() {
        if !IGNORE_BLANK.contains(&name) {
            continue;
        }
        assert!(
            filter.condition(&json!(""), property).unwrap().is_none(),
            "{name}"
        );
        let query = filter.apply(tenant(), &json!(""), property).unwrap();
        assert_eq!(sql(&query), TENANT_SQL, "{name}");
        // Only the empty string itself: anything that names an operator or a list stays a 400.
        assert_refused(
            &filter,
            property,
            &[
                json!(" "),
                json!([]),
                json!([""]),
                json!(["eq", ""]),
                json!("eq|"),
                json!("gte|"),
                json!("in|"),
                json!("nin|"),
                json!(null),
                expression(condition("eq", json!(""))),
                conditions(json!([
                    {"join": "and", "operator": "eq", "value": "", "index": null}
                ])),
            ],
        );
    }
}

/// The query builder applies a default only to a filter that is absent, and a filter cannot see
/// that it has one: a blank value annuls it, unless it is dropped before the query is built.
#[laravel::test(app = app)]
async fn a_blank_value_annuls_a_default_unless_dropped() {
    seed().await;
    let build = |request: QueryBuilderRequest| {
        QueryBuilder::new(tenant(), request)
            .allowed_filters([
                AdvancedFilter::date()
                    .allowed("day")
                    .default("eq|10/02/2026"),
                AdvancedFilter::number().allowed("score").default("gte|20"),
                AdvancedFilter::select_values(["active", "paused"])
                    .allowed("status")
                    .default("eq|paused"),
            ])
            .build()
            .unwrap()
    };
    let blank =
        || QueryBuilderRequest::from_query("filter[day]=&filter[score]=&filter[status]=").unwrap();
    let query = build(blank());
    assert_eq!(sql(&query), TENANT_SQL);
    assert_eq!(ids(query).await, [1, 2, 3, 4, 5]);
    let dropped = drop_empty_filters(&blank(), &Default::default()).unwrap();
    assert_eq!(ids(build(dropped)).await, [2]);
}

/// With the adapter, a blank legacy value leaves the field's other conditions alone.
#[laravel::test(app = app)]
async fn a_blank_value_next_to_filter_key_conditions_is_not_sent() {
    seed().await;
    let build = |query: &str| {
        let parameters = Default::default();
        let request = QueryBuilderRequest::from_query(query).unwrap();
        let request = normalize(&request, &v2(), &parameters).unwrap();
        QueryBuilder::new(tenant(), request)
            .allowed_filters([
                AdvancedFilter::date().config(v2()).allowed("day"),
                AdvancedFilter::number().config(v2()).allowed("score"),
            ])
            .build()
    };
    for query in [
        "filter[day]=&filter[day|gte]=01/03/2026",
        "filter[day|gte]=01/03/2026&filter[day]=",
        "filter[score]=&filter[day|gte]=01/03/2026",
    ] {
        assert_eq!(ids(build(query).unwrap()).await, [4, 5], "{query}");
    }
    assert_eq!(
        sql(&build("filter[day]=&filter[score]=").unwrap()),
        TENANT_SQL
    );
    for query in ["filter[day|gte]=", "filter[score|in]="] {
        assert!(build(query).is_err(), "{query}");
    }
    let only_blank = conditions(json!([
        {"join": "and", "operator": null, "value": "", "index": null}
    ]));
    let query = AdvancedFilter::date()
        .config(v2())
        .apply(tenant(), &only_blank, "day")
        .unwrap();
    assert_eq!(sql(&query), TENANT_SQL);
}

/// Where a blank value can be compared it still is.
#[laravel::test(app = app)]
async fn an_empty_text_value_still_restricts() {
    seed().await;
    let string = AdvancedFilter::string();
    let select = AdvancedFilter::select();
    assert_eq!(kept(&string, json!(""), "status").await, [1, 2, 4, 5]);
    assert_eq!(kept(&string, json!("eq|"), "status").await, [5]);
    assert_eq!(
        kept(&string, json!("ncon|"), "status").await,
        Vec::<i64>::new()
    );
    assert_eq!(kept(&select, json!(""), "status").await, [5]);
    let blank_allowed = AdvancedFilter::select_values(["", "active"]);
    assert_eq!(kept(&blank_allowed, json!(""), "status").await, [5]);
}
