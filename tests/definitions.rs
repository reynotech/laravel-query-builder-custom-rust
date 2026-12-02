//! Port of `HasQueryDefinitionTest`, `RemoteSelectTest`, the distinct values endpoint and
//! `SelectableCollectionTest`, on MySQL.

mod common;
use common::*;
use laravel::db::{self, sqlx::AssertSqlSafe};
use laravel::model::model;
use query_builder_custom::{
    Addons, AdvancedFilter, Config, DistinctValues, Error, Field, HasQueryDefinition,
    QueryDefinition, RemoteSelect, RemoteSelectPage, RemoteSelectRequest, Selectable,
    SelectableQuery, selectable,
};
use serde_json::{Value, json};
use spatie_query_builder::{QueryBuilder, QueryBuilderRequest};

#[model]
pub struct Client {
    pub id: i64,
    pub name: String,
    pub code: String,
    pub status: Option<String>,
    pub created_at: Option<laravel::time::Timestamp>,
}

impl Selectable for Client {
    fn selector(&self, kind: Option<&str>) -> Value {
        match kind {
            Some("foo") => json!({"value": format!("foo-{}", self.name)}),
            Some("remote") => json!({"label": self.name, "value": self.code}),
            _ => json!({"id": self.id, "name": self.name}),
        }
    }

    fn selector_single(&self, kind: &str) -> Value {
        json!(format!("single-{kind}-{}", self.name))
    }

    fn content(&self) -> Option<(String, Value)> {
        Some((self.id.to_string(), json!(self.name)))
    }
}

fn definition() -> QueryDefinition<Client> {
    QueryDefinition::<Client>::new("clients")
        .field(Field::simple("name"))
        .field(Field::new("status").filter(AdvancedFilter::select()))
        .field(Field::aliased("label", "clients.code"))
        .addon("extra", [Field::new("code").sortable()])
}

fn names_of(clients: &[Client]) -> Vec<&str> {
    clients.iter().map(|client| client.name.as_str()).collect()
}

async fn run(definition: &QueryDefinition<Client>, addons: &str, query: &str) -> Vec<String> {
    let built = definition.build(addons).unwrap();
    let clients = QueryBuilder::new(
        Client::query().order_by(Client::id.asc()),
        QueryBuilderRequest::from_query(query).unwrap(),
    )
    .allowed_filters(built.filters)
    .allowed_sorts(built.sorts)
    .get()
    .await
    .unwrap();
    names_of(&clients).into_iter().map(String::from).collect()
}

#[laravel::test(app = common::app)]
async fn a_definition_builds_filters_and_sorts() {
    prepare().await;
    let d = definition();
    assert_eq!(
        run(&d, "", "filter[name]=Norte").await,
        ["Norte Componentes", "Norte 2"]
    );
    assert_eq!(
        run(&d, "", "filter[status]=in|active,paused").await,
        ["Norte Componentes", "Sur Partes", "Centro"]
    );
    // `label` is the public name of `clients.code`; sortable because it is aliased.
    assert_eq!(run(&d, "", "filter[label]=eq|south").await, ["Sur Partes"]);
    assert_eq!(
        run(&d, "", "sort=-label&filter[status]=active").await,
        ["Norte Componentes", "Centro"]
    );
    assert_eq!(
        run(&d, "", "sort=label&filter[status]=active").await,
        ["Centro", "Norte Componentes"]
    );
}

#[laravel::test(app = common::app)]
async fn advanced_field_filters_read_the_definition_config() {
    prepare().await;
    let d = QueryDefinition::<Client>::new("clients")
        .config(config_with(|c| {
            c.filters
                .operator_aliases
                .insert("minimum".into(), "gte".into());
        }))
        .field(Field::new("id").filter(AdvancedFilter::number()));
    assert_eq!(
        run(&d, "", "filter[id]=minimum|3").await,
        run(&d, "", "filter[id]=gte|3").await
    );
}

