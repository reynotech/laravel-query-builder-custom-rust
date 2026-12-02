//! The package registers its `Config` and `DistinctConfig` sections with spatie-laravel-package-tools.

use laravel::testing::prelude::*;
use query_builder_custom::{Config, DistinctConfig, service_provider};

fn app(vars: &[(&str, &str)]) -> Application {
    let mut builder = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(service_provider());
        });
    for (key, value) in vars {
        builder = builder.with_env(*key, *value);
    }
    builder.create()
}

#[test]
fn the_defaults_match_the_php_package() {
    let app = app(&[]);
    let config = app.config().section::<Config>().clone();
    assert_eq!(config.filters.delimiter, "|");
    assert_eq!(config.filters.separator, ",");
    assert_eq!(config.filters.defaults.string, "con");
    assert!(!config.filters.spatie_v2.enabled);
    assert_eq!(config.filters.boolean_expressions.max_depth, 4);
    assert_eq!(
        app.config().section::<DistinctConfig>().request_keys.field,
        "_dist"
    );
    assert_eq!(config.app.timezone, "UTC");
    assert_eq!(config.dates.date, None);
    assert!(config.has_query_definition.addons.contains_key("dates"));
}

#[test]
fn the_environment_sets_the_defaults() {
    let app = app(&[
        ("QUERY_BUILDER_CUSTOM_FILTER_DELIMITER", "::"),
        ("QUERY_BUILDER_CUSTOM_FILTER_SEPARATOR", ";"),
        ("QUERY_BUILDER_CUSTOM_DEFAULT_NUMBER_OPERATOR", "gte"),
        ("QUERY_BUILDER_CUSTOM_SPATIE_V2_ENABLED", "true"),
        ("QUERY_BUILDER_CUSTOM_EXPRESSION_MAX_DEPTH", "2"),
        (
            "QUERY_BUILDER_CUSTOM_EXPRESSION_TIMEZONE",
            "America/Matamoros",
        ),
        ("QUERY_BUILDER_CUSTOM_DATE_FORMAT", "m/d/Y"),
        ("QUERY_BUILDER_CUSTOM_DATE_FILTER_FORMAT", "Y-m-d"),
        ("QUERY_BUILDER_CUSTOM_APP_DATE_FORMAT_SOLO", "j/n/Y"),
        ("QUERY_BUILDER_CUSTOM_DISTINCT_PER_PAGE", "25"),
        ("QUERY_BUILDER_CUSTOM_DISTINCT_CURSOR_KEY", "_cursor"),
    ]);
    let config = app.config().section::<Config>().clone();
    assert_eq!(config.filters.delimiter, "::");
    assert_eq!(config.filters.separator, ";");
    assert_eq!(config.filters.defaults.number, "gte");
    assert!(config.filters.spatie_v2.enabled);
    assert_eq!(config.filters.boolean_expressions.max_depth, 2);
    assert_eq!(
        config.filters.boolean_expressions.timezone.as_deref(),
        Some("America/Matamoros")
    );
    assert_eq!(config.dates.date.as_deref(), Some("m/d/Y"));
    assert_eq!(config.dates.filter.date.as_deref(), Some("Y-m-d"));
    assert_eq!(config.dates.date_format_solo.as_deref(), Some("j/n/Y"));
    let distinct = app.config().section::<DistinctConfig>().clone();
    assert_eq!(distinct.per_page, 25);
    assert_eq!(distinct.request_keys.cursor, "_cursor");
    // What the environment leaves out keeps its default.
    assert_eq!(config.filters.defaults.string, "con");
    assert_eq!(distinct.request_keys.field, "_dist");
}

#[test]
fn the_application_overrides_the_environment() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("QUERY_BUILDER_CUSTOM_FILTER_DELIMITER", "::")
        .with_providers(|providers| {
            providers.add(service_provider());
        })
        .with_config(|config, _| {
            let section = config.section_mut::<Config>();
            section.filters.delimiter = "~".into();
            section
                .filters
                .operator_aliases
                .insert("contains".into(), "con".into());
        })
        .create();
    let config = app.config().section::<Config>().clone();
    assert_eq!(config.filters.delimiter, "~");
    assert_eq!(config.filters.operator_aliases["contains"], "con");
}

fn with_separator() -> Application {
    app(&[("QUERY_BUILDER_CUSTOM_FILTER_SEPARATOR", ";")])
}

#[laravel::test(app = with_separator)]
async fn from_app_reads_the_registered_section() {
    assert_eq!(Config::from_app().filters.separator, ";");
}

#[test]
fn the_distinct_section_is_overridden_on_its_own() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("QUERY_BUILDER_CUSTOM_DISTINCT_PER_PAGE", "25")
        .with_providers(|providers| {
            providers.add(service_provider());
        })
        .with_config(|config, _| config.section_mut::<DistinctConfig>().per_page = 10)
        .create();
    assert_eq!(app.config().section::<DistinctConfig>().per_page, 10);
    assert_eq!(app.config().section::<Config>().filters.delimiter, "|");
}
