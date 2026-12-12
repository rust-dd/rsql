//! Reviewed maintenance and DDL actions on catalog objects and extensions.

use futures_util::{FutureExt, future::BoxFuture};
use tokio::sync::watch;

use crate::{
    Error,
    driver::{unsupported, unsupported_write},
    edit::Binding,
    object::{ObjectKind, ObjectRef},
    write::WriteOutcome,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectAction {
    Analyze,
    Vacuum,
    VacuumFull,
    Reindex,
    Truncate,
    Drop,
    DropCascade,
    Refresh,
    RefreshConcurrently,
}
impl ObjectAction {
    pub fn available(kind: ObjectKind) -> &'static [Self] {
        use ObjectAction::*;
        match kind {
            ObjectKind::View => &[Drop, DropCascade],
            ObjectKind::MaterializedView => &[Refresh, RefreshConcurrently, Drop],
            ObjectKind::Function | ObjectKind::Window | ObjectKind::Procedure => {
                &[Drop, DropCascade]
            }
            _ => &[Analyze, Vacuum, VacuumFull, Reindex, Truncate, Drop],
        }
    }
    pub fn requires_top_level(self, kind: ObjectKind) -> bool {
        matches!(self, Self::Vacuum | Self::VacuumFull)
            || self == Self::Reindex && kind == ObjectKind::PartitionedTable
    }
    pub fn drops(self) -> bool {
        matches!(self, Self::Drop | Self::DropCascade)
    }
    pub fn label(self, kind: ObjectKind) -> &'static str {
        match self {
            Self::Analyze => "ANALYZE",
            Self::Vacuum => "VACUUM",
            Self::VacuumFull => "VACUUM FULL",
            Self::Reindex => "REINDEX",
            Self::Truncate => "TRUNCATE",
            Self::Refresh => "REFRESH",
            Self::RefreshConcurrently => "REFRESH CONCURRENTLY",
            Self::Drop => match kind {
                ObjectKind::View => "DROP VIEW",
                ObjectKind::MaterializedView => "DROP MATERIALIZED VIEW",
                ObjectKind::Procedure => "DROP PROCEDURE",
                ObjectKind::Window | ObjectKind::Function => "DROP FUNCTION",
                ObjectKind::ForeignTable => "DROP FOREIGN TABLE",
                _ => "DROP TABLE",
            },
            Self::DropCascade => match kind {
                ObjectKind::View => "DROP VIEW CASCADE",
                ObjectKind::Procedure => "DROP PROCEDURE CASCADE",
                _ => "DROP FUNCTION CASCADE",
            },
        }
    }
}

#[derive(Debug)]
pub struct ActionOutcome {
    pub result: WriteOutcome<()>,
    pub server_warnings: Option<String>,
    pub verification_warning: Option<String>,
    pub possible_effects: bool,
}

impl ActionOutcome {
    pub fn should_refresh(&self) -> bool {
        self.possible_effects || !matches!(self.result, WriteOutcome::Failed(_))
    }
}
impl From<WriteOutcome<Option<String>>> for ActionOutcome {
    fn from(result: WriteOutcome<Option<String>>) -> Self {
        let (result, server_warnings) = match result {
            WriteOutcome::Committed {
                value,
                cleanup_error,
            } => (
                WriteOutcome::Committed {
                    value: (),
                    cleanup_error,
                },
                value,
            ),
            WriteOutcome::Failed(error) => (WriteOutcome::Failed(error), None),
            WriteOutcome::Indeterminate(error) => (WriteOutcome::Indeterminate(error), None),
        };
        Self {
            result,
            server_warnings,
            verification_warning: None,
            possible_effects: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExtensionAction {
    Install,
    Update,
    Drop,
}

/// An object action captured for review: the statement shown, and the driver's proof of its target.
pub struct ReviewedAction {
    pub sql: String,
    pub binding: Binding,
}

pub fn object_changed() -> Error {
    Error::QueryFailed("The selected object or schema changed. Reopen its properties.".into())
}

/// The default body of an action method this driver does not implement.
pub fn unsupported_action(feature: &str) -> BoxFuture<'static, ActionOutcome> {
    unsupported_write::<Option<String>>(feature)
        .map(ActionOutcome::from)
        .boxed()
}

pub trait Maintenance {
    /// Captures `action` on `object` and the exact statement it will run.
    fn review_object_action<'a>(
        &'a self,
        _object: &'a ObjectRef,
        _action: ObjectAction,
    ) -> BoxFuture<'a, Result<ReviewedAction, Error>> {
        unsupported("Object actions")
    }

    /// Runs a reviewed object action after re-checking the target `binding` captured.
    fn run_object_action(
        self: Box<Self>,
        _cancel: watch::Receiver<bool>,
        _binding: Binding,
    ) -> BoxFuture<'static, ActionOutcome> {
        unsupported_action("Object actions")
    }

    /// Runs one reviewed extension statement, reporting the server's warnings.
    fn run_extension_action(
        self: Box<Self>,
        _cancel: watch::Receiver<bool>,
        _sql: String,
    ) -> BoxFuture<'static, ActionOutcome> {
        unsupported_action("Extension actions")
    }
}
