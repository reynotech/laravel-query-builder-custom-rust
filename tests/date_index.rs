//! Port of `DateFilterIndexMysqlTest`: the bounds on the bare column read the rows
//! `DATE(column)` read, and an index on the column can be used.

mod common;
use common::*;
use laravel::db::{self, col};
use query_builder_custom::AdvancedFilter;

fn filter() -> AdvancedFilter {
    // Fixed "today" (2026-01-01), formats as the PHP test's `new DateFilter('Y-m-d', 'Y-m')`.
    AdvancedFilter::date_with(Some("Y-m-d"), Some("Y-m"))
        .config(config_with(|c| c.today = Some(today(2026, 1, 1))))
}

fn moments() -> db::Builder<()> {
    db::table("moments").order_by(col("id").asc())
}

/// `(operator, value, old SQL with :col, literal bindings)`
fn cases() -> Vec<(String, String, String, Vec<String>)> {
    let mut cases = vec![];
    let mut add = |operator: &str, value: &str, sql: &str, bindings: &[&str]| {
        cases.push((
            operator.into(),
            value.into(),
            sql.into(),
            bindings.iter().map(|b| (*b).into()).collect(),
        ));
    };
    for day in ["2024-02-29", "2026-01-01", "2030-01-01"] {
        add("eq", day, "DATE(:col) = ?", &[day]);
    }
    for (sql, operator) in [
        ("<>", "neq"),
        ("<", "lt"),
        ("<=", "lte"),
        (">", "gt"),
        (">=", "gte"),
    ] {
        for day in ["2024-02-29", "2026-01-01"] {
            add(operator, day, &format!("DATE(:col) {sql} ?"), &[day]);
        }
    }
    for (from, to) in [
        ("2024-02-29", "2024-03-01"),
        ("2025-12-31", "2026-01-01"),
        ("2026-01-01", "2025-12-31"),
    ] {
        add(
            "bw",
            &format!("{from},{to}"),
            "DATE(:col) BETWEEN ? AND ?",
            &[from, to],
        );
    }
    add(
        "bw",
        "2024-02-29",
        "DATE(:col) BETWEEN ? AND ?",
        &["2024-02-29", "2024-02-29"],
    );
    add(
        "in",
        "2024-02-28,2026-01-01",
        "DATE(:col) IN (?, ?)",
        &["2024-02-28", "2026-01-01"],
    );
    for (month, m, y) in [
        ("2024-02", "2", "2024"),
        ("2025-12", "12", "2025"),
        ("2026-01", "1", "2026"),
    ] {
        add("my", month, "MONTH(:col) = ? AND YEAR(:col) = ?", &[m, y]);
    }
    for (from, to, a, b) in [
        ("2024-02", "2024-03", "202402", "202403"),
        ("2025-12", "2026-01", "202512", "202601"),
        ("2026-01", "2025-12", "202601", "202512"),
    ] {
        add(
            "bmy",
            &format!("{from},{to}"),
            "(YEAR(:col) * 100 + MONTH(:col)) BETWEEN ? AND ?",
            &[a, b],
        );
    }
    for (preset, from, to) in [
        ("today", "2026-01-01", "2026-01-01"),
        ("yesterday", "2025-12-31", "2025-12-31"),
        ("last_7_days", "2025-12-26", "2026-01-01"),
        ("this_month", "2026-01-01", "2026-01-31"),
        ("last_month", "2025-12-01", "2025-12-31"),
        ("last_year", "2025-01-01", "2025-12-31"),
        ("this_year", "2026-01-01", "2026-12-31"),
        ("last_30_days", "2025-12-03", "2026-01-01"),
        ("this_week", "2025-12-29", "2026-01-04"),
        ("last_week", "2025-12-22", "2025-12-28"),
    ] {
        add(
            "relative",
            preset,
            "DATE(:col) BETWEEN ? AND ?",
            &[from, to],
        );
    }
    cases
}