#[laravel::test(app = common::app)]
async fn distinct_values_inherit_the_definition_config() {
    prepare().await;
    let d = QueryDefinition::<Client>::new("clients")
        .config(config_with(|c| {
            c.distinct.default_filterer = query_builder_custom::FilterKind::Select;
        }))
        .field(Field::new("status").filter(AdvancedFilter::select()));
    let request = RemoteSelectRequest {
        search: "act".into(),
        page: 1,
    };
    // The select filterer from the definition's config compares for equality: `act` finds nothing.
    let inherited = DistinctValues::new(&d)
        .select_paginate(Client::query(), &request, "status", None)
        .await
        .unwrap();
    assert!(inherited.data.is_empty());
    // An explicit config overrides the definition's: the default string filter finds `active`.
    let overridden = DistinctValues::new(&d)
        .config(Config::default())
        .select_paginate(Client::query(), &request, "status", None)
        .await
        .unwrap();
    assert_eq!(overridden.data.len(), 1);
}

#[laravel::test(app = common::app)]
async fn fields_without_a_sort_are_not_sortable_and_unknown_filters_are_rejected() {
    prepare().await;
    let d = definition();
    let built = d.build(Addons::none()).unwrap();
    let request = |query: &str| QueryBuilderRequest::from_query(query).unwrap();
    let run = |query: &str| {
        QueryBuilder::new(Client::query(), request(query))
            .allowed_filters(d.build("").unwrap().filters)
            .allowed_sorts(d.build("").unwrap().sorts)
            .build()
            .map(|_| ())
    };
    assert!(
        run("sort=status")
            .unwrap_err()
            .to_string()
            .contains("invalid sorts")
    );
    assert!(
        run("filter[code]=x")
            .unwrap_err()
            .to_string()
            .contains("invalid filters")
    );
    // Only `name` and `label` are sortable: `status` has a filter and no sort.
    assert_eq!(built.sorts.len(), 2);
}

#[laravel::test(app = common::app)]
async fn addons_add_fields_by_name_or_all() {
    prepare().await;
    let d = definition();
    assert_eq!(
        run(&d, "extra", "filter[code]=eq|south").await,
        ["Sur Partes"]
    );
    // The configured `dates` addon adds `created_at` with the date filter, sortable.
    assert_eq!(
        run(&d, "dates", "filter[created_at]=eq|01/03/2026").await,
        ["Centro"]
    );
    assert_eq!(
        run(&d, "*", "filter[created_at]=eq|01/03/2026").await,
        ["Centro"]
    );
    assert_eq!(
        run(
            &d,
            "dates",
            "sort=-created_at&filter[created_at]=gte|10/02/2026"
        )
        .await[0],
        "Norte 2"
    );
    // Without the addon the field is unknown.
    let built = d.build("").unwrap();
    let error = QueryBuilder::new(
        Client::query(),
        QueryBuilderRequest::from_query("filter[created_at]=x").unwrap(),
    )
    .allowed_filters(built.filters)
    .build()
    .unwrap_err();
    assert!(error.to_string().contains("created_at"), "{error}");
    assert!(
        matches!(definition().build("nope").err(), Some(Error::Configuration(m)) if m == "Unknown addon [nope].")
    );
}

#[laravel::test(app = common::app)]
async fn an_internal_name_without_a_dot_is_a_table_and_the_name_a_column() {
    prepare().await;
    let d = QueryDefinition::<Client>::new("clients").field(Field::new("code").internal("clients"));
    assert_eq!(
        d.internal_name("code").unwrap().as_deref(),
        Some("clients.code")
    );
    assert_eq!(d.internal_name("missing").unwrap(), None);
    assert_eq!(d.column("code"), "clients.code");
}

#[laravel::test(app = common::app)]
async fn remote_select_searches_only_the_declared_columns() {
    prepare().await;
    let select = RemoteSelect::new(&["name", "code"])
        .per_page(2)
        .label_value("name", "code");
    let request = RemoteSelectRequest::from_value(
        &json!({"search": " Norte ", "page": 1, "column": "password"}),
    );
    let page = select
        .paginate(Client::query().order_by(Client::id.asc()), &request)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&page).unwrap(),
        json!({
            "data": [{"label": "Norte Componentes", "value": "north"}, {"label": "Norte 2", "value": "north2"}],
            "current_page": 1, "has_more": false, "per_page": 2,
        })
    );
    // `%` and `_` in the search match only themselves.
    let request = RemoteSelectRequest::from_value(&json!({"search": "100%"}));
    let page = select.paginate(Client::query(), &request).await.unwrap();
    assert_eq!(page.data.len(), 1);
    let request = RemoteSelectRequest::from_value(&json!({"search": "real_"}));
    assert_eq!(
        select
            .paginate(Client::query(), &request)
            .await
            .unwrap()
            .data
            .len(),
        1
    );
    let request = RemoteSelectRequest::from_value(&json!({"search": "re_l"}));
    assert_eq!(
        select
            .paginate(Client::query(), &request)
            .await
            .unwrap()
            .data
            .len(),
        0
    );
}

