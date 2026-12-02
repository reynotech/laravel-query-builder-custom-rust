//! Builds the payload remote async selects consume, without owning routes.
//! Columns are supplied by application code, never read from the request.

use crate::{Error, Result, filters::like_pattern, selectable::Selectable};
use laravel::{
    db::{self, Builder, col},
    model::Model,
};
use serde::Serialize;
use serde_json::Value;

/// The only request values the helper reads: `search` and `page`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteSelectRequest {
    /// Trimmed search text, empty when absent.
    pub search: String,
    /// One-based page, 1 when absent or not numeric.
    pub page: u64,
}

impl RemoteSelectRequest {
    /// Read `search` and `page` out of request data (an object).
    pub fn from_value(data: &Value) -> Self {
        let search = match data.get("search") {
            Some(Value::String(text)) => text.trim().to_owned(),
            Some(Value::Number(number)) => number.to_string(),
            _ => String::new(),
        };
        let page = match data.get("page") {
            Some(Value::Number(number)) => number.as_f64().map(|page| page as i64),
            Some(Value::String(text)) => text.trim().parse::<f64>().ok().map(|page| page as i64),
            _ => None,
        };
        Self {
            search,
            page: page.map_or(1, |page| u64::try_from(page.max(1)).unwrap_or(1)),
        }
    }

    /// Read them from a query string.
    ///
    /// # Errors
    /// The spatie request errors for malformed brackets.
    pub fn from_query(query: &str) -> Result<Self> {
        let request = spatie_query_builder::QueryBuilderRequest::from_query(query)
            .map_err(|error| Error::InvalidArgument(error.to_string()))?;
        Ok(Self::from_value(&Value::Object(request.data().clone())))
    }
}

/// One `{label, value}` option.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RemoteOption {
    /// What the select shows.
    pub label: Value,
    /// What the select sends back.
    pub value: Value,
}

/// `{data, current_page, has_more, per_page}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RemoteSelectPage {
    /// The options of this page.
    pub data: Vec<RemoteOption>,
    /// One-based page number.
    pub current_page: u64,
    /// Another page follows.
    pub has_more: bool,
    /// Options per page.
    pub per_page: u64,
}

/// Which columns of the model, and how its items are read.
#[derive(Debug, Clone)]
pub struct RemoteSelect<'a> {
    search_columns: &'a [&'a str],
    per_page: u64,
    label_column: &'a str,
    value_column: &'a str,
    selector: Option<Option<&'a str>>,
}

impl<'a> RemoteSelect<'a> {
    /// Search these columns; label `name`, value `id`, 50 per page.
    pub const fn new(search_columns: &'a [&'a str]) -> Self {
        Self {
            search_columns,
            per_page: 50,
            label_column: "name",
            value_column: "id",
            selector: None,
        }
    }

    /// Options per page.
    pub const fn per_page(mut self, per_page: u64) -> Self {
        self.per_page = per_page;
        self
    }

    /// The label and value keys (columns, or selector keys with [`Self::selector`]).
    pub const fn label_value(mut self, label_column: &'a str, value_column: &'a str) -> Self {
        self.label_column = label_column;
        self.value_column = value_column;
        self
    }

    /// Read labels and values from the model's [`Selectable`] output: `None` for `selector()`,
    /// `Some("remote")` for `selectorRemote()`. Only [`Self::paginate_selectable`] uses it.
    pub const fn selector(mut self, kind: Option<&'a str>) -> Self {
        self.selector = Some(kind);
        self
    }

    /// Search, paginate and map a model query; each model is read as its serialized form.
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] for an empty search column; the database error.
    pub async fn paginate<M: Model + Serialize>(
        &self,
        query: Builder<M>,
        request: &RemoteSelectRequest,
    ) -> Result<RemoteSelectPage> {
        self.run(query, request, |model| {
            serde_json::to_value(model).unwrap_or(Value::Null)
        })
        .await
    }

    /// As [`Self::paginate`], reading each item from [`Selectable`] (see [`Self::selector`]).
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] for an empty search column; the database error.
    pub async fn paginate_selectable<M: Model + Selectable>(
        &self,
        query: Builder<M>,
        request: &RemoteSelectRequest,
    ) -> Result<RemoteSelectPage> {
        let kind = self.selector.flatten();
        self.run(query, request, move |model| model.selector(kind))
            .await
    }

    async fn run<M: Model>(
        &self,
        query: Builder<M>,
        request: &RemoteSelectRequest,
        read: impl Fn(&M) -> Value,
    ) -> Result<RemoteSelectPage> {
        if self.search_columns.iter().any(|column| column.is_empty()) {
            return Err(Error::argument(
                "Remote select search columns must be non-empty strings.",
            ));
        }
        let query = if request.search.is_empty() || self.search_columns.is_empty() {
            query
        } else {
            let pattern = like_pattern(&request.search, "%", "%");
            query.filter(db::any(
                self.search_columns
                    .iter()
                    .map(|column| col(column).like(pattern.clone())),
            ))
        };
        let paginator = query
            .paginate(self.per_page.max(1))
            .page(request.page)
            .await
            .map_err(Error::from_framework)?;
        Ok(RemoteSelectPage {
            data: paginator
                .items()
                .iter()
                .map(|model| {
                    let item = read(model);
                    RemoteOption {
                        label: data_get(&item, self.label_column),
                        value: data_get(&item, self.value_column),
                    }
                })
                .collect(),
            current_page: paginator.current_page(),
            has_more: paginator.has_more_pages(),
            per_page: paginator.per_page(),
        })
    }
}

/// `data_get`: a dotted path into a JSON value; null when missing.
pub(crate) fn data_get(item: &Value, path: &str) -> Value {
    path.split('.')
        .try_fold(item, |value, key| match value {
            Value::Object(map) => map.get(key),
            Value::Array(list) => key.parse::<usize>().ok().and_then(|index| list.get(index)),
            _ => None,
        })
        .cloned()
        .unwrap_or(Value::Null)
}
