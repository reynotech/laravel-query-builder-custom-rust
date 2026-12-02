//! Select-friendly payloads out of models: the `Selectable` trait and `SelectableCollection`.

use crate::Result;
use laravel::{db::Builder, model::Model};
use serde::Serialize;
use serde_json::{Map, Value};
use std::future::Future;

/// A model that knows how to appear in a select, a table or a data attribute.
///
/// PHP finds `selector`, `selectorFoo`, `selectorSingleFoo` and `content` by method name; here
/// the model matches the optional `kind` itself.
pub trait Selectable {
    /// The select item. `kind` is `None` for `selector()` and `Some("foo")` for `selectorFoo()`.
    fn selector(&self, kind: Option<&str>) -> Value;

    /// The single-value select item of `selectorSingle{Kind}()`; falls back to [`Self::selector`].
    fn selector_single(&self, kind: &str) -> Value {
        self.selector(Some(kind))
    }

    /// One `key => value` entry of the data content attribute (`content()`).
    fn content(&self) -> Option<(String, Value)> {
        None
    }
}

/// `toSelect($kind)`.
pub fn to_select<M: Selectable>(models: &[M], kind: Option<&str>) -> Vec<Value> {
    models.iter().map(|model| model.selector(kind)).collect()
}

/// `toSelectSingle($kind)`: without a kind it reads `selector()`, as the PHP package does.
pub fn to_select_single<M: Selectable>(models: &[M], kind: Option<&str>) -> Vec<Value> {
    models
        .iter()
        .map(|model| match kind {
            Some(kind) => model.selector_single(kind),
            None => model.selector(None),
        })
        .collect()
}

/// `toDataContentAttribute()`.
pub fn to_data_content<M: Selectable>(models: &[M]) -> Map<String, Value> {
    models.iter().filter_map(Selectable::content).collect()
}

/// The page `toSelectPaginate()` returns.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SelectPage {
    /// The select items.
    pub data: Vec<Value>,
    /// Another page follows.
    pub has_more: bool,
    /// Items per page.
    pub per_page: u64,
    /// One-based page number.
    pub current_page: u64,
}

/// `Model::query()->toSelectPaginate($perPage)` for an explicit page.
///
/// One query per page: no row is counted.
///
/// # Errors
/// The database error. A page size or page of zero is read as 1.
pub async fn to_select_paginate<M: Model + Selectable>(
    query: Builder<M>,
    per_page: u64,
    page: u64,
) -> Result<SelectPage> {
    let per_page = per_page.max(1);
    let paginator = query
        .simple_paginate(per_page)
        .page(page.max(1))
        .await
        .map_err(crate::Error::from_framework)?;
    Ok(SelectPage {
        data: to_select(paginator.items(), None),
        has_more: paginator.has_more_pages(),
        per_page: paginator.per_page(),
        current_page: paginator.current_page(),
    })
}

/// The PHP builder macros on a model query: `Client::query()->toSelect()`, `->toSelectSingle()`,
/// `->toDataContentAttribute()` and `->toSelectPaginate()`. Implemented for every `Builder<M>` whose model is
/// [`Selectable`].
pub trait SelectableQuery<M: Model + Selectable>: Sized {
    /// `->toSelect($kind)`.
    fn to_select(self, kind: Option<&str>) -> impl Future<Output = Result<Vec<Value>>> + Send;

    /// `->toSelectSingle($kind)`.
    fn to_select_single(
        self,
        kind: Option<&str>,
    ) -> impl Future<Output = Result<Vec<Value>>> + Send;

    /// `->toDataContentAttribute()`.
    fn to_data_content(self) -> impl Future<Output = Result<Map<String, Value>>> + Send;

    /// `->toSelectPaginate($perPage)` for an explicit page.
    fn to_select_paginate(
        self,
        per_page: u64,
        page: u64,
    ) -> impl Future<Output = Result<SelectPage>> + Send;
}

impl<M: Model + Selectable> SelectableQuery<M> for Builder<M> {
    async fn to_select(self, kind: Option<&str>) -> Result<Vec<Value>> {
        Ok(to_select(
            &self.get().await.map_err(crate::Error::from_framework)?,
            kind,
        ))
    }

    async fn to_select_single(self, kind: Option<&str>) -> Result<Vec<Value>> {
        Ok(to_select_single(
            &self.get().await.map_err(crate::Error::from_framework)?,
            kind,
        ))
    }

    async fn to_data_content(self) -> Result<Map<String, Value>> {
        Ok(to_data_content(
            &self.get().await.map_err(crate::Error::from_framework)?,
        ))
    }

    async fn to_select_paginate(self, per_page: u64, page: u64) -> Result<SelectPage> {
        self::to_select_paginate(self, per_page, page).await
    }
}
