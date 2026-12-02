//! Whatever a request carries, a filter answers with a condition or a 400: never a server error,
//! never a panic, and never "no condition" for anything but a blank value of a column that cannot
//! compare with it. No database is involved.
//!
//! `cargo +nightly fuzz run filter_value` (on macOS add `--sanitizer none`: the linker rejects the
//! framework's static registrations under AddressSanitizer).

#![no_main]

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use libfuzzer_sys::fuzz_target;
use query_builder_custom::{AdvancedFilter, Config, SpatieV2FilterConditions};
use serde_json::Value;
use std::sync::LazyLock;

static CONFIG: LazyLock<Config> = LazyLock::new(|| {
    let mut config = Config::default();
    config.filters.spatie_v2.enabled = true;
    config.today = Some(laravel::time::civil::date(2026, 3, 10));
    config
});

static FILTERS: LazyLock<Vec<AdvancedFilter>> = LazyLock::new(|| {
    [
        AdvancedFilter::string(),
        AdvancedFilter::number(),
        AdvancedFilter::select(),
        AdvancedFilter::select_values(["active", "paused"]),
        AdvancedFilter::date(),
        AdvancedFilter::date_time(),
    ]
    .into_iter()
    .map(|filter| filter.config(CONFIG.clone()))
    .collect()
});

/// The input as a query string value, as JSON, and inside each of the two encoded markers.
fn values(text: &str) -> Vec<Value> {
    let mut values = vec![Value::String(text.to_owned())];
    if let Ok(json) = serde_json::from_str::<Value>(text) {
        values.push(json);
    }
    for marker in [
        "__reynotech_spatie_v2_conditions__:",
        "__reynotech_boolean_filter_expression__:",
    ] {
        values.push(Value::String(format!(
            "{marker}{}",
            URL_SAFE_NO_PAD.encode(text)
        )));
    }
    values
}

/// An empty string, or `filter[field|op]` conditions that hold only flat empty strings.
fn is_blank(value: &Value) -> bool {
    value.as_str() == Some("")
        || SpatieV2FilterConditions::from_encoded(value).is_some_and(|conditions| {
            !conditions.all().is_empty()
                && conditions.all().iter().all(|condition| {
                    condition.operator.is_none() && condition.value.as_str() == Some("")
                })
        })
}

fuzz_target!(|text: &str| {
    for value in values(text) {
        for (index, filter) in FILTERS.iter().enumerate() {
            for property in ["column", "meta->value"] {
                match filter.condition(&value, property) {
                    Ok(Some(_)) => {}
                    // Not the string filter (0) nor the open select (2).
                    Ok(None) => assert!(![0, 2].contains(&index) && is_blank(&value), "{value}"),
                    Err(error) => assert_eq!(error.status(), 400, "{value}: {error}"),
                }
            }
        }
    }
});