#[laravel::test(app = common::app)]
async fn remote_select_pages_and_reads_the_selector() {
    prepare().await;
    let select = RemoteSelect::new(&["name"])
        .per_page(2)
        .label_value("name", "code");
    let page = |n: u64| RemoteSelectRequest::from_value(&json!({"page": n}));
    let second = select
        .paginate(Client::query().order_by(Client::id.asc()), &page(2))
        .await
        .unwrap();
    assert_eq!(
        (second.current_page, second.has_more, second.data.len()),
        (2, true, 2)
    );
    let last = select
        .paginate(Client::query().order_by(Client::id.asc()), &page(3))
        .await
        .unwrap();
    assert_eq!(
        (last.current_page, last.has_more, last.data.len()),
        (3, false, 1)
    );
    assert_eq!(
        RemoteSelectRequest::from_value(&json!({"page": "x", "search": 7})),
        RemoteSelectRequest {
            search: "7".into(),
            page: 1
        }
    );
    assert_eq!(
        RemoteSelectRequest::from_value(&json!({"page": -4})).page,
        1
    );
    let remote = RemoteSelect::new(&["name"])
        .per_page(1)
        .selector(Some("remote"))
        .label_value("label", "value");
    let page = remote
        .paginate_selectable(Client::query().order_by(Client::id.asc()), &page(1))
        .await
        .unwrap();
    assert_eq!(page.data[0].label, json!("Norte Componentes"));
    assert_eq!(page.data[0].value, json!("north"));
}

#[laravel::test(app = common::app)]
async fn distinct_values_are_validated_against_the_allowed_filters() {
    prepare().await;
    let d = definition();
    let distinct = DistinctValues::new(&d);
    let page = |search: &str| RemoteSelectRequest {
        search: search.into(),
        page: 1,
    };
    let all = distinct
        .select_paginate(Client::query(), &page(""), "status", Some(10))
        .await
        .unwrap();
    let labels: Vec<_> = all.data.iter().map(|option| option.label.clone()).collect();
    assert_eq!(
        labels,
        [
            json!(null),
            json!("active"),
            json!("archived"),
            json!("paused")
        ]
    );
    let some = distinct
        .select_paginate(Client::query(), &page("act"), "status", Some(10))
        .await
        .unwrap();
    assert_eq!(
        some.data
            .iter()
            .map(|o| o.value.clone())
            .collect::<Vec<_>>(),
        [json!("active")]
    );
    // The public name resolves to its internal column, and only allowed names resolve.
    let aliased = distinct
        .select_paginate(Client::query(), &page(""), "label", Some(10))
        .await
        .unwrap();
    assert_eq!(aliased.data.len(), 5);
    let error = distinct
        .select_paginate(Client::query(), &page(""), "password", None)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Invalid distinct field.");
    assert_eq!(error.status(), 400);
    // Pages of distinct values.
    let first = distinct
        .select_paginate(Client::query(), &page(""), "status", Some(2))
        .await
        .unwrap();
    assert_eq!((first.data.len(), first.has_more), (2, true));
}

#[laravel::test(app = common::app)]
async fn the_dist_cursor_endpoint_pages_and_filters() {
    prepare().await;
    let d = definition();
    let distinct =
        DistinctValues::new(&d).pre_query(|query| query.filter(Client::status.is_not_null()));
    // No `_dist`: the caller lists as usual.
    assert!(
        distinct
            .paginate(Client::query(), &json!({}), None)
            .await
            .unwrap()
            .is_none()
    );
    let first = distinct
        .paginate(Client::query(), &json!({"_dist": "status"}), Some(2))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.data, [json!("active"), json!("archived")]);
    let next = first.next_cursor.clone().expect("another page");
    let second = distinct
        .paginate(
            Client::query(),
            &json!({"_dist": "status", "_dcur": next}),
            Some(2),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.data, [json!("paused")]);
    assert_eq!(second.next_cursor, None);
    let searched = distinct
        .paginate(
            Client::query(),
            &json!({"_dist": "status", "_fdist": "bw|pa"}),
            Some(5),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(searched.data, [json!("paused")]);
    assert!(
        distinct
            .paginate(Client::query(), &json!({"_dist": "secret"}), None)
            .await
            .is_err()
    );
}

