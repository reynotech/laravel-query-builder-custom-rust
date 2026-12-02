use thiserror::Error;

/// Errors raised while turning a request into conditions.
///
/// Every variant but `Database` is a malformed request, answered as HTTP 400 (the PHP package
/// answers `InvalidArgumentException` as a 500; here a client payload never reaches that status).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum Error {
    /// A filter asked for with an operator its column does not have.
    #[error("Operator \"{operator}\" is not supported by {filter}.")]
    InvalidFilterOperator {
        /// The requested operator, after aliases.
        operator: String,
        /// The filter kind that rejected it.
        filter: &'static str,
    },
    /// A value the column cannot take: outside a select's allowed values, a range with one end, text where a number goes.
    #[error("{0}")]
    InvalidFilterValue(String),
    /// A malformed boolean expression, adapter input or application definition.
    #[error("{0}")]
    InvalidArgument(String),
    /// The database or the framework failed.
    #[error("{0}")]
    Database(String),
}

impl Error {
    pub(crate) fn value(reason: impl Into<String>) -> Self {
        Self::InvalidFilterValue(reason.into())
    }

    pub(crate) fn argument(reason: impl Into<String>) -> Self {
        Self::InvalidArgument(reason.into())
    }

    /// A database or framework failure while running a query.
    pub fn from_framework(error: impl std::fmt::Display) -> Self {
        Self::Database(error.to_string())
    }

    /// The HTTP status this error is answered with.
    pub const fn status(&self) -> u16 {
        match self {
            Self::Database(_) => 500,
            _ => 400,
        }
    }
}

/// A filter that failed validation.
pub type Result<T> = std::result::Result<T, Error>;

impl From<Error> for spatie_query_builder::Error {
    fn from(error: Error) -> Self {
        Self::Framework(laravel::Error::new(error.status(), error))
    }
}

impl From<php_dates::Error> for Error {
    fn from(error: php_dates::Error) -> Self {
        Self::InvalidArgument(error.to_string())
    }
}
