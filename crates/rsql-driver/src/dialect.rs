//! The SQL text a driver writes for the desktop: identifier quoting and catalog drafts.

use std::fmt;

use crate::{object::ObjectRef, sql::Syntax};

/// The language family the editor picks its parser and formatter by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SqlFamily {
    Postgres,
    MySql,
    Sqlite,
    MsSql,
    Generic,
}

impl SqlFamily {
    pub const fn syntax(self) -> Syntax {
        let standard = Syntax::STANDARD;
        match self {
            Self::Postgres => Syntax {
                escape_strings: true,
                dollar_quotes: true,
                nested_comments: true,
                atomic_bodies: true,
                ..standard
            },
            Self::MySql => Syntax {
                double_quoted_identifiers: false,
                backtick_identifiers: true,
                backslash_escapes: true,
                hash_comments: true,
                ..standard
            },
            Self::Sqlite => Syntax {
                backtick_identifiers: true,
                bracket_identifiers: true,
                ..standard
            },
            Self::MsSql => Syntax {
                bracket_identifiers: true,
                nested_comments: true,
                ..standard
            },
            Self::Generic => standard,
        }
    }
}

/// A statement the catalog opens in a new query tab for one object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Draft {
    /// The first 100 rows.
    Select,
    /// The last 10 rows by the first column.
    Latest,
    Count,
    RefreshMaterializedView,
    /// A query returning the routine's source.
    RoutineDefinition,
    /// A query returning the CREATE statement of a table or view.
    RelationDefinition,
}

pub trait Dialect: Send + Sync {
    fn family(&self) -> SqlFamily;
    fn quote_ident(&self, name: &str) -> String;
    fn qualified(&self, schema: &str, name: &str) -> String {
        format!("{}.{}", self.quote_ident(schema), self.quote_ident(name))
    }
    /// The statement for `draft` on `object`; `None` hides the action that opens it.
    fn draft(&self, _draft: Draft, _object: &ObjectRef) -> Option<String> {
        None
    }
    /// A statement making `schema` the default for unqualified names.
    fn use_schema(&self, _schema: &str) -> Option<String> {
        None
    }
}

impl fmt::Debug for dyn Dialect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Dialect").field(&self.family()).finish()
    }
}

/// ANSI SQL, for profiles whose driver this build does not know.
pub struct GenericDialect;

pub static GENERIC: GenericDialect = GenericDialect;

impl Dialect for GenericDialect {
    fn family(&self) -> SqlFamily {
        SqlFamily::Generic
    }

    fn quote_ident(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}