#[laravel::test(app = common::app)]
async fn selectable_helpers_shape_models_for_selects() {
    prepare().await;
    let clients = Client::query()
        .order_by(Client::id.asc())
        .limit(2)
        .get()
        .await
        .unwrap();
    assert_eq!(
        selectable::to_select(&clients, None),
        [
            json!({"id": 1, "name": "Norte Componentes"}),
            json!({"id": 2, "name": "Sur Partes"})
        ]
    );
    assert_eq!(
        selectable::to_select(&clients[..1], Some("foo")),
        [json!({"value": "foo-Norte Componentes"})]
    );
    // Without a kind, `toSelectSingle` reads `selector()`, as the PHP package does.
    assert_eq!(
        selectable::to_select_single(&clients[..1], None),
        [json!({"id": 1, "name": "Norte Componentes"})]
    );
    assert_eq!(
        selectable::to_select_single(&clients[..1], Some("foo")),
        [json!("single-foo-Norte Componentes")]
    );
    let content = selectable::to_data_content(&clients);
    assert_eq!(
        Value::Object(content),
        json!({"1": "Norte Componentes", "2": "Sur Partes"})
    );
    assert!(selectable::to_select::<Client>(&[], None).is_empty());
    let page = selectable::to_select_paginate(Client::query().order_by(Client::id.asc()), 2, 2)
        .await
        .unwrap();
    assert_eq!(
        (
            page.has_more,
            page.per_page,
            page.current_page,
            page.data.len()
        ),
        (true, 2, 2, 2)
    );
    let _ = Config::default();
}

#[laravel::test(app = common::app)]
async fn remote_select_rejects_empty_search_columns() {
    prepare().await;
    let request = RemoteSelectRequest::from_value(&json!({}));
    let error = RemoteSelect::new(&["name", ""])
        .paginate(Client::query(), &request)
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Configuration(_)));
    assert_eq!(
        error.to_string(),
        "Remote select search columns must be non-empty strings."
    );
    assert!(
        RemoteSelect::new(&[""])
            .paginate_selectable(Client::query(), &request)
            .await
            .is_err()
    );
}

#[laravel::test(app = common::app)]
async fn remote_select_returns_an_empty_page_for_the_requested_page() {
    prepare().await;
    let select = RemoteSelect::new(&[])
        .per_page(10)
        .label_value("display_name", "uuid");
    // No search columns: the search text is ignored and nothing narrows the query.
    let page = select
        .paginate(
            Client::query().filter(Client::id.eq(0)),
            &RemoteSelectRequest::from_value(&json!({"page": 3, "search": "anything"})),
        )
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&page).unwrap(),
        json!({"data": [], "current_page": 3, "has_more": false, "per_page": 10})
    );
}

#[laravel::test(app = common::app)]
async fn remote_select_reads_labels_and_values_from_serialized_columns_and_the_default_selector() {
    prepare().await;
    let by_default = RemoteSelect::new(&["name"]).per_page(1);
    let request = RemoteSelectRequest::from_value(&json!({"search": "   "}));
    // A blank search is trimmed to nothing and does not filter; label is `name`, value is `id`.
    let page = by_default
        .paginate(Client::query().order_by(Client::id.asc()), &request)
        .await
        .unwrap();
    assert_eq!(page.data[0].label, json!("Norte Componentes"));
    assert_eq!(page.data[0].value, json!(1));
    assert!(page.has_more);
    // A key the item does not have reads as null, as `data_get` does.
    let missing = RemoteSelect::new(&["name"])
        .per_page(1)
        .label_value("missing", "code")
        .paginate(Client::query().order_by(Client::id.asc()), &request)
        .await
        .unwrap();
    assert_eq!(missing.data[0].label, Value::Null);
    assert_eq!(missing.data[0].value, json!("north"));
    // `paginate_selectable` without `.selector(..)` reads `selector()` (`{id, name}`).
    let selectable = by_default
        .paginate_selectable(Client::query().order_by(Client::id.asc()), &request)
        .await
        .unwrap();
    assert_eq!(selectable.data[0].label, json!("Norte Componentes"));
    assert_eq!(selectable.data[0].value, json!(1));
    // A page of zero is read as the first.
    let zero = RemoteSelectRequest::from_value(&json!({"page": 0, "search": "norte"}));
    assert_eq!(
        by_default
            .paginate(Client::query().order_by(Client::id.asc()), &zero)
            .await
            .unwrap()
            .current_page,
        1
    );
}

