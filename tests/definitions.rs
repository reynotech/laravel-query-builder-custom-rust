//! Port of `HasQueryDefinitionTest`, `RemoteSelectTest`, the distinct values endpoint and
//! `SelectableCollectionTest`, on MySQL.

mod common;
use common::*;
use laravel::model::model;
use query_builder_custom::{
    Addons, AdvancedFilter, Config, DistinctValues, Error, Field, HasQueryDefinition,
    QueryDefinition, RemoteSelect, RemoteSelectRequest, Selectable, SelectableQuery, selectable,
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
        matches!(definition().build("nope").err(), Some(Error::InvalidArgument(m)) if m == "Unknown addon [nope].")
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
