//! Port of `AdvancedFiltersMysqlTest`: string, number and date filters on MySQL.

mod common;
use common::*;
use laravel::db::{self, col, sqlx::AssertSqlSafe};
use query_builder_custom::AdvancedFilter;
use serde_json::json;

#[laravel::test(app = common::app)]
async fn string_filter_operators() {
    prepare().await;
    let f = AdvancedFilter::string();
    assert_eq!(filtered(&f, op("eq", "Bob"), "name").await, ["Bob"]);
    assert_eq!(
        filtered(&f, op("neq", "Bob"), "name").await,
        ["Alpha", "Alina", "Carl"]
    );
    assert_eq!(filtered(&f, op("con", "li"), "name").await, ["Alina"]);
    assert_eq!(
        filtered(&f, op("ncon", "li"), "name").await,
        ["Alpha", "Bob", "Carl"]
    );
    assert_eq!(
        filtered(&f, op("bw", "Al"), "name").await,
        ["Alpha", "Alina"]
    );
    assert_eq!(
        filtered(&f, op("ew", "a"), "name").await,
        ["Alpha", "Alina"]
    );
    assert_eq!(filtered(&f, op("nbw", "Al"), "name").await, ["Bob", "Carl"]);
    assert_eq!(filtered(&f, op("new", "a"), "name").await, ["Bob", "Carl"]);
    assert_eq!(
        filtered(&f, op("in", "Alpha,Bob"), "name").await,
        ["Alpha", "Bob"]
    );
    assert_eq!(
        filtered(&f, op("nin", "Alpha,Bob"), "name").await,
        ["Alina", "Carl"]
    );
    assert_eq!(filtered(&f, op("e", ""), "note").await, ["Alpha", "Alina"]);
    assert_eq!(
        filtered(&f, op("missing", ""), "note").await,
        ["Alpha", "Alina"]
    );
    assert_eq!(
        filtered(&f, op("null", ""), "note").await,
        ["Alpha", "Alina"]
    );
    assert_eq!(filtered(&f, op("ne", ""), "note").await, ["Bob", "Carl"]);
    assert_eq!(filtered(&f, op("nnull", ""), "note").await, ["Bob", "Carl"]);
    // JSON path columns.
    assert_eq!(
        filtered(&f, op("con", "Al"), "meta->label").await,
        ["Alpha", "Alina"]
    );
}

#[laravel::test(app = common::app)]
async fn string_filter_reads_the_request_string() {
    prepare().await;
    let f = AdvancedFilter::string();
    // `op|value` as a request string; the default operator is `con`.
    assert_eq!(filtered(&f, "in|Alpha,Bob", "name").await, ["Alpha", "Bob"]);
    assert_eq!(filtered(&f, "missing|", "note").await, ["Alpha", "Alina"]);
    assert_eq!(filtered(&f, "li", "name").await, ["Alina"]);
    // "A|B" typed in a box is text, not an operator called "A".
    assert_eq!(
        names(f.apply(items(), &"Al|pha".into(), "name").unwrap()).await,
        Vec::<String>::new()
    );
    // The value keeps any further delimiter: only the first one splits.
    assert_eq!(filtered(&f, "eq|Bob|x", "name").await, Vec::<String>::new());
}

#[laravel::test(app = common::app)]
async fn like_wildcards_in_the_value_match_only_themselves() {
    prepare().await;
    let f = AdvancedFilter::string();
    assert_eq!(
        names(f.apply(items(), &op("con", "100%"), "name").unwrap()).await,
        ["100% sure"]
    );
    assert_eq!(
        names(f.apply(items(), &op("con", "under_"), "name").unwrap()).await,
        ["under_score"]
    );
    assert_eq!(
        names(f.apply(items(), &op("bw", "100%"), "name").unwrap()).await,
        ["100% sure"]
    );
}

#[laravel::test(app = common::app)]
async fn an_empty_in_or_nin_list_is_rejected() {
    prepare().await;
    let f = AdvancedFilter::string();
    // `nin` of nothing kept every row: an empty list is now a 400 on both.
    for operator in ["in", "nin"] {
        let error = f.apply(items(), &op(operator, ""), "name").unwrap_err();
        assert_eq!(error.status(), 400, "{operator}: {error}");
    }
}