#[laravel::test(app = common::app)]
async fn distinct_values_use_a_custom_filterer_and_the_pre_query() {
    prepare().await;
    let d = definition();
    let request = |search: &str| RemoteSelectRequest {
        search: search.into(),
        page: 1,
    };
    let values = |page: RemoteSelectPage| -> Vec<Value> {
        page.data.into_iter().map(|option| option.value).collect()
    };
    // The default filterer is the string filter: `act` contains-matches `active`.
    let contains = DistinctValues::new(&d)
        .select_paginate(Client::query(), &request("act"), "status", None)
        .await
        .unwrap();
    assert_eq!(values(contains), [json!("active")]);
    // The select filter compares for equality, so a part of a value finds nothing.
    let exact = DistinctValues::new(&d).filterer(AdvancedFilter::select());
    let partial = exact
        .select_paginate(Client::query(), &request("act"), "status", None)
        .await
        .unwrap();
    assert!(partial.data.is_empty());
    let whole = exact
        .select_paginate(Client::query(), &request("active"), "status", None)
        .await
        .unwrap();
    assert_eq!(values(whole), [json!("active")]);
    // The operator and the list of values come with the search text: `in|a,b`.
    let listed = DistinctValues::new(&d)
        .select_paginate(
            Client::query(),
            &request("in|active,paused"),
            "status",
            None,
        )
        .await
        .unwrap();
    assert_eq!(values(listed), [json!("active"), json!("paused")]);
    // PHP splits the text on the comma first and, with an array, reads `[operator, value]`: `act,pau` and
    // `in|active,paused` apply no filter there and return every value (checked against PHP 8.5). Here the comma
    // belongs to the filter: `in|a, b` is a list (the parts are trimmed) and `act,pau` is plain text.
    let spaced = DistinctValues::new(&d)
        .select_paginate(
            Client::query(),
            &request("in|active, paused"),
            "status",
            None,
        )
        .await
        .unwrap();
    assert_eq!(values(spaced), [json!("active"), json!("paused")]);
    let plain = DistinctValues::new(&d)
        .select_paginate(Client::query(), &request("act,pau"), "status", None)
        .await
        .unwrap();
    assert!(plain.data.is_empty());
    // `pre_query` narrows the values on the page endpoint too, so the null value is gone.
    let narrowed = DistinctValues::new(&d)
        .pre_query(|query| query.filter(Client::status.is_not_null()))
        .select_paginate(Client::query(), &request(""), "status", None)
        .await
        .unwrap();
    assert_eq!(
        values(narrowed),
        [json!("active"), json!("archived"), json!("paused")]
    );
    // `zzz|active` has no operator: it is text typed in the box, searched whole, so it finds nothing.
    let text = DistinctValues::new(&d)
        .select_paginate(Client::query(), &request("zzz|active"), "status", None)
        .await
        .unwrap();
    assert!(text.data.is_empty());
}

