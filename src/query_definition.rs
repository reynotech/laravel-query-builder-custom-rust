//! `HasQueryDefinition`: describe a model's filters and sorts once, reuse them on every
//! `QueryBuilder`.
//!
//! ```ignore
//! let definition = QueryDefinition::<Client>::new("clients")
//!     .field(Field::simple("name"))                       // string filter + sortable
//!     .field(Field::new("status").filter(AdvancedFilter::select()))   // filter only
//!     .field(Field::aliased("owner", "users.name"))       // public name, internal column
//!     .addon("extra", [Field::new("role")]);
//! let Definition { filters, sorts } = definition.build(Addons::All)?;
//! QueryBuilder::new(Client::query(), request).allowed_filters(filters).allowed_sorts(sorts);
//! ```

use crate::{AdvancedFilter, Config, Error, Result};
use serde_json::Value;
use spatie_query_builder::{AllowedFilter, AllowedSort, Builder};
use std::sync::Arc;

type FilterCallback<M> =
    Arc<dyn Fn(Builder<M>, &Value) -> spatie_query_builder::Result<Builder<M>> + Send + Sync>;
type SortCallback<M> =
    Arc<dyn Fn(Builder<M>, bool) -> spatie_query_builder::Result<Builder<M>> + Send + Sync>;

enum FieldFilter<M> {
    /// `StringAdvancedFilter`, the PHP default.
    Default,
    Advanced(AdvancedFilter),
    Callback(FilterCallback<M>),
}

enum FieldSort<M> {
    No,
    Column,
    Callback(SortCallback<M>),
}

impl<M> Clone for FieldFilter<M> {
    fn clone(&self) -> Self {
        match self {
            Self::Default => Self::Default,
            Self::Advanced(filter) => Self::Advanced(filter.clone()),
            Self::Callback(callback) => Self::Callback(Arc::clone(callback)),
        }
    }
}

impl<M> Clone for FieldSort<M> {
    fn clone(&self) -> Self {
        match self {
            Self::No => Self::No,
            Self::Column => Self::Column,
            Self::Callback(callback) => Self::Callback(Arc::clone(callback)),
        }
    }
}

/// One public name: its filter, sort and internal column.
pub struct Field<M> {
    name: String,
    internal: Option<String>,
    filter: FieldFilter<M>,
    sort: FieldSort<M>,
    /// `None` until [`Field::distinct_values`]: then a column filter lists them, a callback does not.
    distinct: Option<bool>,
    value_delimiter: Option<String>,
}

impl<M> Clone for Field<M> {
    fn clone(&self) -> Self {
        Self {
            name: self.name.clone(),
            internal: self.internal.clone(),
            filter: self.filter.clone(),
            sort: self.sort.clone(),
            distinct: self.distinct,
            value_delimiter: self.value_delimiter.clone(),
        }
    }
}

