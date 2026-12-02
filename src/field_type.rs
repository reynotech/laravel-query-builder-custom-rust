//! The filter a model column gets from its type: `Field::column(Client::issued_at)`.
//!
//! The model declares a column's type once (`DateCast`, `Option<DateTimeCast>`, `i64`), so a definition
//! does not repeat it as `AdvancedFilter::date()`. A type without an entry here keeps `Field::new(name)`
//! with the filter you give it.

use crate::{AdvancedFilter, Field};
use laravel::model::Column;

/// What a column type filters as. `None` is the string filter, the default of every field.
pub trait FieldType {
    /// The default filter of this type.
    #[must_use]
    fn filter() -> Option<AdvancedFilter> {
        None
    }
}

impl FieldType for String {}

macro_rules! numbers {
    ($($number:ty),+) => { $(
        impl FieldType for $number {
            fn filter() -> Option<AdvancedFilter> {
                Some(AdvancedFilter::number())
            }
        }
    )+ };
}
numbers!(i8, i16, i32, i64, u8, u16, u32, u64, f32, f64);

impl<T: FieldType> FieldType for Option<T> {
    fn filter() -> Option<AdvancedFilter> {
        T::filter()
    }
}

impl FieldType for laravel::time::civil::Date {
    fn filter() -> Option<AdvancedFilter> {
        Some(AdvancedFilter::date())
    }
}

impl FieldType for laravel::time::civil::DateTime {
    fn filter() -> Option<AdvancedFilter> {
        Some(AdvancedFilter::date_time())
    }
}

impl FieldType for laravel::time::Timestamp {
    fn filter() -> Option<AdvancedFilter> {
        Some(AdvancedFilter::date_time())
    }
}

/// `DateCast` is a `DATE` column and filters as whole days; `DateTimeCast` filters as date and time. A cast
/// that reads its own pattern (`DateCast<MonthYear>`, a `date_format!`) takes the same pattern in the filter,
/// so the client sends the value the way the API shows it.
#[cfg(feature = "casts")]
impl<S: laravel_casts::Storage, F: laravel_casts::Format> FieldType for laravel_casts::Cast<S, F> {
    fn filter() -> Option<AdvancedFilter> {
        let pattern = if F::PARSE_SET { F::set() } else { None };
        Some(match S::KIND {
            laravel_casts::Kind::Date => AdvancedFilter::date_with(pattern, None),
            laravel_casts::Kind::DateTime => AdvancedFilter::date_time_with(pattern, None),
        })
    }
}

impl<M: 'static> Field<M> {
    /// A field for a model column, with the filter its type asks for. It is not sortable until you say so.
    ///
    /// ```ignore
    /// definition
    ///     .field(Field::column(Invoice::issued_at).sortable()) // issued_at: DateCast -> date filter
    ///     .field(Field::column(Invoice::total))               // total: f64        -> number filter
    /// ```
    pub fn column<T: FieldType>(column: Column<M, T>) -> Self {
        let field = Self::new(column.name());
        match T::filter() {
            Some(filter) => field.filter(filter),
            None => field,
        }
    }
}

/// A column that holds a JSON document: [`Schemaless`](schemaless_attributes::Schemaless), or an `Option` of it.
#[cfg(feature = "schemaless")]
pub trait JsonColumn {}
#[cfg(feature = "schemaless")]
impl JsonColumn for schemaless_attributes::Schemaless {}
#[cfg(feature = "schemaless")]
impl JsonColumn for Option<schemaless_attributes::Schemaless> {}

/// The fields of the keys you allow inside a JSON column, named with dots: `data.department`,
/// `data.address.city`. Build it with [`Field::schemaless`].
///
/// A request never names a key you did not list, as with every other field: `filter[data.secret]` is a 400.
#[cfg(feature = "schemaless")]
pub struct JsonFields<M> {
    column: &'static str,
    fields: Vec<Field<M>>,
}

#[cfg(feature = "schemaless")]
impl<M: 'static> JsonFields<M> {
    /// Allow `path` (`department`, or `address.city` for a nested key), filtered as text.
    #[must_use]
    pub fn path(self, path: &str) -> Self {
        self.field(path, None, false)
    }

    /// As [`Self::path`], and sortable.
    #[must_use]
    pub fn sortable_path(self, path: &str) -> Self {
        self.field(path, None, true)
    }

    /// Allow `path` with another filter, such as `AdvancedFilter::number()` for an age.
    #[must_use]
    pub fn path_with(self, path: &str, filter: AdvancedFilter) -> Self {
        self.field(path, Some(filter), false)
    }

    fn field(mut self, path: &str, filter: Option<AdvancedFilter>, sortable: bool) -> Self {
        let name = format!("{}.{path}", self.column);
        let internal = format!("{}->{}", self.column, path.replace('.', "->"));
        let mut field = Field::new(name).with_internal(internal);
        if let Some(filter) = filter {
            field = field.filter(filter);
        }
        if sortable {
            field = field.sortable();
        }
        self.fields.push(field);
        self
    }
}

#[cfg(feature = "schemaless")]
impl<M> IntoIterator for JsonFields<M> {
    type Item = Field<M>;
    type IntoIter = std::vec::IntoIter<Field<M>>;

    fn into_iter(self) -> Self::IntoIter {
        self.fields.into_iter()
    }
}

#[cfg(feature = "schemaless")]
impl<M: 'static> Field<M> {
    /// The keys you allow inside a `Schemaless` JSON column, filtered with dot notation.
    ///
    /// ```ignore
    /// definition.fields(
    ///     Field::schemaless(User::data)
    ///         .path("department")                                 // filter[data.department]=sales
    ///         .path_with("address.zip", AdvancedFilter::number()), // filter[data.address.zip]=gte|64000
    /// )
    /// ```
    pub fn schemaless<T: JsonColumn>(column: Column<M, T>) -> JsonFields<M> {
        JsonFields {
            column: column.name(),
            fields: Vec::new(),
        }
    }
}
