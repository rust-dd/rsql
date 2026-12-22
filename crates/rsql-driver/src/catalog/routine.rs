use crate::object::ObjectId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RoutineKind {
    Function,
    Procedure,
    Window,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RoutineIdentity {
    pub id: ObjectId,
    pub schema: String,
    pub name: String,
    pub kind: RoutineKind,
    pub argument_types: Vec<ObjectId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutineMetadata {
    pub identity: RoutineIdentity,
    /// Display text rendered in the reading connection; never an identity key.
    pub identity_arguments: String,
    pub arguments: String,
    pub return_type: Option<String>,
    pub is_trigger: bool,
    /// Fully qualified, server-quoted routine and input type names for a future action draft.
    pub action_identity: String,
}
