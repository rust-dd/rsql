/// The optional features a driver supports; the desktop hides the rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// Performance Monitor tabs.
    pub monitor: bool,
    /// Cancelling queries and ending sessions from the monitor.
    pub cancel_backends: bool,
    pub explain: bool,
    /// Writing edited result cells back to their table.
    pub result_editing: bool,
    pub csv_import: bool,
    pub erd: bool,
    pub schema_diff: bool,
    pub roles: bool,
    pub extensions: bool,
    /// LISTEN/NOTIFY.
    pub notifications: bool,
    pub structure_editor: bool,
    /// Maintenance and drop/rename actions in the Properties panel.
    pub object_actions: bool,
    pub server_settings: bool,
    pub enum_types: bool,
    pub tablespaces: bool,
}

impl Capabilities {
    pub const ALL: Self = Self {
        monitor: true,
        cancel_backends: true,
        explain: true,
        result_editing: true,
        csv_import: true,
        erd: true,
        schema_diff: true,
        roles: true,
        extensions: true,
        notifications: true,
        structure_editor: true,
        object_actions: true,
        server_settings: true,
        enum_types: true,
        tablespaces: true,
    };
}

/// How a server arranges its objects; the Connections tree mirrors it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hierarchy {
    /// The server's other databases can be discovered and opened as profiles.
    pub databases: bool,
    /// Without schemas the tree lists the objects of the default schema, or else the first one.
    pub schemas: bool,
    /// The schema unqualified names resolve to, preferred when the catalog opens.
    pub default_schema: Option<&'static str>,
}
