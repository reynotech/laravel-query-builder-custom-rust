//! Regression tests of the hardening pass, on SQLite in memory and on the generated SQL.

mod sqlite;

use laravel::db::{self, Builder, col};
use query_builder_custom::{
    AdvancedFilter, Config, DistinctValues, Error, Field, QueryDefinition, RemoteSelect,
    RemoteSelectRequest, Selectable, drop_empty_filters, http_error, normalize, selectable,
};
use serde_json::{Value, json};
use spatie_query_builder::{AllowedFilter, QueryBuilder, QueryBuilderRequest};
use sqlite::*;

fn request(query: &str) -> QueryBuilderRequest {
    QueryBuilderRequest::from_query(query).unwrap()
}

fn list(count: usize) -> String {
    (0..count)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

fn status_of(error: Error) -> u16 {
    laravel::Error::from(error).status().as_u16()
}

#[laravel::test(app = app)]
async fn like_wildcards_match_only_themselves_on_sqlite() {
    seed().await;
    let string = AdvancedFilter::string();
    assert_eq!(kept(&string, json!("con|%"), "name").await, [2]);
    assert_eq!(kept(&string, json!("con|_"), "name").await, [3]);
    assert_eq!(kept(&string, json!("bw|50%"), "name").await, [2]);
    assert_eq!(kept(&string, json!("ew|_b"), "name").await, [3]);
    assert_eq!(kept(&string, json!("ncon|_"), "name").await, [1, 2, 4, 5]);
    assert_eq!(
        kept(&string, json!("con|\\"), "name").await,
        Vec::<i64>::new()
    );
    for (search, found) in [("%", "50% off"), ("_", "a_b")] {
        let page = RemoteSelect::new(&["name"])
            .label_value("name", "id")
            .paginate(
                tenant(),
                &RemoteSelectRequest::from_value(&json!({"search": search})),
            )
            .await
            .unwrap();
        let labels: Vec<_> = page.data.iter().map(|option| &option.label).collect();
        assert_eq!(labels, [&json!(found)], "{search}");
    }
}

#[laravel::test(app = app)]
async fn request_values_are_limited() {
    seed().await;
    let number = AdvancedFilter::number();
    let date = AdvancedFilter::date();
    let string = AdvancedFilter::string();
    let refused = |filter: &AdvancedFilter, value: Value, property: &str| {
        filter
            .apply(tenant(), &value, property)
            .err()
            .map(|error| error.status())
    };
    // 500 values are the default, and 500 `or` branches still run on SQLite.
    let at = vec!["10/01/2026"; 500].join(",");
    assert_eq!(kept(&date, json!(format!("in|{at}")), "day").await, [1]);
    assert_eq!(
        refused(&number, json!(format!("in|{}", list(500))), "score"),
        None
    );
    for value in [
        json!(format!("in|{}", list(501))),
        json!(format!("nin|{}", list(501))),
        json!(format!("bw|{}", list(501))),
        json!(["in", vec![1; 501]]),
        json!(["in", ",".repeat(500)]),
    ] {
        assert_eq!(refused(&number, value, "score"), Some(400));
    }
    // The length limit is per value: a long list of short values is not a long value.
    assert_eq!(refused(&string, json!("x".repeat(2000)), "name"), None);
    assert_eq!(refused(&string, json!("x".repeat(2001)), "name"), Some(400));
    let long = vec!["x".repeat(2000); 3].join(",");
    assert_eq!(refused(&string, json!(format!("in|{long}")), "name"), None);
    assert_eq!(
        refused(&string, json!(["eq", "x".repeat(2001)]), "name"),
        Some(400)
    );
    assert_eq!(
        refused(&string, json!(format!("in|{}", "x".repeat(2001))), "name"),
        Some(400)
    );
    let small = AdvancedFilter::number().config(config_with(|c| c.filters.limits.max_values = 2));
    assert_eq!(refused(&small, json!("in|1,2"), "score"), None);
    assert_eq!(refused(&small, json!("in|1,2,3"), "score"), Some(400));
}

#[laravel::test(app = app)]
async fn conditions_and_expressions_are_limited() {
    let config = config_with(|c| {
        c.filters.spatie_v2.enabled = true;
        c.filters.limits.max_conditions = 2;
        c.filters.limits.max_values = 3;
        c.filters.limits.max_payload_length = 400;
        c.filters.boolean_expressions.max_values_per_condition = 3;
        c.filters.boolean_expressions.max_payload_length = 400;
    });
    let string = AdvancedFilter::string().config(config);
    let status = |value: Value| {
        string
            .apply(tenant(), &value, "name")
            .err()
            .map(|error| error.status())
    };
    let item = |operator: &str, value: &str| json!({"join": "and", "operator": operator, "value": value, "index": null});
    assert_eq!(
        status(conditions(json!([item("eq", "a"), item("eq", "b")]))),
        None
    );
    assert_eq!(
        status(conditions(json!([
            item("eq", "a"),
            item("eq", "b"),
            item("eq", "c")
        ]))),
        Some(400)
    );
    // The values of every condition of a field add up.
    assert_eq!(
        status(conditions(json!([item("in", "a,b"), item("eq", "c")]))),
        None
    );
    assert_eq!(
        status(conditions(json!([item("in", "a,b"), item("in", "c,d")]))),
        Some(400)
    );
    assert_eq!(
        status(conditions(json!([item("eq", &"a".repeat(500))]))),
        Some(400)
    );
    // A list written as one string counts its members.
    assert_eq!(status(expression(condition("in", json!("a,b,c")))), None);
    assert_eq!(
        status(expression(condition("in", json!("a,b,c,d")))),
        Some(400)
    );
    assert_eq!(
        status(expression(condition("eq", json!("a".repeat(500))))),
        Some(400)
    );
    // A payload sent as an object is held to the same size as its text.
    let object = condition("eq", json!("a".repeat(500)));
    assert!(
        query_builder_custom::BooleanFilterExpression::from_payload(&object, &{
            config_with(|c| c.filters.boolean_expressions.max_payload_length = 400)
        })
        .is_err()
    );
}

#[laravel::test(app = app)]
async fn a_remote_select_search_is_limited() {
    seed().await;
    let search = |text: String| RemoteSelectRequest::from_value(&json!({"search": text}));
    let select = RemoteSelect::new(&["name"]).label_value("name", "id");
    assert!(
        select
            .paginate(tenant(), &search("x".repeat(2000)))
            .await
            .is_ok()
    );
    let select = RemoteSelect::new(&["name"]).label_value("name", "id");
    let error = select
        .paginate(tenant(), &search("x".repeat(2001)))
        .await
        .unwrap_err();
    assert_eq!(error.status(), 400);
    let error = RemoteSelect::new(&["name"])
        .max_search_length(3)
        .paginate(tenant(), &search("abcd".into()))
        .await
        .unwrap_err();
    assert_eq!(error.status(), 400);
}

#[laravel::test(app = app)]
async fn errors_carry_their_http_status() {
    assert_eq!(status_of(Error::InvalidFilterValue("x".into())), 400);
    assert_eq!(status_of(Error::InvalidArgument("x".into())), 400);
    assert_eq!(
        status_of(Error::InvalidFilterOperator {
            operator: "x".into(),
            filter: "y"
        }),
        400
    );
    assert_eq!(status_of(Error::Configuration("x".into())), 500);
    assert_eq!(status_of(Error::from_framework("x")), 500);

    let build = |filter: AllowedFilter<Client>, query: &str| {
        QueryBuilder::new(tenant(), request(query))
            .allowed_filters([filter])
            .build()
            .map(|_| ())
            .map_err(|error| http_error(error).status().as_u16())
    };
    let day = || AdvancedFilter::date().allowed("day");
    assert_eq!(build(day(), "filter[day]=zzz"), Err(400));
    assert_eq!(build(day(), "filter[other]=1"), Err(400));
    // A fault of the application is not the client's.
    let broken = AdvancedFilter::date_with(Some("Y-m-d"), None)
        .config(config_with(|c| c.app.timezone = "Mars/Olympus".into()))
        .allowed("day");
    assert_eq!(build(broken, "filter[day]=relative|today"), Err(500));
}

#[laravel::test(app = app)]
async fn a_bad_setting_is_found_by_validate() {
    Config::default().validate().unwrap();
    let broken: [fn(&mut Config); 6] = [
        |c| c.filters.delimiter = ",".into(),
        |c| c.filters.defaults.string = "contains".into(),
        |c| c.filters.defaults.date = "con".into(),
        |c| {
            c.filters
                .operator_aliases
                .insert("is".into(), "equals".into());
        },
        |c| c.app.timezone = "Mars/Olympus".into(),
        |c| c.dates.date = Some("q".into()),
    ];
    for (index, change) in broken.into_iter().enumerate() {
        let error = config_with(change).validate().unwrap_err();
        assert_eq!(error.status(), 500, "{index}: {error}");
    }
}

#[laravel::test(app = app)]
async fn a_filter_keeps_its_own_settings_inside_a_definition() {
    let strict = config_with(|c| c.filters.delimiter = "~".into());
    let definition = QueryDefinition::<Client>::new("clients")
        .field(Field::new("name").filter(AdvancedFilter::string().config(strict)))
        .field(Field::new("status"));
    let built = QueryBuilder::new(
        tenant(),
        request("filter[name]=eq~Beta&filter[status]=eq|x"),
    )
    .allowed_filters(definition.build("").unwrap().filters)
    .build()
    .unwrap();
    assert!(
        sql(&built).ends_with("and `name` = ? and 1 = 1 and `status` = ? and 1 = 1"),
        "{}",
        sql(&built)
    );
    assert!(
        bindings(&built).contains("\"Beta\""),
        "{}",
        bindings(&built)
    );
}

#[laravel::test(app = app)]
async fn a_callback_filter_may_split_like_the_php_trait() {
    seed().await;
    let field = |delimiter: Option<&str>| {
        let field = Field::<Client>::new("name").callback_filter(|query, value| {
            let names: Vec<String> = match value {
                Value::Array(items) => items
                    .iter()
                    .filter_map(|item| item.as_str().map(String::from))
                    .collect(),
                value => value.as_str().map(String::from).into_iter().collect(),
            };
            Ok(query.filter(col("name").is_in(names)))
        });
        match delimiter {
            Some(delimiter) => field.value_delimiter(delimiter),
            None => field,
        }
    };
    let run = |delimiter: Option<&'static str>, query: &'static str| async move {
        let definition = QueryDefinition::<Client>::new("clients").field(field(delimiter));
        let built = QueryBuilder::new(tenant(), request(query))
            .allowed_filters(definition.build("").unwrap().filters)
            .build()
            .unwrap();
        ids(built).await
    };
    assert_eq!(run(None, "filter[name]=Alpha,Beta").await, [1, 5]);
    assert_eq!(run(Some("|"), "filter[name]=Alpha|Beta").await, [1, 5]);
    assert_eq!(
        run(Some("|"), "filter[name]=Alpha,Beta").await,
        Vec::<i64>::new()
    );
}

#[laravel::test(app = app)]
async fn large_numbers_are_bound_exactly() {
    let number = AdvancedFilter::number();
    let bound = |value: &str, property: &str| {
        bindings(&number.apply(tenant(), &json!(value), property).unwrap())
    };
    assert!(bound("9223372036854775807", "score").contains("BigInt"));
    assert!(bound("18446744073709551615", "score").contains("Decimal"));
    assert!(bound("12345678901234567.89", "score").contains("Decimal"));
    assert!(bound("0.30000000000000004", "score").contains("Decimal"));
    // Never a double on a column: MySQL would keep that type for the statement's next requests.
    assert!(bound("10.50", "score").contains("Decimal"));
    assert!(bound("100000000000000000000.0", "score").contains("Decimal"));
    assert!(bound("1e3", "score").contains("Decimal"));
    assert!(bound("-2.5E-3", "score").contains("Decimal"));
    assert!(bound("0e500", "score").contains("Decimal"));
    assert!(bound("10.50", "meta->value").contains("Double"));
    // A JSON path has no type that turns a text decimal back into a number.
    assert!(bound("18446744073709551615", "meta->value").contains("Double"));
    // An exponent past what a `DECIMAL` holds is refused on a column.
    for value in ["NaN", "inf", "1e999", "1e300", "1e-300", " ", "0x10"] {
        assert!(
            number.apply(tenant(), &json!(value), "score").is_err(),
            "{value}"
        );
    }
}

/// A statement is reused with the types it first bound: each kind of binding writes its own SQL.
#[laravel::test(app = app)]
async fn each_kind_of_binding_writes_its_own_statement() {
    let written =
        |filter: AdvancedFilter| sql(&filter.apply(tenant(), &json!("eq|7"), "name").unwrap());
    let number = written(AdvancedFilter::number());
    let string = written(AdvancedFilter::string());
    assert_eq!(string, format!("{TENANT_SQL} and `name` = ? and 1 = 1"));
    assert_eq!(string, written(AdvancedFilter::select()));
    assert_eq!(number, format!("{string} and 1 = 1"));
}

/// A list member is bound whole, so it is measured whole: separators in it do not shorten it.
#[laravel::test(app = app)]
async fn a_list_member_is_measured_as_it_is_bound() {
    let config = config_with(|c| {
        c.filters.spatie_v2.enabled = true;
        c.filters.limits.max_value_length = 10;
    });
    let long = "aaaa,aaaa,aaaa";
    for filter in [AdvancedFilter::string(), AdvancedFilter::select()] {
        let filter = filter.config(config.clone());
        for value in [
            json!(["in", [long]]),
            json!(["nin", ["a", long]]),
            json!(["con", [long]]),
            conditions(json!([
                {"join": "and", "operator": "in", "value": [long], "index": null}
            ])),
        ] {
            let error = filter.condition(&value, "name").expect_err("too long");
            assert_eq!(status_of(error), 400, "{value}");
        }
        // A list written as one string is split, and its members are measured apart.
        for value in [json!(format!("in|{long}")), json!(["in", long])] {
            assert!(filter.condition(&value, "name").is_ok(), "{value}");
        }
    }
}

/// The mark stands for a type only while no request input makes a filter bind another one.
#[laravel::test(app = app)]
async fn no_request_value_changes_what_a_filter_binds() {
    let scalars = [
        json!("7"),
        json!("true"),
        json!(7),
        json!(true),
        json!(false),
        json!(1.5),
        json!(null),
        json!("10/03/2026"),
        json!("10/03/2026 08:00 am"),
    ];
    let mut values = scalars.to_vec();
    values.extend(["my|03/2026", "relative|today", "bw|1,2", "in|1,true"].map(|v| json!(v)));
    for operator in ["eq", "neq", "gt", "con", "in", "nin", "bw"] {
        for value in &scalars {
            let members = json!([value, value]);
            if let Some(text) = value.as_str() {
                values.push(json!(format!("{operator}|{text}")));
            }
            values.push(json!([operator, value]));
            for value in [value, &members] {
                let leaf = condition(operator, value.clone());
                values.push(expression(leaf.clone()));
                values.push(expression(
                    json!({"type": "group", "operator": "or", "children": [leaf]}),
                ));
                values.push(conditions(json!([
                    {"join": "and", "operator": operator, "value": value, "index": null}
                ])));
            }
        }
    }
    let filters = [
        ("string", AdvancedFilter::string()),
        ("select", AdvancedFilter::select()),
        ("date", AdvancedFilter::date()),
        ("date_time", AdvancedFilter::date_time()),
        ("number", AdvancedFilter::number()),
    ];
    for (name, filter) in filters {
        let filter = filter.config(v2());
        let mut conditions_built = 0;
        for column in ["name", "meta->code"] {
            for value in &values {
                let Ok(query) = filter.apply(tenant(), value, column) else {
                    continue;
                };
                conditions_built += 1;
                let sql = query.to_sql().unwrap();
                // The first binding is the tenant's.
                for binding in &sql.bindings()[1..] {
                    let number = matches!(
                        binding,
                        db::Value::BigInteger(_) | db::Value::Decimal(_) | db::Value::Double(_)
                    );
                    let text = matches!(binding, db::Value::Text(_));
                    assert!(
                        if name == "number" { number } else { text },
                        "{name} {column} {value}: {binding:?}"
                    );
                }
            }
        }
        assert!(conditions_built > 20, "{name}: {conditions_built}");
    }
}

/// A decimal is bound as text on SQLite: a numeric column still compares it as a number.
#[laravel::test(app = app)]
async fn fractions_compare_as_numbers_on_sqlite() {
    seed().await;
    let number = AdvancedFilter::number();
    for (value, kept_ids) in [
        ("eq|10.5", vec![1]),
        ("eq|10.50", vec![1]),
        ("eq|2e1", vec![2]),
        ("neq|10.50", vec![2, 4, 5]),
        ("lt|10.50", vec![5]),
        ("gt|9.5", vec![1, 2, 4]),
        ("bw|5.0,10.5", vec![1, 5]),
        ("in|10.5,30.0", vec![1, 4]),
        ("nin|10.5,30.0", vec![2, 5]),
    ] {
        assert_eq!(
            kept(&number, json!(value), "score").await,
            kept_ids,
            "{value}"
        );
    }
}

#[laravel::test(app = app)]
async fn number_filters_on_a_json_path_compare_as_numbers() {
    seed().await;
    let number = AdvancedFilter::number();
    assert_eq!(
        kept(&number, json!("gt|18446744073709551615"), "meta->value").await,
        Vec::<i64>::new()
    );
    assert_eq!(
        kept(&number, json!("lt|18446744073709551615"), "meta->value").await,
        [1, 2, 4, 5]
    );
}

#[laravel::test(app = app)]
async fn the_last_day_has_no_next_day() {
    seed().await;
    run("INSERT INTO clients (id, tenant_id, name, active, day) VALUES (7, 1, 'End', 1, '9999-12-31')")
        .await;
    let date = AdvancedFilter::date();
    let last = "31/12/9999";
    for (value, expected) in [
        (format!("eq|{last}"), vec![7]),
        (format!("neq|{last}"), vec![1, 2, 4, 5]),
        (format!("lt|{last}"), vec![1, 2, 4, 5]),
        (format!("lte|{last}"), vec![1, 2, 4, 5, 7]),
        (format!("gt|{last}"), vec![]),
        (format!("gte|{last}"), vec![7]),
        ("lte|30/12/9999".into(), vec![1, 2, 4, 5]),
        (format!("bw|01/01/2026,{last}"), vec![1, 2, 4, 5, 7]),
        (format!("in|{last}"), vec![7]),
        ("my|12/9999".into(), vec![7]),
        ("bmy|03/2026,12/9999".into(), vec![4, 5, 7]),
    ] {
        assert_eq!(kept(&date, json!(value), "day").await, expected, "{value}");
    }
}

/// A pattern without seconds names a whole minute or day, not one instant.
#[laravel::test(app = app)]
async fn a_date_time_pattern_without_seconds_keeps_the_seconds() {
    seed().await;
    let minute = AdvancedFilter::date_time_with(Some("d/m/Y H:i"), None);
    let value = "10/03/2026 08:00";
    assert_eq!(
        kept(&minute, json!(format!("eq|{value}")), "seen_at").await,
        [4]
    );
    assert_eq!(
        kept(&minute, json!(format!("lte|{value}")), "seen_at").await,
        [1, 2, 4]
    );
    assert_eq!(
        kept(&minute, json!(format!("gt|{value}")), "seen_at").await,
        [5]
    );
    assert_eq!(
        kept(&minute, json!(format!("neq|{value}")), "seen_at").await,
        [1, 2, 5]
    );
    assert_eq!(
        kept(&minute, json!(format!("bw|{value},{value}")), "seen_at").await,
        [4]
    );
    assert_eq!(
        kept(&minute, json!(format!("in|{value}")), "seen_at").await,
        [4]
    );
    let day = AdvancedFilter::date_time_with(Some("d/m/Y"), None);
    assert_eq!(kept(&day, json!("eq|10/03/2026"), "seen_at").await, [4, 5]);
    // The default pattern, `d/m/Y h:i a`, stops at the minute too.
    let default = AdvancedFilter::date_time();
    assert_eq!(
        kept(&default, json!("eq|10/03/2026 08:00 am"), "seen_at").await,
        [4]
    );
    // With seconds the comparison stays exact.
    let second = AdvancedFilter::date_time_with(Some("d/m/Y H:i:s"), None);
    assert_eq!(
        kept(&second, json!("eq|10/03/2026 08:00:00"), "seen_at").await,
        Vec::<i64>::new()
    );
}

#[laravel::test(app = app)]
async fn a_blank_box_can_be_dropped_before_filtering() {
    seed().await;
    let parameters = spatie_query_builder::Parameters::default();
    let sent =
        request("filter[name]=&filter[score]=&filter[day][]=&filter[status]=eq|&filter[active]=0");
    let kept = drop_empty_filters(&sent, &parameters).unwrap();
    assert_eq!(
        kept.data()["filter"],
        json!({"status": "eq|", "active": "0"})
    );
    let build = |query: &str| {
        let request = drop_empty_filters(&request(query), &parameters).unwrap();
        QueryBuilder::new(tenant(), request)
            .allowed_filters([
                AdvancedFilter::date()
                    .allowed("day")
                    .default("eq|10/02/2026"),
                AdvancedFilter::string()
                    .allowed("status")
                    .default("eq|paused"),
            ])
            .build()
            .unwrap()
    };
    for query in [
        "",
        "filter[day]=&filter[status]=",
        "filter[day]=&filter[status][]=",
    ] {
        assert_eq!(ids(build(query)).await, [2], "{query}");
    }
    // And it goes before the v2 adapter.
    let config = v2();
    let empty = request("filter[day|gte]=&filter[name]=x");
    let dropped = drop_empty_filters(&empty, &parameters).unwrap();
    let normalized = normalize(&dropped, &config, &parameters).unwrap();
    assert_eq!(json!(normalized.data()), json!({"filter": {"name": "x"}}));
}

fn assert_one(queries: &std::sync::Mutex<Vec<String>>) {
    // Copied out: a failing assertion must not format under its own lock.
    let sent = queries.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "{sent:?}");
}

