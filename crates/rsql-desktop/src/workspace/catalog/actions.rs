use super::*;
use rsql_core::{
    capabilities::Capabilities,
    dialect::{Dialect, Draft},
    services::ProjectTicket,
};

#[derive(Clone)]
pub(in crate::workspace) struct Capture {
    pub(in crate::workspace) project: String,
    epoch: u64,
    pub(in crate::workspace) generation: watch::Receiver<()>,
    pub(in crate::workspace) route: ProjectTicket,
}
impl PartialEq for Capture {
    fn eq(&self, other: &Self) -> bool {
        self.project == other.project
            && self.epoch == other.epoch
            && self.generation.same_channel(&other.generation)
            && self.route.same_generation(&other.route)
    }
}
impl Eq for Capture {}

impl Capture {
    pub(in crate::workspace) fn new(v: &Workspace, project: &str) -> Option<Self> {
        let route = v.navigation.connected_routes.get(project)?.clone();
        let catalog = v.navigation.catalogs.get(project)?;
        route.is_current().then(|| Self {
            project: project.into(),
            epoch: catalog.epoch,
            generation: catalog.generation.subscribe(),
            route,
        })
    }
    pub(in crate::workspace) fn current_route(&self, v: &Workspace) -> bool {
        self.route.is_current()
            && v.navigation
                .connected_routes
                .get(&self.project)
                .is_some_and(|r| r.same_generation(&self.route))
            && !*v.session.preflight_stop.borrow()
    }

    pub(in crate::workspace) fn capabilities(&self, v: &Workspace) -> Capabilities {
        v.session.connections.borrow().capabilities(&self.project)
    }

    pub(in crate::workspace) fn dialect(&self, v: &Workspace) -> &'static dyn Dialect {
        v.session.connections.borrow().dialect(&self.project)
    }

    pub(in crate::workspace) fn current(&self, v: &Workspace) -> bool {
        self.current_route(v)
            && matches!(self.generation.has_changed(), Ok(false))
            && v.navigation
                .catalogs
                .get(&self.project)
                .is_some_and(|c| c.epoch == self.epoch)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::workspace) enum Action {
    Select,
    Count,
    Latest,
    Properties,
    CreateTable,
    CreateView,
    Definition,
    Refresh,
    Import,
    Copy,
    NewQuery,
}
impl Action {
    pub(in crate::workspace) fn label(self) -> &'static str {
        match self {
            Self::Select => "SELECT 100",
            Self::Count => "SELECT COUNT(*)",
            Self::Latest => "Latest 10",
            Self::Properties => "Properties",
            Self::Definition => "Show definition",
            Self::CreateTable => "Show CREATE TABLE",
            Self::CreateView => "Show CREATE VIEW",
            Self::Refresh => "REFRESH",
            Self::Import => "Import CSV",
            Self::Copy => "Copy name",
            Self::NewQuery => "New query",
        }
    }
    pub(in crate::workspace) fn for_object(o: &ObjectRef) -> Vec<Self> {
        use Action::*;
        match o.kind {
            ObjectKind::View => vec![Select, Properties, CreateView, Copy],
            ObjectKind::MaterializedView => vec![Select, Refresh, Properties, Copy],
            ObjectKind::ForeignTable => vec![Select, Count, Properties, Copy],
            ObjectKind::PartitionedTable | ObjectKind::Table => {
                vec![Select, Count, Properties, Import, CreateTable, Copy]
            }
            _ => vec![Definition, Properties, Copy],
        }
    }

    fn draft(self) -> Option<Draft> {
        match self {
            Self::Select => Some(Draft::Select),
            Self::Count => Some(Draft::Count),
            Self::Latest => Some(Draft::Latest),
            Self::Refresh => Some(Draft::RefreshMaterializedView),
            Self::Definition => Some(Draft::RoutineDefinition),
            Self::CreateTable | Self::CreateView => Some(Draft::RelationDefinition),
            _ => None,
        }
    }

    /// Whether `dialect` writes the statement this action opens for `o`.
    pub(in crate::workspace) fn offered(self, dialect: &dyn Dialect, o: &ObjectRef) -> bool {
        self.draft()
            .is_none_or(|draft| dialect.draft(draft, o).is_some())
    }
}
pub(in crate::workspace) fn open_draft(
    v: &mut Workspace,
    project: &str,
    sql: String,
    w: &mut Window,
    cx: &mut Context<Workspace>,
) {
    v.update_documents(w, cx, |d| {
        d.open(Kind::Query, Some(project.into())).main.draft.text = sql
    });
}
pub(in crate::workspace) fn copy_name(text: String, cx: &mut App) {
    clipboard_order::ClipboardWrite::begin(cx);
    crate::desktop::DesktopServices::write_clipboard(cx, ClipboardItem::new_string(text));
}

impl Workspace {
    pub(in crate::workspace) fn object_action(
        &mut self,
        target: &Capture,
        o: &ObjectRef,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !target.current(self) || target.project != o.project {
            return;
        }
        let dialect = target.dialect(self);
        let sql = match action {
            Action::Copy => return copy_name(dialect.qualified(&o.schema, &o.name), cx),
            Action::Import => return self.open_import(target, o, w, cx),
            Action::Properties => return self.open_properties(target.clone(), o.clone(), w, cx),
            Action::NewQuery => return,
            _ => action.draft().and_then(|draft| dialect.draft(draft, o)),
        };
        if let Some(sql) = sql {
            open_draft(self, &o.project, sql, w, cx);
        }
    }
}