#[laravel::test(app = common::app)]
async fn the_dist_endpoint_validates_its_field_and_follows_the_configured_keys() {
    prepare().await;
    let d = definition();
    let distinct =
        DistinctValues::new(&d).pre_query(|query| query.filter(Client::status.is_not_null()));
    // An empty or null `_dist` is "not asked"; any other type is a 400.
    for request in [json!({"_dist": ""}), json!({"_dist": null})] {
        assert!(
            distinct
                .paginate(Client::query(), &request, None)
                .await
                .unwrap()
                .is_none()
        );
    }
    let error = distinct
        .paginate(Client::query(), &json!({"_dist": 7}), None)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Invalid distinct field.");
    assert_eq!(error.status(), 400);
    // The second page links back to the first.
    let first = distinct
        .paginate(Client::query(), &json!({"_dist": "status"}), Some(1))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.prev_cursor, None);
    let second = distinct
        .paginate(
            Client::query(),
            &json!({"_dist": "status", "_dcur": first.next_cursor.clone().unwrap()}),
            Some(1),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.data, [json!("archived")]);
    assert!(second.prev_cursor.is_some());
    // Other request keys and page size come from the configuration.
    let mut config = Config::default();
    config.distinct.request_keys.field = "field".into();
    config.distinct.request_keys.filter = "search".into();
    config.distinct.per_page = 1;
    let configured = DistinctValues::new(&d)
        .config(config)
        .pre_query(|query| query.filter(Client::status.is_not_null()));
    assert!(
        configured
            .paginate(Client::query(), &json!({"_dist": "status"}), None)
            .await
            .unwrap()
            .is_none()
    );
    let page = configured
        .paginate(
            Client::query(),
            &json!({"field": "status", "search": "ar"}),
            None,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(page.data, [json!("archived")]);
    // The configured page size of 1 applies when the caller gives none.
    let paged = configured
        .paginate(Client::query(), &json!({"field": "status"}), None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(paged.data, [json!("active")]);
    assert!(paged.next_cursor.is_some());
}

#[laravel::test(app = common::app)]
async fn distinct_values_follow_the_configured_value_alias() {
    prepare().await;
    let d = definition();
    let request = RemoteSelectRequest {
        search: String::new(),
        page: 1,
    };
    let labels = |page: RemoteSelectPage| -> Vec<Value> {
        page.data.into_iter().map(|option| option.label).collect()
    };
    // The alias renames the selected column; an empty `order_by` orders by it, as in PHP.
    let mut config = Config::default();
    config.distinct.value_alias = "picked".into();
    config.distinct.order_by = String::new();
    let aliased = DistinctValues::new(&d).config(config.clone());
    let page = aliased
        .select_paginate(Client::query(), &request, "status", None)
        .await
        .unwrap();
    assert_eq!(
        labels(page),
        [
            json!(null),
            json!("active"),
            json!("archived"),
            json!("paused")
        ]
    );
    // The cursor cannot order by a column with NULLs, so the cursor endpoint skips them.
    let cursor = DistinctValues::new(&d)
        .config(config.clone())
        .pre_query(|query| query.filter(Client::status.is_not_null()))
        .paginate(Client::query(), &json!({"_dist": "status"}), Some(2))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cursor.data, [json!("active"), json!("archived")]);
    // `order_by` may name the alias itself.
    config.distinct.order_by = "picked".into();
    let page = DistinctValues::new(&d)
        .config(config)
        .select_paginate(Client::query(), &request, "status", None)
        .await
        .unwrap();
    assert_eq!(labels(page).len(), 4);
    // An empty alias goes back to `value`.
    let mut config = Config::default();
    config.distinct.value_alias = String::new();
    let page = DistinctValues::new(&d)
        .config(config)
        .select_paginate(Client::query(), &request, "status", None)
        .await
        .unwrap();
    assert_eq!(labels(page).len(), 4);
}

#[laravel::test(app = common::app)]
async fn selectable_helpers_handle_empty_input_and_defaults() {
    prepare().await;
    assert!(selectable::to_select::<Client>(&[], Some("foo")).is_empty());
    assert!(selectable::to_select_single::<Client>(&[], None).is_empty());
    assert!(selectable::to_select_single::<Client>(&[], Some("foo")).is_empty());
    assert!(selectable::to_data_content::<Client>(&[]).is_empty());
    // A model that only implements `selector`: `selector_single` falls back to it and there is no content.
    struct Plain;
    impl Selectable for Plain {
        fn selector(&self, kind: Option<&str>) -> Value {
            json!({ "kind": kind })
        }
    }
    assert_eq!(
        selectable::to_select_single(&[Plain], Some("x")),
        [json!({"kind": "x"})]
    );
    assert!(selectable::to_data_content(&[Plain]).is_empty());
    // Empty page past the end, and zero reads as 1; the payload keeps the PHP keys.
    let past = selectable::to_select_paginate(Client::query().order_by(Client::id.asc()), 2, 9)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&past).unwrap(),
        json!({"data": [], "has_more": false, "per_page": 2, "current_page": 9})
    );
    let zero = selectable::to_select_paginate(Client::query().order_by(Client::id.asc()), 0, 0)
        .await
        .unwrap();
    assert_eq!(
        (zero.per_page, zero.current_page, zero.data.len()),
        (1, 1, 1)
    );
    assert!(zero.has_more);
}

