use laravel::errors::Status;
use thiserror::Error;

/// Errors raised while turning a request into conditions and running them.
///
/// `InvalidFilterOperator`, `InvalidFilterValue` and `InvalidArgument` are malformed requests,
/// answered as HTTP 400. `Configuration` and `Database` are faults of the server, answered as 500
/// (the PHP package answers `InvalidArgumentException` as a 500 for both; here a client payload
/// never reaches that status).
///
/// Propagated with `?` into a `laravel::Result`, an error keeps [`status`](Self::status). For the
/// errors of the query builder itself, use [`http_error`].
#[derive(Debug, Clone, PartialEq, Eq, Error, Status)]
#[non_exhaustive]
pub enum Error {
    /// A filter asked for with an operator its column does not have.
    #[error("Operator \"{operator}\" is not supported by {filter}.")]
    #[status(400)]
    InvalidFilterOperator {
        /// The requested operator, after aliases.
        operator: String,
        /// The filter kind that rejected it.
        filter: &'static str,
    },
    /// A value the column cannot take: a date that is not one, outside a select's allowed values, a
    /// range with three ends, an empty list, text where a number goes, or more than the limits allow.
    #[error("{0}")]
    #[status(400)]
    InvalidFilterValue(String),
    /// A malformed boolean expression, adapter input or distinct request.
    #[error("{0}")]
    #[status(400)]
    InvalidArgument(String),
    /// The application is set up wrong: a default operator no filter has, a date pattern or time
    /// zone that does not exist, an unknown addon, an empty search column.
    #[error("{0}")]
    #[status(500)]
    Configuration(String),
    /// The database or the framework failed. The message may name tables and SQL: do not send it
    /// to a client.
    #[error("{0}")]
    #[status(500)]
    Database(String),
}

impl Error {
    pub(crate) fn value(reason: impl Into<String>) -> Self {
        Self::InvalidFilterValue(reason.into())
    }

    pub(crate) fn argument(reason: impl Into<String>) -> Self {
        Self::InvalidArgument(reason.into())
    }

    pub(crate) fn configuration(reason: impl Into<String>) -> Self {
        Self::Configuration(reason.into())
    }

    /// A database or framework failure while running a query.
    pub fn from_framework(error: impl std::fmt::Display) -> Self {
        Self::Database(error.to_string())
    }

    /// The HTTP status this error is answered with.
    pub const fn status(&self) -> u16 {
        match self {
            Self::Database(_) | Self::Configuration(_) => 500,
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
    /// `php-dates` only fails here on a pattern or a date setting of the application.
    fn from(error: php_dates::Error) -> Self {
        Self::Configuration(error.to_string())
    }
}

/// An error of the query builder as an application error with the right HTTP status.
///
/// `spatie_query_builder::Error` has no status of its own: propagated with `?` it becomes a 500,
/// even for a filter the client got wrong. Use this instead:
///
/// ```ignore
/// let clients = builder.get().await.map_err(query_builder_custom::http_error)?;
/// ```
///
/// - A filter's error keeps its status (400 for the request, 500 for the server).
/// - A name outside the allowlist, a malformed parameter or a bad page is a 400.
/// - A database failure stays a 500, whose message Laravel hides outside debug mode.
///
/// Never wrap every error as a 400: a 4xx response shows the message, and a database message
/// carries SQL and table names.
#[track_caller]
pub fn http_error(error: spatie_query_builder::Error) -> laravel::Error {
    use spatie_query_builder::Error as Query;
    let status = match &error {
        Query::Framework(_) => None,
        Query::NotAllowed { .. }
        | Query::ExpectedRequestObject
        | Query::MalformedParameter
        | Query::UnclosedParameter
        | Query::ParameterNestingTooDeep
        | Query::InvalidArrayIndex
        | Query::ArrayIndexTooLarge
        | Query::InvalidPagination
        | Query::ExpectedScalar
        | Query::ExpectedText
        | Query::InvalidDynamicOperator
        | Query::OrderedNullComparison => Some(400),
        _ => Some(500),
    };
    match (status, error) {
        (Some(status), error) => laravel::Error::new(status, error),
        // Already an application error: it keeps the status it was given.
        (None, Query::Framework(inner)) => inner,
        (None, error) => laravel::Error::new(500, error),
    }
}
