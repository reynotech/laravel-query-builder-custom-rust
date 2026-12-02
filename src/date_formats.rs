//! The date format contract, resolved against the package [`Config`].
//!
//! The logic lives in the framework-free [`php_dates`] crate; these functions read the `dates` section
//! of a [`Config`] and report failures as the package [`Error`](crate::Error).

use crate::{Config, Result};
use serde_json::Value;

pub use php_dates::formats::{Kind, Purpose};

/// The pattern for a kind and purpose: `dates.<purpose>.<kind>`, then `dates.<kind>`, then the legacy
/// `dates.date_format_solo` / `dates.date_format`, then `fallback` or the built-in default.
///
/// # Errors
/// [`crate::Error::InvalidArgument`] for an empty pattern.
pub fn format(
    config: &Config,
    kind: Kind,
    purpose: Purpose,
    fallback: Option<&str>,
) -> Result<String> {
    Ok(php_dates::formats::format(
        &config.dates,
        kind,
        purpose,
        fallback,
    )?)
}

/// The shared contract for the frontend: pass the JSON to `configureUtilsDates()`.
///
/// # Errors
/// [`crate::Error::InvalidArgument`] for a pattern Day.js cannot express.
pub fn frontend_config(config: &Config) -> Result<Value> {
    Ok(php_dates::formats::frontend_config(&config.dates)?)
}

/// Translate a PHP pattern to Day.js tokens.
///
/// # Errors
/// Rejects tokens Day.js cannot express instead of generating an incompatible format.
pub fn to_dayjs(pattern: &str) -> Result<String> {
    Ok(php_dates::formats::to_dayjs(pattern)?)
}
