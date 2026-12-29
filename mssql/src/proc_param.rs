use crate::{tds::codec::ColumnData, ToSql, TokenRow};
use std::borrow::Cow;

/// A single parameter to [`Client::call_procedure`](crate::Client::call_procedure),
/// naming both its value and (for an OUTPUT parameter) that the server
/// should send a value back.
///
/// The name must include its leading `@`, matching how the parameter is
/// declared in the procedure's own signature (e.g. `"@out"`, not `"out"`).
#[derive(Debug)]
pub struct ProcParam<'a> {
    pub(crate) name: Cow<'a, str>,
    pub(crate) value: ColumnData<'a>,
    pub(crate) output: bool,
    pub(crate) table: Option<TableParam<'a>>,
}

/// The rows and table type of a [`ProcParam::table`] argument.
#[derive(Debug, Clone)]
pub(crate) struct TableParam<'a> {
    pub(crate) type_name: Cow<'a, str>,
    pub(crate) rows: Vec<TokenRow<'a>>,
}

impl<'a> ProcParam<'a> {
    /// The largest number of parameters a stored-procedure RPC accepts
    /// (`2100`), matching SQL Server's RPC parameter limit.
    ///
    /// Queries executed via `sp_executesql` ([`Query`](crate::Query),
    /// [`Client::query`](crate::Client::query),
    /// [`Client::execute`](crate::Client::execute)) use two slots for the SQL
    /// statement and parameter declarations, so their usable limit is
    /// [`Query::MAX_PARAMETERS`](crate::Query::MAX_PARAMETERS) (`2098`).
    pub const MAX_PARAMETERS: usize = 2100;

    /// A plain input parameter - the common case, equivalent to how
    /// [`Client::query`](crate::Client::query)/[`execute`](crate::Client::execute)
    /// already take their parameters.
    pub fn input(name: impl Into<Cow<'a, str>>, value: &'a dyn ToSql) -> Self {
        Self {
            name: name.into(),
            value: value.to_sql(),
            output: false,
            table: None,
        }
    }

    /// An `OUTPUT` parameter. The procedure receives `value` as its initial
    /// value. Read the result with
    /// [`QueryStream::into_output_params`](crate::QueryStream::into_output_params).
    ///
    /// Supply a placeholder of the right type, such as `&0i32` or
    /// `&None::<i32>` for `int`. See [`Client::call_procedure`](crate::Client::call_procedure)
    /// for the types that support a null placeholder.
    ///
    /// Strings and byte slices use `nvarchar(max)` and `varbinary(max)`,
    /// even when initially empty. The driver requests seven fractional
    /// digits for `time`, `datetime2` and `datetimeoffset`. For decimals it
    /// requests precision 38 and uses the placeholder's scale. Match the
    /// procedure's scale to avoid rounding or overflow. For example, use
    /// `&Numeric::new_with_scale(0, 2)` for `decimal(12,2)`.
    pub fn output(name: impl Into<Cow<'a, str>>, value: &'a dyn ToSql) -> Self {
        Self {
            name: name.into(),
            value: value.to_sql(),
            output: true,
            table: None,
        }
    }

    /// A table-valued parameter: `rows` sent as a value of the user-defined
    /// table type `type_name` (`"MyType"` or `"schema.MyType"`; brackets
    /// such as `"[my schema].[My Type]"` work too). Each row must have one
    /// value per column of the type, in the type's column order. The
    /// procedure must declare the parameter `READONLY`.
    ///
    /// `call_procedure` asks the server for the type's columns first, using
    /// one extra round trip per table parameter. Without UTF8_SUPPORT,
    /// columns reported as `nvarchar` with a UTF-8 collation require a
    /// second lookup to distinguish byte limits from UTF-16 limits.
    ///
    /// Ported and reworked from upstream Tiberius (tiberius-rs/tiberius
    /// 73e79d4), without its derive macro and with the type name quoted
    /// rather than interpolated.
    pub fn table(
        name: impl Into<Cow<'a, str>>,
        type_name: impl Into<Cow<'a, str>>,
        rows: Vec<TokenRow<'a>>,
    ) -> Self {
        Self {
            name: name.into(),
            value: ColumnData::I32(None),
            output: false,
            table: Some(TableParam {
                type_name: type_name.into(),
                rows,
            }),
        }
    }
}