#[laravel::test(app = common::app)]
async fn number_filter_operators() {
    prepare().await;
    let f = AdvancedFilter::number();
    assert_eq!(filtered(&f, op("eq", "20"), "score").await, ["Bob"]);
    assert_eq!(
        filtered(&f, op("neq", "20"), "score").await,
        ["Alpha", "Alina", "Carl"]
    );
    assert_eq!(filtered(&f, op("lt", "15"), "score").await, ["Alpha"]);
    assert_eq!(
        filtered(&f, op("lte", "15"), "score").await,
        ["Alpha", "Alina"]
    );
    assert_eq!(filtered(&f, op("gt", "15"), "score").await, ["Bob", "Carl"]);
    assert_eq!(
        filtered(&f, op("gte", "20"), "score").await,
        ["Bob", "Carl"]
    );
    assert_eq!(
        filtered(&f, op("bw", "10,20"), "score").await,
        ["Alpha", "Alina", "Bob"]
    );
    assert_eq!(filtered(&f, op("bw", "15"), "score").await, ["Alina"]);
    assert_eq!(
        filtered(&f, op("in", "10.50,30"), "score").await,
        ["Alpha", "Carl"]
    );
    assert_eq!(
        filtered(&f, op("nin", "10.50,30"), "score").await,
        ["Alina", "Bob"]
    );
    // JSON paths compare as numbers: 7 < 20, though "7" > "20" as text.
    assert_eq!(
        filtered(&f, op("eq", "7"), "numbers->value").await,
        ["Alina"]
    );
    assert_eq!(
        filtered(&f, op("gt", "9"), "numbers->value").await,
        ["Bob", "Carl"]
    );
    assert_eq!(
        filtered(&f, op("bw", "6,21"), "numbers->value").await,
        ["Alina", "Bob"]
    );
}

#[laravel::test(app = common::app)]
async fn number_filter_rejects_text_with_a_400() {
    prepare().await;
    let f = AdvancedFilter::number();
    let error = f.apply(items(), &op("eq", "abc"), "score").unwrap_err();
    assert_eq!(error.status(), 400);
    assert!(f.apply(items(), &op("bw", "1,x"), "score").is_err());
    assert!(f.apply(items(), &op("in", "1,x"), "score").is_err());
}

#[laravel::test(app = common::app)]
async fn date_filter_operators() {
    prepare().await;
    let f = AdvancedFilter::date();
    let d = |operator: &str, value: &str| op(operator, value);
    assert_eq!(
        filtered(&f, d("eq", "10/02/2026"), "event_date").await,
        ["Alpha"]
    );
    assert_eq!(
        filtered(&f, d("neq", "10/02/2026"), "event_date").await,
        ["Alina", "Bob"]
    );
    assert_eq!(
        filtered(&f, d("lt", "12/02/2026"), "event_date").await,
        ["Alpha"]
    );
    assert_eq!(
        filtered(&f, d("lte", "12/02/2026"), "event_date").await,
        ["Alpha", "Alina"]
    );
    assert_eq!(
        filtered(&f, d("gt", "12/02/2026"), "event_date").await,
        ["Bob"]
    );
    assert_eq!(
        filtered(&f, d("gte", "12/02/2026"), "event_date").await,
        ["Alina", "Bob"]
    );
    assert_eq!(
        filtered(&f, d("bw", "10/02/2026,15/02/2026"), "event_date").await,
        ["Alpha", "Alina", "Bob"]
    );
    assert_eq!(
        filtered(&f, d("bw", "12/02/2026"), "event_date").await,
        ["Alina"]
    );
    assert_eq!(
        filtered(&f, d("in", "10/02/2026,15/02/2026"), "event_date").await,
        ["Alpha", "Bob"]
    );
    assert_eq!(
        filtered(&f, d("my", "02/2026"), "event_date").await,
        ["Alpha", "Alina", "Bob"]
    );
    assert_eq!(
        filtered(&f, d("myn", "02/2026"), "event_date").await,
        ["Alpha", "Alina", "Bob"]
    );
    assert_eq!(
        filtered(&f, d("bmy", "02/2026,02/2026"), "event_date").await,
        ["Alpha", "Alina", "Bob"]
    );
    assert_eq!(filtered(&f, d("null", ""), "event_date").await, ["Carl"]);
    assert_eq!(
        filtered(&f, d("nnull", ""), "event_date").await,
        ["Alpha", "Alina", "Bob"]
    );
    assert_eq!(filtered(&f, d("myn", "null"), "event_date").await, ["Carl"]);
    assert_eq!(
        filtered(&f, json!(["myn", [null]]), "event_date").await,
        ["Carl"]
    );
    // A blank value counts as not sent.
    assert_eq!(
        filtered(&f, json!(""), "event_date").await,
        ["Alpha", "Alina", "Bob", "Carl"]
    );
    assert_eq!(
        filtered(&AdvancedFilter::number(), json!(""), "score").await,
        ["Alpha", "Alina", "Bob", "Carl"]
    );
    // A value that is not a date in the filter format is a 400, not a filter left out.
    for value in [
        d("my", "2/2026"),
        d("bmy", "02/2026,2/2026"),
        d("eq", "31/02/2026"),
    ] {
        let error = f.apply(items(), &value, "event_date").unwrap_err();
        assert_eq!(error.status(), 400, "{value}: {error}");
    }
}