impl<M: 'static> Field<M> {
    /// A field given as an array in PHP: the default string filter and no sort, until you say so.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            internal: None,
            filter: FieldFilter::Default,
            sort: FieldSort::No,
            distinct: None,
            value_delimiter: None,
        }
    }

    /// `'id'`: the default string filter, sortable.
    pub fn simple(name: impl Into<String>) -> Self {
        Self::new(name).sortable()
    }

    /// `'name' => 'clients.name'`: the default filter and sort on the internal column, as given.
    pub fn aliased(name: impl Into<String>, internal: impl Into<String>) -> Self {
        let mut field = Self::simple(name);
        field.internal = Some(internal.into());
        field
    }

    /// `'internal' => ...`: a column that has no `.` is read as a table: `status` of field `name`
    /// becomes `status.name`.
    pub fn internal(mut self, internal: impl AsRef<str>) -> Self {
        let internal = internal.as_ref();
        self.internal = (!internal.is_empty()).then(|| {
            if internal.contains('.') {
                internal.to_owned()
            } else {
                format!("{internal}.{}", self.name)
            }
        });
        self
    }

    /// `'filter' => new DateFilter`.
    pub fn filter(mut self, filter: AdvancedFilter) -> Self {
        self.filter = FieldFilter::Advanced(filter);
        self
    }

    /// `'cfilter' => callback`.
    pub fn callback_filter(
        mut self,
        callback: impl Fn(Builder<M>, &Value) -> spatie_query_builder::Result<Builder<M>>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.filter = FieldFilter::Callback(Arc::new(callback));
        self
    }

    /// `'sort' => true`.
    pub fn sortable(mut self) -> Self {
        self.sort = FieldSort::Column;
        self
    }

    /// `'csort' => callback`: it gets the query and whether the request asked for descending.
    pub fn callback_sort(
        mut self,
        callback: impl Fn(Builder<M>, bool) -> spatie_query_builder::Result<Builder<M>>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.sort = FieldSort::Callback(Arc::new(callback));
        self
    }

    /// Whether [`DistinctValues`](crate::DistinctValues) may list the values of this field.
    ///
    /// A field with a column filter allows it unless told otherwise. A [`callback_filter`](Self::callback_filter)
    /// does not: its name need not be a column, and the callback may restrict what a client sees.
    /// Allowing it lists the column of the field's internal name.
    pub fn distinct_values(mut self, allowed: bool) -> Self {
        self.distinct = Some(allowed);
        self
    }

    /// How the query builder splits the value of a [`callback_filter`](Self::callback_filter) into a
    /// list, instead of `spatie_query_builder::Config::delimiter` (`,`). The PHP trait sets `|`.
    /// An empty one hands the callback the whole value. Other filters split on `filters.separator`.
    pub fn value_delimiter(mut self, delimiter: impl Into<String>) -> Self {
        self.value_delimiter = Some(delimiter.into());
        self
    }

    fn lists_distinct_values(&self) -> bool {
        self.distinct
            .unwrap_or(!matches!(self.filter, FieldFilter::Callback(_)))
    }

    /// The public name.
    pub fn name(&self) -> &str {
        &self.name
    }

    fn allowed_filter(&self, config: &Arc<Config>) -> AllowedFilter<M> {
        let internal = self.internal.clone().unwrap_or_else(|| self.name.clone());
        match &self.filter {
            FieldFilter::Default => AdvancedFilter::string()
                .config(Arc::clone(config))
                .allowed_as(&self.name, internal),
            FieldFilter::Advanced(filter) => filter
                .clone()
                .inherit(config)
                .allowed_as(&self.name, internal),
            FieldFilter::Callback(callback) => {
                let callback = Arc::clone(callback);
                let filter =
                    AllowedFilter::callback(&self.name, move |query, value| callback(query, value));
                match &self.value_delimiter {
                    Some(delimiter) => filter.delimiter(delimiter),
                    None => filter,
                }
            }
        }
    }

    fn allowed_sort(&self) -> Option<AllowedSort<M>> {
        match &self.sort {
            FieldSort::No => None,
            FieldSort::Column => {
                let sort = AllowedSort::field(&self.name);
                Some(match &self.internal {
                    Some(internal) => sort.internal_name(internal),
                    None => sort,
                })
            }
            FieldSort::Callback(callback) => {
                let callback = Arc::clone(callback);
                Some(AllowedSort::callback(
                    &self.name,
                    move |query, descending| callback(query, descending),
                ))
            }
        }
    }
}

/// Which addons to include: `'*'`, none, or a list of names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Addons {
    /// `'*'`
    All,
    /// A list of names; an unknown name is an error.
    Names(Vec<String>),
}

impl Addons {
    /// No addon.
    pub const fn none() -> Self {
        Self::Names(vec![])
    }
}

impl From<&str> for Addons {
    /// `"*"` or comma-separated names: `"dates, extra"`.
    fn from(text: &str) -> Self {
        if text == "*" {
            return Self::All;
        }
        Self::Names(
            text.split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(Into::into)
                .collect(),
        )
    }
}

