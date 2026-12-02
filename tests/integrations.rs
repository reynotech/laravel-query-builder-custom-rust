//! The optional features that re-export the sister crates: `casts` and `schemaless`.
//! Run them with `cargo test --features casts,schemaless`.

#[cfg(feature = "casts")]
mod casts {
    use laravel::testing::prelude::*;
    use query_builder_custom::{casts::DateCast, service_provider};
    use serde_json::json;

    fn app() -> Application {
        Application::configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_env("QUERY_BUILDER_CUSTOM_DATE_VALUE_FORMAT", "Y.m.d")
            .with_providers(|providers| {
                providers.add(service_provider());
            })
            .create()
    }

    /// The casts keep their patterns in one process-wide setting, so this binary holds only one test.
    #[laravel::test(app = app)]
    async fn the_provider_gives_the_casts_the_date_settings_of_the_package() {
        // Out of the box a cast shows `d/m/y` (`05/03/26`); the provider configured `Y.m.d` from the environment.
        let cast: DateCast = serde_json::from_value(json!("2026-03-05")).unwrap();
        assert_eq!(serde_json::to_value(cast).unwrap(), json!("2026.03.05"));
    }
}

#[cfg(feature = "schemaless")]
mod schemaless {
    use query_builder_custom::schemaless::Schemaless;
    use serde_json::json;

    #[test]
    fn the_schemaless_attributes_are_reachable_from_the_package() {
        let mut data = Schemaless::new();
        data.set("printer.paper.size", "A4")
            .set("printer.copies", 2);
        assert_eq!(data.get("printer.paper"), Some(json!({"size": "A4"})));
        assert_eq!(data.get_as::<u8>("printer.copies").unwrap(), Some(2));
    }
}