#[laravel::test(app = common::app)]
async fn reads_the_rows_the_wrapped_column_read() {
    prepare().await;
    for (operator, value, old_sql, bindings) in cases() {
        for column in ["day", "at", "ts"] {
            let mut sql = old_sql.replace(":col", &format!("`{column}`"));
            for binding in &bindings {
                sql = sql.replacen('?', &format!("'{binding}'"), 1);
            }
            let expected = ids_of(format!("SELECT id FROM moments WHERE {sql} ORDER BY id")).await;
            let query = filter()
                .apply(moments(), &op(&operator, &value), column)
                .unwrap();
            assert_eq!(ids(query).await, expected, "{operator} {value} on {column}");
        }
    }
}

#[laravel::test(app = common::app)]
async fn the_index_on_the_column_can_be_used() {
    prepare().await;
    for (operator, value) in [
        ("eq", "2024-02-29"),
        ("lte", "2024-02-29"),
        ("bw", "2024-02-29,2024-03-01"),
        ("my", "2024-02"),
        ("relative", "this_month"),
    ] {
        for (column, index) in [("day", "day_index"), ("at", "at_index"), ("ts", "ts_index")] {
            let query = filter()
                .apply(moments(), &op(operator, value), column)
                .unwrap();
            let keys = possible_keys(query).await.unwrap_or_default();
            assert!(
                keys.contains(index),
                "{operator} {value} on {column}: {keys:?}"
            );
        }
    }
    let wrapped =
        ids_of("SELECT id FROM moments WHERE DATE(`at`) = '2024-02-29' ORDER BY id".into()).await;
    assert_eq!(wrapped, [2, 3, 4]);
}

#[laravel::test(app = common::app)]
async fn with_time_the_moment_is_compared_as_it_is() {
    prepare().await;
    let filter = AdvancedFilter::date_time_with(Some("Y-m-d H:i:s"), None)
        .config(config_with(|c| c.today = Some(today(2026, 1, 1))));
    let ids_for = |operator: &'static str, value: &'static str| {
        let query = filter.apply(moments(), &op(operator, value), "at").unwrap();
        async move { ids(query).await }
    };
    assert_eq!(ids_for("eq", "2024-02-29 12:00:00").await, [3]);
    assert_eq!(ids_for("lt", "2024-02-29 12:00:00").await, [1, 2]);
    assert_eq!(
        ids_for("bw", "2024-02-29 12:00:00,2024-03-01 00:00:00").await,
        [3, 4, 5]
    );
    assert_eq!(
        ids_for("in", "2024-02-29 00:00:00,2024-02-29 12:00:00").await,
        [2, 3]
    );
    assert_eq!(ids_for("relative", "last_7_days").await, [6, 7]);
}

/// Weeks run from Monday to Sunday: on a Sunday the week still started the Monday before, and on a Monday it starts
/// that day. The expected days are what Python's `datetime` gives.
#[laravel::test(app = common::app)]
async fn weeks_run_from_monday_to_sunday() {
    prepare().await;
    for (today_is, this_week, last_week) in [
        (
            (2026, 1, 1),
            ("2025-12-29", "2026-01-04"),
            ("2025-12-22", "2025-12-28"),
        ), // a Thursday
        (
            (2026, 1, 4),
            ("2025-12-29", "2026-01-04"),
            ("2025-12-22", "2025-12-28"),
        ), // a Sunday
        (
            (2026, 1, 5),
            ("2026-01-05", "2026-01-11"),
            ("2025-12-29", "2026-01-04"),
        ), // a Monday
        (
            (2024, 3, 1),
            ("2024-02-26", "2024-03-03"),
            ("2024-02-19", "2024-02-25"),
        ), // across a leap February
    ] {
        let filter =
            AdvancedFilter::date_with(Some("Y-m-d"), Some("Y-m")).config(config_with(|c| {
                c.today = Some(today(today_is.0, today_is.1, today_is.2))
            }));
        for (preset, (from, to)) in [("this_week", this_week), ("last_week", last_week)] {
            let expected = ids_of(format!(
                "SELECT id FROM moments WHERE DATE(`day`) BETWEEN '{from}' AND '{to}' ORDER BY id"
            ))
            .await;
            let query = filter
                .apply(moments(), &op("relative", preset), "day")
                .unwrap();
            assert_eq!(ids(query).await, expected, "{preset} on {today_is:?}");
        }
    }
}