/// The allowlists to hand to a `QueryBuilder`.
pub struct Definition<M> {
    /// For `allowed_filters`.
    pub filters: Vec<AllowedFilter<M>>,
    /// For `allowed_sorts`.
    pub sorts: Vec<AllowedSort<M>>,
}

/// A model's filters, sorts and addons.
pub struct QueryDefinition<M> {
    table: String,
    fields: Vec<Field<M>>,
    addons: Vec<(String, Vec<Field<M>>)>,
    config: Arc<Config>,
}

impl<M: 'static> QueryDefinition<M> {
    /// A definition for the model on `table`.
    pub fn new(table: impl Into<String>) -> Self {
        Self {
            table: table.into(),
            fields: vec![],
            addons: vec![],
            config: Arc::new(Config::default()),
        }
    }

    /// Use these settings (default addons, default filter).
    pub fn config(mut self, config: impl Into<Arc<Config>>) -> Self {
        self.config = config.into();
        self
    }

    /// `queryFilters()`: add a field.
    pub fn field(mut self, field: Field<M>) -> Self {
        self.fields.push(field);
        self
    }

    /// `queryFilters()`: add fields.
    pub fn fields(mut self, fields: impl IntoIterator<Item = Field<M>>) -> Self {
        self.fields.extend(fields);
        self
    }

    /// `queryAddons()`: a named group of fields. An addon of the same name as a configured one
    /// replaces it.
    pub fn addon(
        mut self,
        name: impl Into<String>,
        fields: impl IntoIterator<Item = Field<M>>,
    ) -> Self {
        let name = name.into();
        self.addons.retain(|(existing, _)| *existing != name);
        self.addons.push((name, fields.into_iter().collect()));
        self
    }

    /// `$table('field')`: `table.field`.
    pub fn column(&self, field: &str) -> String {
        format!("{}.{field}", self.table)
    }

    /// `$table()`: the table name.
    pub fn table(&self) -> &str {
        &self.table
    }

    /// The settings of this definition.
    pub fn settings(&self) -> &Arc<Config> {
        &self.config
    }

    /// The addons of the config (`dates` by default) and then the definition's own.
    fn all_addons(&self) -> Vec<(String, Vec<Field<M>>)> {
        let mut addons: Vec<(String, Vec<Field<M>>)> = vec![];
        for (name, addon) in &self.config.has_query_definition.addons {
            if !addon.enabled || addon.fields.is_empty() {
                continue;
            }
            let fields = addon
                .fields
                .iter()
                .filter(|field| !field.is_empty())
                .map(|field| {
                    let field = Field::new(field).filter(addon.filter.filter());
                    if addon.sort { field.sortable() } else { field }
                })
                .collect();
            addons.push((name.clone(), fields));
        }
        for (name, fields) in &self.addons {
            addons.retain(|(existing, _)| existing != name);
            addons.push((name.clone(), fields.clone()));
        }
        addons
    }

    fn selected(&self, addons: &Addons) -> Result<Vec<Field<M>>> {
        let all = self.all_addons();
        let mut fields = self.fields.clone();
        match addons {
            Addons::All => all.into_iter().for_each(|(_, group)| fields.extend(group)),
            Addons::Names(names) => {
                for name in names {
                    let Some((_, group)) = all.iter().find(|(existing, _)| existing == name) else {
                        return Err(Error::configuration(format!("Unknown addon [{name}].")));
                    };
                    fields.extend(group.iter().cloned());
                }
            }
        }
        Ok(fields)
    }

    /// `tableQueryDefinitionFilters($adds)`: the filters and sorts, with the chosen addons.
    ///
    /// A later field of the same name replaces an earlier one, as `array_merge` does.
    ///
    /// # Errors
    /// [`Error::Configuration`] for an unknown addon.
    pub fn build(&self, addons: impl Into<Addons>) -> Result<Definition<M>> {
        let fields = self.selected(&addons.into())?;
        let mut unique: Vec<Field<M>> = vec![];
        for field in fields {
            if let Some(existing) = unique
                .iter_mut()
                .find(|existing| existing.name == field.name)
            {
                *existing = field;
            } else {
                unique.push(field);
            }
        }
        Ok(Definition {
            filters: unique
                .iter()
                .map(|field| field.allowed_filter(&self.config))
                .collect(),
            sorts: unique.iter().filter_map(Field::allowed_sort).collect(),
        })
    }

    /// The column whose values a distinct request for `name` may list, with the chosen addons.
    pub(crate) fn distinct_column(&self, name: &str, addons: &Addons) -> Result<Option<String>> {
        // As `build`: a later field of the same name replaces an earlier one.
        Ok(self
            .selected(addons)?
            .into_iter()
            .rev()
            .find(|field| field.name == name)
            .filter(Field::lists_distinct_values)
            .map(|field| field.internal.unwrap_or(field.name)))
    }

    /// The internal column a public filter name stands for, over every addon; `None` when the
    /// name is not an allowed filter (`getQueryDefinitionInternalName`).
    ///
    /// This does not check what a request may see: it covers every addon.
    ///
    /// # Errors
    /// None for `All`; the `Result` is kept for symmetry with [`Self::build`].
    pub fn internal_name(&self, name: &str) -> Result<Option<String>> {
        Ok(self
            .selected(&Addons::All)?
            .into_iter()
            .rev()
            .find(|field| field.name == name)
            .map(|field| field.internal.unwrap_or(field.name)))
    }
}

