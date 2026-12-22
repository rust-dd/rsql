//! Server identities of the catalog objects that properties and maintenance act on.

use std::{fmt, sync::Arc};

use crate::catalog::{
    relation::{RelationIdentity, RelationKind},
    routine::{RoutineIdentity, RoutineKind},
};

/// A server object's identity; only the driver that read it interprets the value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ObjectId {
    Number(u64),
    Name(Arc<str>),
}

impl From<u32> for ObjectId {
    fn from(value: u32) -> Self {
        Self::Number(value.into())
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(value) => value.fmt(f),
            Self::Name(value) => value.fmt(f),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ObjectKind {
    Table,
    PartitionedTable,
    ForeignTable,
    View,
    MaterializedView,
    Function,
    Procedure,
    Window,
}

impl ObjectKind {
    pub fn is_table(self) -> bool {
        matches!(
            self,
            Self::Table | Self::PartitionedTable | Self::ForeignTable
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Table => "Table",
            Self::PartitionedTable => "Partitioned table",
            Self::ForeignTable => "Foreign table",
            Self::View => "View",
            Self::MaterializedView => "Materialized view",
            Self::Function => "Function",
            Self::Procedure => "Procedure",
            Self::Window => "Window function",
        }
    }
}

/// A project-scoped server identity, independent of catalog display labels.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectRef {
    pub project: String,
    pub schema: String,
    pub name: String,
    pub kind: ObjectKind,
    pub id: ObjectId,
    pub routine_identity: Option<RoutineIdentity>,
}

impl ObjectRef {
    pub fn relation(project: &str, relation: RelationIdentity) -> Self {
        Self {
            project: project.into(),
            schema: relation.schema,
            name: relation.name,
            kind: match relation.kind {
                RelationKind::Table => ObjectKind::Table,
                RelationKind::PartitionedTable => ObjectKind::PartitionedTable,
                RelationKind::ForeignTable => ObjectKind::ForeignTable,
                RelationKind::View => ObjectKind::View,
                RelationKind::MaterializedView => ObjectKind::MaterializedView,
            },
            id: relation.id,
            routine_identity: None,
        }
    }

    pub fn routine(project: &str, identity: RoutineIdentity) -> Self {
        Self {
            project: project.into(),
            schema: identity.schema.clone(),
            name: identity.name.clone(),
            kind: match identity.kind {
                RoutineKind::Function => ObjectKind::Function,
                RoutineKind::Procedure => ObjectKind::Procedure,
                RoutineKind::Window => ObjectKind::Window,
            },
            id: identity.id.clone(),
            routine_identity: Some(identity),
        }
    }
}