#[laravel::test(app = app)]
async fn a_page_of_options_is_one_query() {
    seed().await;
    let queries = record_queries();
    let page = RemoteSelect::new(&["name"])
        .label_value("name", "id")
        .per_page(2)
        .paginate(tenant(), &RemoteSelectRequest::from_value(&json!({})))
        .await
        .unwrap();
    assert!(page.has_more);
    assert_eq!(page.data.len(), 2);
    assert_one(&queries);

    queries.lock().unwrap().clear();
    let page = selectable::to_select_paginate(tenant(), 2, 3)
        .await
        .unwrap();
    assert!(!page.has_more);
    assert_eq!(page.data.len(), 1);
    assert_one(&queries);

    queries.lock().unwrap().clear();
    let definition = QueryDefinition::<Client>::new("clients").field(Field::new("name"));
    let page = DistinctValues::new(&definition)
        .select_paginate(
            tenant(),
            &RemoteSelectRequest::from_value(&json!({})),
            "name",
            Some(2),
        )
        .await
        .unwrap();
    assert!(page.has_more);
    assert_one(&queries);
}

impl Selectable for Client {
    fn selector(&self, _: Option<&str>) -> Value {
        json!({"id": self.id, "name": self.name})
    }
}

fn listing() -> QueryDefinition<Client> {
    QueryDefinition::<Client>::new("clients")
        .field(Field::new("status"))
        .field(Field::new("tenant_id").filter(AdvancedFilter::number()))
        .field(Field::new("active"))
        .field(Field::new("score"))
        .field(Field::new("day"))
        .field(Field::new("seen_at"))
        .field(Field::new("name"))
        .field(Field::new("mine").callback_filter(|query, _| Ok(query)))
        .addon("private", [Field::new("meta")])
}