/// The `(filters, sorts)` pair of `[$filters, $sorts] = Model::tableQueryDefinitionFilters()`.
pub type FiltersAndSorts<M> = (Vec<AllowedFilter<M>>, Vec<AllowedSort<M>>);

/// Declare a model's filters and sorts once, on the model (the PHP `HasQueryDefinition` trait).
///
/// ```ignore
/// impl HasQueryDefinition for Client {
///     fn query_definition(definition: QueryDefinition<Self>) -> QueryDefinition<Self> {
///         definition
///             .field(Field::simple("name"))
///             .field(Field::new("status").filter(AdvancedFilter::select()))
///             .addon("extra", [Field::new("code").sortable()])
///     }
/// }
///
/// let (filters, sorts) = Client::table_query_definition_filters("*")?;
/// let clients = QueryBuilder::new(Client::query(), request)
///     .allowed_filters(filters)
///     .allowed_sorts(sorts)
///     .get()
///     .await?;
/// ```
///
/// The definition arrives already bound to the model's table (`Model::META.table`) and to the registered
/// [`Config`] ([`Config::from_app`]); override [`query_definition_config`](Self::query_definition_config) to
/// choose another.
pub trait HasQueryDefinition: laravel::model::Model {
    /// `queryFilters()` and `queryAddons()`: add the model's fields and addons to `definition`.
    fn query_definition(definition: QueryDefinition<Self>) -> QueryDefinition<Self>;

    /// The settings for this model's definition. Defaults to the registered [`Config`].
    #[must_use]
    fn query_definition_config() -> Arc<Config> {
        Arc::new(Config::from_app())
    }

    /// The complete definition of the model: its table, settings, fields and addons.
    #[must_use]
    fn definition() -> QueryDefinition<Self> {
        Self::query_definition(
            QueryDefinition::new(Self::META.table).config(Self::query_definition_config()),
        )
    }

    /// `tableQueryDefinitionFilters($addons)`: the `(filters, sorts)` to give a `QueryBuilder`, with the
    /// chosen addons: `"*"`, none (`Addons::none()` or `""`) or names (`"dates, extra"`).
    ///
    /// # Errors
    /// [`Error::Configuration`] for an unknown addon.
    fn table_query_definition_filters(addons: impl Into<Addons>) -> Result<FiltersAndSorts<Self>> {
        let Definition { filters, sorts } = Self::definition().build(addons)?;
        Ok((filters, sorts))
    }

    /// `getQueryDefinitionInternalName($name)`: the internal column a public filter name stands for, over every
    /// addon; `None` when the name is not an allowed filter.
    fn query_definition_internal_name(name: &str) -> Option<String> {
        Self::definition().internal_name(name).ok().flatten()
    }
}
