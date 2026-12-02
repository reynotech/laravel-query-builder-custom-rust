//! Distinct values of an allowed filter, for selects and filter dropdowns.

use crate::{
    AdvancedFilter, Config, Error, Result,
    filters::{StatementMark, statement_mark},
    query_definition::{Addons, QueryDefinition},
    remote_select::{RemoteOption, RemoteSelectPage, RemoteSelectRequest},
};
use base64::{
    Engine,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
};
use laravel::{
    db::{AnyRow, Builder, Decode, col},
    model::Model,
    numeric::Decimal,
    time::civil::{Date, DateTime, Time},
};
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;

/// A column value of any type, as the JSON a select reads.
///
/// Integers and floats are numbers; a boolean column is `0` or `1` on SQLite (as PDO returns it)
/// and `true` or `false` where the database has a boolean type. Text, dates (`Y-m-d`), times and
/// date-times (`Y-m-d H:i:s`) are strings, and so is a decimal with a fraction, to keep every
/// digit. Only SQLite is exercised by the tests that run without a server.
struct Scalar(Value);

impl Decode for Scalar {
    fn decode(row: &AnyRow, index: usize) -> laravel::Result<Self> {
        // The row does not tell its column type through a driver-neutral API, so each type is
        // tried; a driver refuses the ones its column cannot be. Text comes first: SQLite would
        // read a text column of digits as a number, and a decimal before an integer, which would
        // read `10.00` as `10`.
        if let Ok(text) = String::decode(row, index) {
            return Ok(Self(text.into()));
        }
        if let Ok(float) = f64::decode(row, index) {
            return Ok(Self(float.into()));
        }
        if let Ok(decimal) = Decimal::decode(row, index) {
            // `to_string` writes a small one as `-1.000E-7`.
            return Ok(Self(number(decimal.to_plain_string())));
        }
        if let Ok(flag) = bool::decode(row, index) {
            return Ok(Self(flag.into()));
        }
        if let Ok(integer) = i64::decode(row, index) {
            return Ok(Self(integer.into()));
        }
        if let Ok(moment) = DateTime::decode(row, index) {
            return Ok(Self(
                moment.strftime("%Y-%m-%d %H:%M:%S%.f").to_string().into(),
            ));
        }
        if let Ok(date) = Date::decode(row, index) {
            return Ok(Self(date.to_string().into()));
        }
        if let Ok(time) = Time::decode(row, index) {
            return Ok(Self(time.to_string().into()));
        }
        if let Ok(json) = Value::decode(row, index) {
            return Ok(Self(json));
        }
        let bytes = Vec::<u8>::decode(row, index)?;
        Ok(Self(String::from_utf8(bytes)?.into()))
    }
}

/// A whole decimal that fits is a number; any other stays the text the database wrote.
fn number(decimal: String) -> Value {
    if let Ok(integer) = decimal.parse::<i64>() {
        integer.into()
    } else if let Ok(integer) = decimal.parse::<u64>() {
        integer.into()
    } else {
        decimal.into()
    }
}

fn json(value: Option<&Scalar>) -> Value {
    value.map_or(Value::Null, |scalar| scalar.0.clone())
}

/// A page of the cursor endpoint: `_dist`, `_fdist`, `_dcur`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DistinctCursorPage {
    /// The values, without NULL.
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
///
/// What a request may list is what you say here, as for [`QueryDefinition::build`]: the
/// definition's own fields, plus the addons given to [`addons`](Self::addons) (none by default).
/// A callback filter's values are listed only with
/// [`Field::distinct_values`](crate::Field::distinct_values). Distinct adds no constraint of its
/// own: a tenant or visibility rule belongs in the query you pass, or in
/// [`pre_query`](Self::pre_query).
pub struct DistinctValues<'a, M> {
    definition: &'a QueryDefinition<M>,
    addons: Addons,
    pre_query: Option<PreQuery<M>>,
    filterer: Option<AdvancedFilter>,
    config: Arc<Config>,
}