async fn options(field: &str) -> Vec<Value> {
    let definition = listing();
    DistinctValues::new(&definition)
        .select_paginate(
            tenant(),
            &RemoteSelectRequest::from_value(&json!({})),
            field,
            Some(50),
        )
        .await
        .unwrap_or_else(|error| panic!("{field}: {error}"))
        .data
        .into_iter()
        .map(|option| option.value)
        .collect()
}

async fn every_page(
    definition: &QueryDefinition<Client>,
    field: &str,
    per_page: u64,
) -> Vec<Value> {
    let mut values = vec![];
    let mut cursor: Option<String> = None;
    loop {
        let page = DistinctValues::new(definition)
            .paginate(
                tenant(),
                &json!({"_dist": field, "_dcur": cursor}),
                Some(per_page),
            )
            .await
            .unwrap_or_else(|error| panic!("{field}: {error}"))
            .unwrap();
        values.extend(page.data);
        cursor = page.next_cursor;
        if cursor.is_none() {
            return values;
        }
    }
}

#[laravel::test(app = app)]
async fn distinct_values_of_nullable_and_typed_columns() {
    seed().await;
    assert_eq!(
        options("status").await,
        [json!(null), json!(""), json!("active"), json!("paused")]
    );
    assert_eq!(options("tenant_id").await, [json!(1)]);
    // A SQLite boolean is the integer it is stored as, as PDO returns it.
    assert_eq!(options("active").await, [json!(0), json!(1)]);
    assert_eq!(
        options("score").await,
        [
            json!(null),
            json!(5.0),
            json!(10.5),
            json!(20.0),
            json!(30.0)
        ]
    );
    assert_eq!(
        options("day").await,
        [
            json!(null),
            json!("2026-01-10"),
            json!("2026-02-10"),
            json!("2026-03-10")
        ]
    );
    assert_eq!(options("seen_at").await.len(), 5);
    // A cursor cannot page through NULL: the cursor endpoint leaves it out.
    let definition = listing();
    assert_eq!(
        every_page(&definition, "status", 1).await,
        [json!(""), json!("active"), json!("paused")]
    );
    assert_eq!(every_page(&definition, "score", 3).await.len(), 4);
    assert_eq!(
        every_page(&definition, "active", 1).await,
        [json!(0), json!(1)]
    );
}