impl HasQueryDefinition for Client {
    fn query_definition(definition: QueryDefinition<Self>) -> QueryDefinition<Self> {
        definition
            .field(Field::simple("name"))
            .field(Field::new("status").filter(AdvancedFilter::select()))
            .field(Field::aliased("label", "clients.code"))
            .addon("extra", [Field::new("code").sortable()])
    }
}

#[laravel::test(app = common::app)]
async fn the_model_declares_its_definition() {
    prepare().await;
    // `[$filters, $sorts] = Client::tableQueryDefinitionFilters('*')`
    let (filters, sorts) = Client::table_query_definition_filters("*").unwrap();
    assert_eq!(sorts.len(), 5, "name, label, code, created_at, updated_at");
    let clients = QueryBuilder::new(
        Client::query().order_by(Client::id.asc()),
        QueryBuilderRequest::from_query("filter[label]=in|south,north&sort=-label").unwrap(),
    )
    .allowed_filters(filters)
    .allowed_sorts(sorts)
    .get()
    .await
    .unwrap();
    assert_eq!(names_of(&clients), ["Sur Partes", "Norte Componentes"]);
    // The table comes from the model, not from a string.
    assert_eq!(Client::definition().table(), "clients");
    assert_eq!(
        Client::query_definition_internal_name("label").as_deref(),
        Some("clients.code")
    );
    assert_eq!(Client::query_definition_internal_name("nope"), None);
    assert!(Client::table_query_definition_filters("nope").is_err());
    let (filters, sorts) = Client::table_query_definition_filters(Addons::none()).unwrap();
    assert_eq!((filters.len(), sorts.len()), (3, 2));
}

#[laravel::test(app = common::app)]
async fn selectable_helpers_run_from_the_model_query() {
    prepare().await;
    // `Client::query()->toSelect()` and friends.
    let query = || Client::query().order_by(Client::id.asc()).limit(2);
    assert_eq!(
        query().to_select(None).await.unwrap(),
        [
            json!({"id": 1, "name": "Norte Componentes"}),
            json!({"id": 2, "name": "Sur Partes"})
        ]
    );
    assert_eq!(
        query().to_select(Some("foo")).await.unwrap()[1],
        json!({"value": "foo-Sur Partes"})
    );
    assert_eq!(
        query().to_select_single(Some("foo")).await.unwrap()[0],
        json!("single-foo-Norte Componentes")
    );
    assert_eq!(
        Value::Object(query().to_data_content().await.unwrap()),
        json!({"1": "Norte Componentes", "2": "Sur Partes"})
    );
    let page = Client::query()
        .order_by(Client::id.asc())
        .to_select_paginate(2, 3)
        .await
        .unwrap();
    assert_eq!(
        (page.current_page, page.has_more, page.data.len()),
        (3, false, 1)
    );
}

#[model]
pub struct Amount {
    pub id: i64,
}

/// A `DECIMAL` is listed as the database writes it, never in scientific notation, and what is
/// listed filters back to its row.
#[laravel::test(app = common::app)]
async fn distinct_decimals_are_written_in_plain_notation() {
    prepare().await;
    for sql in [
        "create table amounts (id bigint primary key, value decimal(30,10) not null, index (value))",
        "insert into amounts values (1, -0.0000001), (2, 0), (3, 0.0000000001), (4, 0.5), (5, 1000)",
    ] {
        db::connection("qbc")
            .unwrap()
            .query(AssertSqlSafe(sql.to_owned()))
            .unprepared()
            .await
            .unwrap();
    }
    let definition = QueryDefinition::<Amount>::new("amounts")
        .field(Field::new("value").filter(AdvancedFilter::number()));
    let expected = [
        "-0.0000001000",
        "0.0000000000",
        "0.0000000001",
        "0.5000000000",
        "1000.0000000000",
    ];
    let mut listed = vec![];
    let mut cursor = None;
    loop {
        let page = DistinctValues::new(&definition)
            .paginate(
                Amount::query(),
                &json!({ "_dist": "value", "_dcur": cursor }),
                Some(2),
            )
            .await
            .unwrap()
            .unwrap();
        listed.extend(page.data);
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(listed, expected.map(|value| json!(value)));
    for (id, value) in (1..).zip(&listed) {
        let found = AdvancedFilter::number()
            .apply(Amount::query(), value, "value")
            .unwrap()
            .get()
            .await
            .unwrap();
        let found: Vec<i64> = found.iter().map(|amount| amount.id).collect();
        assert_eq!(found, [id], "{value}");
    }
}