impl<'a, M: Model + 'static> DistinctValues<'a, M> {
    /// Values of the fields of `definition`, with the settings of the definition.
    pub fn new(definition: &'a QueryDefinition<M>) -> Self {
        Self {
            definition,
            addons: Addons::none(),
            pre_query: None,
            filterer: None,
            config: Arc::clone(definition.settings()),
        }
    }

    /// Also list the fields of these addons: those you give [`QueryDefinition::build`] for the
    /// same request.
    pub fn addons(mut self, addons: impl Into<Addons>) -> Self {
        self.addons = addons.into();
        self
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

    /// The filter that reads the search text (`filterer`); the string filter by default. It keeps
    /// its own [`AdvancedFilter::config`] if it has one.
    pub fn filterer(mut self, filterer: AdvancedFilter) -> Self {
        self.filterer = Some(filterer);
        self
    }

    fn internal(&self, field: &str) -> Result<String> {
        if field.is_empty() {
            return Err(Error::argument("Invalid distinct field."));
        }
        self.definition
            .distinct_column(field, &self.addons)?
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
        filterer
            .inherit(&self.config)
            .apply(query, &Value::String(search.into()), internal)
    }

    /// `distinctSelectPaginate($request, $field, $perPage)`: `{label, value}` options of one page,
    /// searched with `search`. NULL is one of the values.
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
            .simple_paginate::<Option<Scalar>>(
                per_page.unwrap_or(self.config.distinct.per_page).max(1),
            )
            .page(request.page)
            .await
            .map_err(Error::from_framework)?;
        Ok(RemoteSelectPage {
            data: page
                .items()
                .iter()
                .map(|row| RemoteOption {
                    label: json(row.as_ref()),
                    value: json(row.as_ref()),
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
    /// NULL is not listed: a cursor cannot page through it.
    ///
    /// # Errors
    /// [`Error::InvalidArgument`] for an unknown or malformed field or search; the filter's 400s;
    /// the database error.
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
        // A search that cannot be read must not list everything.
        let search = match request.get(&keys.filter) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(search)) => search.clone(),
            Some(Value::Number(search)) => search.to_string(),
            Some(_) => return Err(Error::argument("Invalid distinct search.")),
        };
        // Only the cursor of `request`, checked. One that cannot be read starts over, as one the
        // framework cannot read.
        let cursor = request
            .get(&keys.cursor)
            .and_then(Value::as_str)
            .and_then(|cursor| Some((cursor.to_owned(), cursor_mark(cursor)?)));
        let internal = self.internal(&field)?;
        let mut values = self
            .values(query, &internal, &search)?
            .filter(col(&internal).is_not_null());
        let cursor = cursor.map(|(cursor, mark)| {
            values = values.clone().filter(statement_mark(mark));
            cursor
        });
        let page = values
            .cursor_paginate::<Option<Scalar>>(
                per_page.unwrap_or(self.config.distinct.per_page).max(1),
            )
            .cursor_name(&keys.cursor)
            // `None` would read the current HTTP request's, which nothing here has checked; the
            // empty text is no cursor.
            .cursor(Some(cursor.unwrap_or_default()))
            .await
            .map_err(Error::from_framework)?;
        Ok(Some(DistinctCursorPage {
            data: page.items().iter().map(|row| json(row.as_ref())).collect(),
            next_cursor: page.next_cursor(),
            prev_cursor: page.previous_cursor(),
        }))
    }
}

/// The type a cursor binds, read as the framework reads it: URL-safe base64 of a JSON object with
/// `_pointsToNextItems` and the value of the one column the values are ordered by. The cursor is
/// request data, so it chooses the type; `None` for anything else.
fn cursor_mark(cursor: &str) -> Option<StatementMark> {
    let json = CURSOR.decode(cursor).ok()?;
    let Value::Object(mut object) = serde_json::from_slice(&json).ok()? else {
        return None;
    };
    object.remove("_pointsToNextItems")?.as_bool()?;
    let mut values = object.values();
    let (Some(value), None) = (values.next(), values.next()) else {
        return None;
    };
    Some(match value {
        Value::String(_) => StatementMark::Text,
        Value::Bool(_) => StatementMark::CursorBoolean,
        Value::Number(number) if number.is_i64() || number.is_u64() => StatementMark::CursorInteger,
        Value::Number(_) => StatementMark::CursorDouble,
        // A type JSON lacks, under a key that names it.
        Value::Object(tagged) if tagged.len() == 1 => match tagged.keys().next()?.as_str() {
            "uuid" | "ulid" => StatementMark::Text,
            "decimal" => StatementMark::CursorDecimal,
            "date" => StatementMark::CursorDate,
            "datetime" | "timestamp" => StatementMark::CursorDateTime,
            "time" => StatementMark::CursorTime,
            _ => return None,
        },
        _ => return None,
    })
}

/// The framework's cursor encoding: written without padding, read with or without it.
const CURSOR: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::URL_SAFE,
    GeneralPurposeConfig::new()
        .with_encode_padding(false)
        .with_decode_padding_mode(DecodePaddingMode::Indifferent),
);