#[laravel::test(app = app)]
async fn text_of_digits_stays_text() {
    seed().await;
    run("UPDATE clients SET name = '007' WHERE id = 1").await;
    assert_eq!(options("name").await[1], json!("50% off"));
    assert!(options("name").await.contains(&json!("007")));
}

#[laravel::test(app = app)]
async fn distinct_lists_only_what_the_request_may_filter() {
    seed().await;
    let definition = listing();
    let ask = |field: &'static str| json!({"_dist": field});
    for field in ["meta", "mine", "nothing"] {
        let error = DistinctValues::new(&definition)
            .paginate(tenant(), &ask(field), None)
            .await
            .unwrap_err();
        assert_eq!(
            error,
            Error::InvalidArgument("Invalid distinct field.".into()),
            "{field}"
        );
    }
    let page = DistinctValues::new(&definition)
        .addons("private")
        .paginate(tenant(), &ask("meta"), None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(page.data.len(), 4);
    let allowed = QueryDefinition::<Client>::new("clients").field(
        Field::aliased("title", "name")
            .callback_filter(|query, _| Ok(query))
            .distinct_values(true),
    );
    assert_eq!(every_page(&allowed, "title", 10).await.len(), 5);
    let hidden =
        QueryDefinition::<Client>::new("clients").field(Field::new("name").distinct_values(false));
    assert!(
        DistinctValues::new(&hidden)
            .paginate(tenant(), &ask("name"), None)
            .await
            .is_err()
    );
}

#[laravel::test(app = app)]
async fn a_distinct_search_stays_inside_the_query_it_was_given() {
    seed().await;
    let definition = listing();
    let constrained = |query: Builder<Client>| query.filter(col("id").gt(1));
    let page = DistinctValues::new(&definition)
        .pre_query(constrained)
        .paginate(
            tenant(),
            &json!({"_dist": "name", "_fdist": "SECRET"}),
            None,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(page.data, Vec::<Value>::new());
    let page = DistinctValues::new(&definition)
        .paginate(tenant(), &json!({"_dist": "score", "_fdist": 30}), None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(page.data, [json!(30.0)]);
    // A search that cannot be read does not list everything.
    for search in [json!(["SECRET"]), json!({"a": 1}), json!(true)] {
        let result = DistinctValues::new(&definition)
            .paginate(tenant(), &json!({"_dist": "name", "_fdist": search}), None)
            .await;
        assert_eq!(
            result.map_err(|error| error.status()).err(),
            Some(400),
            "{search}"
        );
    }
}