#[laravel::test(app = common::app)]
async fn custom_delimiter_and_separator() {
    prepare().await;
    let config = config_with(|c| {
        c.filters.delimiter = "::".into();
        c.filters.separator = ";".into();
    });
    let string = AdvancedFilter::string().config(config.clone());
    let number = AdvancedFilter::number().config(config);
    assert_eq!(
        filtered(&string, "in::Alpha;Bob", "name").await,
        ["Alpha", "Bob"]
    );
    assert_eq!(
        filtered(&number, "bw::10;20", "score").await,
        ["Alpha", "Alina", "Bob"]
    );
}

#[laravel::test(app = common::app)]
async fn operator_aliases_and_defaults_come_from_the_config() {
    prepare().await;
    let config = config_with(|c| {
        c.filters
            .operator_aliases
            .insert("Contains".into(), "con".into());
        c.filters.defaults.number = "gte".into();
    });
    let string = AdvancedFilter::string().config(config.clone());
    let number = AdvancedFilter::number().config(config);
    assert_eq!(filtered(&string, "contains|li", "name").await, ["Alina"]);
    assert_eq!(filtered(&number, "20", "score").await, ["Bob", "Carl"]);
}

/// What the README says of large integers on a JSON path: MySQL compares the text it reads with
/// the bound number in double precision. Text filters on the path compare exactly.
#[laravel::test(app = common::app)]
async fn a_large_integer_on_a_json_path_is_compared_in_double_precision() {
    prepare().await;
    for sql in [
        "create table big_documents (id bigint primary key, meta json not null)",
        r#"insert into big_documents values (1, '{"v": 9007199254740992}'), (2, '{"v": 9007199254740993}')"#,
    ] {
        db::connection("qbc")
            .unwrap()
            .query(AssertSqlSafe(sql.to_owned()))
            .unprepared()
            .await
            .unwrap();
    }
    let found = async |filter: AdvancedFilter, value: &str| {
        let query = db::table("big_documents").order_by(col("id").asc());
        let query = filter.apply(query, &json!(value), "meta->v").unwrap();
        query.pluck::<i64>("id").await.unwrap()
    };
    let number = AdvancedFilter::number;
    assert_eq!(found(number(), "eq|9007199254740993").await, [1, 2]);
    assert_eq!(found(number(), "gt|9007199254740992").await, [0_i64; 0]);
    for filter in [AdvancedFilter::string(), AdvancedFilter::select()] {
        assert_eq!(found(filter, "eq|9007199254740993").await, [2]);
    }
}
