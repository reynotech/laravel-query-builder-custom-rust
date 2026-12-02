//! A model column's type picks its filter: `DateCast` filters as whole days, `DateTimeCast` as date and
//! time, and a `Schemaless` column takes filters on the keys you allow, with dot notation.
//! Run with `cargo test --features casts,schemaless`.
#![cfg(all(feature = "casts", feature = "schemaless"))]

mod common;
use common::*;
use laravel::model::model;
use query_builder_custom::{
    AdvancedFilter, Field, QueryDefinition,
    casts::{DateCast, DateTimeCast},
    schemaless::Schemaless,
};
use spatie_query_builder::{QueryBuilder, QueryBuilderRequest};

query_builder_custom::casts::date_format!(pub Dashed, "d-m-Y");

#[model]
pub struct Invoice {
    pub id: i64,
    pub issued_at: DateCast,
    pub due: Option<DateCast<Dashed>>,
    pub paid_at: Option<DateTimeCast>,
    pub quantity: i64,
}

#[model]
pub struct Doc {
    pub id: i64,
    pub name: String,
    pub data: Option<Schemaless>,
}

fn invoices() -> QueryDefinition<Invoice> {
    QueryDefinition::<Invoice>::new("invoices")
        .field(Field::column(Invoice::issued_at).sortable())
        .field(Field::column(Invoice::due))
        .field(Field::column(Invoice::paid_at))
        .field(Field::column(Invoice::quantity))
}

fn docs() -> QueryDefinition<Doc> {
    QueryDefinition::<Doc>::new("docs")
        .field(Field::simple("name"))
        .fields(
            Field::schemaless(Doc::data)
                .path("department")
                .path("address.city")
                .path_with("address.zip", AdvancedFilter::number())
                .sortable_path("age"),
        )
}

async fn invoice_ids(query: &str) -> Result<Vec<i64>, String> {
    let built = invoices().build("").unwrap();
    QueryBuilder::new(
        Invoice::query().order_by(Invoice::id.asc()),
        QueryBuilderRequest::from_query(query).unwrap(),
    )
    .allowed_filters(built.filters)
    .allowed_sorts(built.sorts)
    .get()
    .await
    .map(|rows| rows.iter().map(|invoice| invoice.id).collect())
    .map_err(|error| error.to_string())
}

async fn doc_names(query: &str) -> Result<Vec<String>, String> {
    let built = docs().build("").unwrap();
    QueryBuilder::new(
        Doc::query().order_by(Doc::id.asc()),
        QueryBuilderRequest::from_query(query).unwrap(),
    )
    .allowed_filters(built.filters)
    .allowed_sorts(built.sorts)
    .get()
    .await
    .map(|rows| rows.into_iter().map(|doc| doc.name).collect())
    .map_err(|error| error.to_string())
}

#[laravel::test(app = common::app)]
async fn a_date_cast_filters_as_whole_days_and_a_date_time_cast_as_date_and_time() {
    prepare().await;
    // `DateCast`: one day, or from a day on, in the configured filter format (`d/m/Y`).
    assert_eq!(
        invoice_ids("filter[issued_at]=10/02/2026").await,
        Ok(vec![1])
    );
    assert_eq!(
        invoice_ids("filter[issued_at]=gte|01/03/2026").await,
        Ok(vec![3, 4])
    );
    // It is a date, not a time: text that is not a date in the filter format filters nothing, as it does in PHP.
    assert_eq!(
        invoice_ids("filter[issued_at]=10/02/2026 08:00 am").await,
        Ok(vec![1, 2, 3, 4])
    );
    // `DateTimeCast`: the whole timestamp, in `d/m/Y h:i a`.
    assert_eq!(
        invoice_ids("filter[paid_at]=10/02/2026 08:00 am").await,
        Ok(vec![1])
    );
    assert_eq!(
        invoice_ids("filter[paid_at]=gt|12/02/2026 09:00 am").await,
        Ok(vec![2, 4])
    );
    assert_eq!(
        invoice_ids("filter[paid_at]=10/02/2026").await,
        Ok(vec![1, 2, 3, 4])
    );
    // A number column filters as a number.
    assert_eq!(invoice_ids("filter[quantity]=gte|12").await, Ok(vec![2, 4]));
    // The field is not sortable until it says so.
    assert_eq!(invoice_ids("sort=-issued_at").await, Ok(vec![4, 3, 2, 1]));
    assert!(invoice_ids("sort=quantity").await.is_err());
}

#[laravel::test(app = common::app)]
async fn a_cast_with_its_own_format_reads_the_filter_in_that_format() {
    prepare().await;
    assert_eq!(invoice_ids("filter[due]=20-02-2026").await, Ok(vec![1]));
    assert_eq!(
        invoice_ids("filter[due]=gte|01-03-2026").await,
        Ok(vec![2, 4])
    );
    // The configured `d/m/Y` is not what this column shows, so it is not what it reads: it filters nothing.
    assert_eq!(
        invoice_ids("filter[due]=20/02/2026").await,
        Ok(vec![1, 2, 3, 4])
    );
}

#[laravel::test(app = common::app)]
async fn a_schemaless_column_filters_the_allowed_keys_with_dot_notation() {
    prepare().await;
    assert_eq!(
        doc_names("filter[data.department]=sales").await,
        Ok(vec!["Ana".into(), "Carla".into()])
    );
    // A nested key, with the same operators as any text field.
    assert_eq!(
        doc_names("filter[data.address.city]=eq|Matamoros").await,
        Ok(vec!["Beto".into()])
    );
    assert_eq!(
        doc_names("filter[data.address.city]=bw|Rey").await,
        Ok(vec!["Ana".into(), "Carla".into()])
    );
    // Another filter on a key: a number.
    assert_eq!(
        doc_names("filter[data.address.zip]=gte|88500").await,
        Ok(vec!["Ana".into(), "Carla".into()])
    );
    // It combines with the other fields, and sorts by a key.
    assert_eq!(
        doc_names("filter[name]=a&filter[data.department]=sales&sort=data.age").await,
        Ok(vec!["Carla".into(), "Ana".into()])
    );
    // A row without the document, or without the key, never matches `eq`.
    assert_eq!(
        doc_names("filter[data.department]=eq|nobody").await,
        Ok(vec![])
    );
}

#[laravel::test(app = common::app)]
async fn a_schemaless_key_that_was_not_allowed_is_a_400() {
    prepare().await;
    let error = doc_names("filter[data.secret]=x").await.unwrap_err();
    assert!(error.contains("data.secret"), "{error}");
    assert!(doc_names("filter[data]=x").await.is_err());
}
