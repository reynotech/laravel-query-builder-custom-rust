//! Distinct values of an allowed filter, for selects and filter dropdowns.

use crate::{
    AdvancedFilter, Config, Error, Result,
    query_definition::QueryDefinition,
    remote_select::{RemoteOption, RemoteSelectPage, RemoteSelectRequest},
};
use laravel::{
    db::{Builder, col},
    model::Model,
};
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;

fn text(value: Option<String>) -> Value {
    value.map_or(Value::Null, Value::String)
}

/// A page of the cursor endpoint: `_dist`, `_fdist`, `_dcur`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DistinctCursorPage {
    /// The values.
    pub data: Vec<Value>,
    /// The cursor of the next page, if there is one.
    pub next_cursor: Option<String>,
    /// The cursor of the previous page, if there is one.
    pub prev_cursor: Option<String>,
}

type PreQuery<M> = Arc<dyn Fn(Builder<M>) -> Builder<M> + Send + Sync>;

/// `hasDistinctValues()`: the distinct values of one allowed filter of a definition.
///
/// The field is the public name of an allowed filter, never a column from the request: an
/// unknown name is a 400.
pub struct DistinctValues<'a, M> {
    definition: &'a QueryDefinition<M>,
    pre_query: Option<PreQuery<M>>,
    filterer: Option<AdvancedFilter>,
    config: Arc<Config>,
}

impl<'a, M: Model + 'static> DistinctValues<'a, M> {
    /// Values of the fields of `definition`, with the settings of the definition.
    pub fn new(definition: &'a QueryDefinition<M>) -> Self {
        Self {
            definition,
            pre_query: None,
            filterer: None,
            config: Arc::clone(definition.settings()),
        }
    }

    /// Use these settings instead of the definition's.
    pub fn config(mut self, config: impl Into<Arc<Config>>) -> Self {
        self.config = config.into();
        self
    }

    /// Constraints applied before the values are read (`preQuery`).
    pub fn pre_query(
        mut self,
        pre_query: impl Fn(Builder<M>) -> Builder<M> + Send + Sync + 'static,
    ) -> Self {
        self.pre_query = Some(Arc::new(pre_query));
        self
    }

    /// The filter that reads the search text (`filterer`); the string filter by default.
    pub fn filterer(mut self, filterer: AdvancedFilter) -> Self {
        self.filterer = Some(filterer);
        self
    }

    fn internal(&self, field: &str) -> Result<String> {
        if field.is_empty() {
            return Err(Error::argument("Invalid distinct field."));
        }
        self.definition
            .internal_name(field)?
            .ok_or_else(|| Error::argument("Invalid distinct field."))
    }

    /// `distinct.value_alias`, or `value` when it is empty.
    fn value_alias(&self) -> &str {
        match self.config.distinct.value_alias.as_str() {
            "" => "value",
            alias => alias,
        }
    }

    fn values(&self, query: Builder<M>, internal: &str, search: &str) -> Result<Builder> {
        let query = match &self.pre_query {
            Some(pre_query) => pre_query(query),
            None => query,
        };
        let alias = self.value_alias();
        let order_by = match self.config.distinct.order_by.as_str() {
            "" => alias,
            order_by => order_by,
        };
        let query = query
            .select_column(col(internal))
            .select([col(internal).alias(alias)])
            .distinct()
            .unordered()
            .order_by(col(order_by).asc());
        if search.is_empty() {
            return Ok(query);
        }
        let filterer = self
            .filterer
            .clone()
            .unwrap_or_else(|| self.config.distinct.default_filterer.filter());
        filterer.config(Arc::clone(&self.config)).apply(
            query,
            &Value::String(search.into()),
            internal,
        )
    }

    /// `distinctSelectPaginate($request, $field, $perPage)`: `{label, value}` options of one page,
    /// searched with `search`.
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] for an unknown field; the filter's 400s; the database error.
    pub async fn select_paginate(
        &self,
        query: Builder<M>,
        request: &RemoteSelectRequest,
        field: &str,
        per_page: Option<u64>,
    ) -> Result<RemoteSelectPage> {
        let internal = self.internal(field)?;
        let values = self.values(query, &internal, &request.search)?;
        let page = values
            .paginate::<Option<String>>(per_page.unwrap_or(self.config.distinct.per_page).max(1))
            .page(request.page)
            .await
            .map_err(Error::from_framework)?;
        Ok(RemoteSelectPage {
            data: page
                .items()
                .iter()
                .map(|row| RemoteOption {
                    label: text(row.clone()),
                    value: text(row.clone()),
                })
                .collect(),
            current_page: page.current_page(),
            has_more: page.has_more_pages(),
            per_page: page.per_page(),
        })
    }

    /// The `_dist` / `_fdist` / `_dcur` endpoint: `None` when the request names no `_dist` field,
    /// so the caller runs its normal listing.
    ///
    /// `request` is the request data as an object, `per_page` defaults to `distinct.per_page`.
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] for an unknown or malformed field; the filter's 400s; the
    /// database error.
    pub async fn paginate(
        &self,
        query: Builder<M>,
        request: &Value,
        per_page: Option<u64>,
    ) -> Result<Option<DistinctCursorPage>> {
        let keys = &self.config.distinct.request_keys;
        let field = match request.get(&keys.field) {
            None | Some(Value::Null) => return Ok(None),
            Some(Value::String(field)) if field.is_empty() => return Ok(None),
            Some(Value::String(field)) => field.clone(),
            Some(_) => return Err(Error::argument("Invalid distinct field.")),
        };
        let search = request
            .get(&keys.filter)
            .and_then(Value::as_str)
            .unwrap_or_default();
        let cursor = request
            .get(&keys.cursor)
            .and_then(Value::as_str)
            .map(str::to_owned);
        let internal = self.internal(&field)?;
        let values = self.values(query, &internal, search)?;
        let page = values
            .cursor_paginate::<Option<String>>(
                per_page.unwrap_or(self.config.distinct.per_page).max(1),
            )
            .cursor_name(&keys.cursor)
            .cursor(cursor)
            .await
            .map_err(Error::from_framework)?;
        Ok(Some(DistinctCursorPage {
            data: page.items().iter().map(|row| text(row.clone())).collect(),
            next_cursor: page.next_cursor(),
            prev_cursor: page.previous_cursor(),
        }))
    }
}
