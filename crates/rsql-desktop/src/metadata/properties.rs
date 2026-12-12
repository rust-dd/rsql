mod details;
mod structure;
mod text;
use super::{ObjectKind, ObjectRef, changed};
pub use details::{DetailKind, DetailRow};
use rsql_core::{
    ApplicationServices, Error,
    catalog::relation::RelationKind,
    dialect::{Dialect, GENERIC},
    driver::Checkout,
};
use std::future::Future;
pub use structure::{ColumnRow, IndexRow, NO_DEFAULT, policy_line, rule_line, trigger_line};
pub use text::PropertyText;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Section {
    Overview,
    Constraints,
    Triggers,
    Rules,
    Policies,
    Columns,
    Indexes,
    Structure,
    Incoming,
    Outgoing,
    Ddl,
}

pub struct Related {
    pub name: String,
    pub source: String,
    pub target: String,
    pub pairs: Vec<String>,
    pub actions: String,
    pub related: ObjectRef,
}

pub enum Content {
    Overview(Vec<(String, PropertyText)>),
    Structure(Option<std::sync::Arc<crate::structure::StructureDraft>>),
    Columns(Vec<ColumnRow>),
    Indexes(Vec<IndexRow>),
    Details(Vec<DetailRow>),
    Keys(Vec<Related>),
    Ddl(PropertyText),
}

pub async fn read(
    services: &ApplicationServices,
    object: &ObjectRef,
    section: Section,
    route: &rsql_core::services::ProjectTicket,
    cancelled: impl Future<Output = ()>,
) -> Result<Content, Error> {
    services
        .run_metadata(&object.project, cancelled, async |session| {
            read_on(session, services, object, section, route).await
        })
        .await
}

pub async fn read_on(
    session: &Checkout,
    services: &ApplicationServices,
    object: &ObjectRef,
    section: Section,
    route: &rsql_core::services::ProjectTicket,
) -> Result<Content, Error> {
    let (schema, name) = (&object.schema, &object.name);
    if !route.is_current()
        || !route.same_generation(&services.capture_project_ticket(&object.project)?)
    {
        return Err(Error::QueryFailed("Connection changed".into()));
    }
    session.begin_snapshot().await?;
    let actual = if let Some(identity) = &object.routine_identity {
        ObjectRef::routine(
            &object.project,
            session.resolve_routine(identity).await?.identity,
        )
    } else {
        ObjectRef::relation(&object.project, session.load_relation(schema, name).await?)
    };
    if *object != actual {
        return Err(changed());
    }
    let data = section_data(session, dialect(services, object), object, section).await?;
    session.commit_snapshot().await?;
    Ok(data)
}

/// Reads sections for an opened dialog over one connection. The concurrent queries pipeline,
/// and each section stays independent so one permission error doesn't fail the rest.
pub async fn read_many(
    session: &Checkout,
    services: &ApplicationServices,
    object: &ObjectRef,
    sections: &[Section],
    route: &rsql_core::services::ProjectTicket,
) -> Result<Vec<Result<Content, Error>>, Error> {
    if !route.is_current()
        || !route.same_generation(&services.capture_project_ticket(&object.project)?)
    {
        return Err(Error::QueryFailed("Connection changed".into()));
    }
    let actual = if let Some(identity) = &object.routine_identity {
        ObjectRef::routine(
            &object.project,
            session.resolve_routine(identity).await?.identity,
        )
    } else {
        ObjectRef::relation(
            &object.project,
            session.load_relation(&object.schema, &object.name).await?,
        )
    };
    if *object != actual {
        return Err(changed());
    }
    Ok(futures_util::future::join_all(
        sections
            .iter()
            .map(|&section| section_data(session, dialect(services, object), object, section)),
    )
    .await)
}

/// The dialect of the connection `object` was read over.
fn dialect(services: &ApplicationServices, object: &ObjectRef) -> &'static dyn Dialect {
    services
        .driver(&object.project)
        .map(|driver| driver.dialect())
        .unwrap_or(&GENERIC)
}

async fn section_data(
    session: &Checkout,
    dialect: &dyn Dialect,
    object: &ObjectRef,
    section: Section,
) -> Result<Content, Error> {
    let (schema, name) = (&object.schema, &object.name);
    let data = match section {
        Section::Overview => {
            let rows = match object.kind {
                ObjectKind::View => session.load_view_info(schema, name).await?,
                ObjectKind::MaterializedView => session.load_matview_info(schema, name).await?,
                kind if kind.is_table() => session
                    .load_table_measurements(schema, name)
                    .await?
                    .into_iter()
                    .map(|(k, v)| (k, v.unwrap_or_else(|| "Unavailable".into())))
                    .collect(),
                _ => {
                    session
                        .load_routine_info(object.routine_identity.as_ref().ok_or_else(changed)?)
                        .await?
                }
            };
            Content::Overview(
                rows.into_iter()
                    .map(|(k, v)| {
                        let v = if v.is_empty()
                            && !matches!(k.as_str(), "arguments" | "source" | "definition")
                            || (k == "row_estimate" && v == "-1")
                        {
                            "Unavailable".into()
                        } else {
                            v
                        };
                        (k.replace('_', " "), v.into())
                    })
                    .collect(),
            )
        }
        Section::Structure => {
            let draft = if session.owns_relation(object.oid).await? {
                let meta = session.load_structure(schema, name).await?;
                let snapshot = crate::structure::StructureSnapshot::new(&object.project, meta);
                Some(std::sync::Arc::new(snapshot.draft()))
            } else {
                None
            };
            Content::Structure(draft)
        }
        Section::Columns => Content::Columns(
            session
                .load_visible_columns(schema, name)
                .await?
                .into_iter()
                .map(Into::into)
                .collect(),
        ),
        Section::Indexes => Content::Indexes(
            session
                .load_indexes(schema, name)
                .await?
                .into_iter()
                .map(Into::into)
                .collect(),
        ),
        Section::Constraints => Content::Details(
            session
                .load_constraints(schema, name)
                .await?
                .into_iter()
                .map(Into::into)
                .collect(),
        ),
        Section::Triggers => Content::Details(
            session
                .load_triggers(schema, name)
                .await?
                .into_iter()
                .map(DetailRow::trigger)
                .collect(),
        ),
        Section::Rules => Content::Details(
            session
                .load_rules(schema, name)
                .await?
                .into_iter()
                .map(DetailRow::rule)
                .collect(),
        ),
        Section::Policies => Content::Details(
            session
                .load_policies(schema, name)
                .await?
                .into_iter()
                .map(DetailRow::policy)
                .collect(),
        ),
        Section::Incoming | Section::Outgoing => {
            let incoming = section == Section::Incoming;
            let rows = session
                .load_related_foreign_keys(schema, name, incoming)
                .await?;
            let mut keys = Vec::new();
            for group in rows.chunk_by(|a, b| {
                let (a, b) = (&a.detail, &b.detail);
                (&a.0, &a.1, &a.2) == (&b.0, &b.1, &b.2)
            }) {
                let (key, ss, st, _, ts, tt, _, update, delete) = &group[0].detail;
                let related = group[0].related.clone();
                keys.push(Related {
                    name: key.clone(),
                    source: dialect.qualified(ss, st),
                    target: dialect.qualified(ts, tt),
                    pairs: group
                        .iter()
                        .map(|row| {
                            format!(
                                "{} → {}",
                                dialect.quote_ident(&row.detail.3),
                                dialect.quote_ident(&row.detail.6)
                            )
                        })
                        .collect(),
                    actions: format!("ON UPDATE {update} · ON DELETE {delete}"),
                    related: ObjectRef::relation(&object.project, related),
                });
            }
            Content::Keys(keys)
        }
        Section::Ddl => {
            let ddl = if let Some(identity) = &object.routine_identity {
                session.generate_routine_ddl(identity).await?
            } else {
                let kind = match object.kind {
                    ObjectKind::View => RelationKind::View,
                    ObjectKind::MaterializedView => RelationKind::MaterializedView,
                    _ => RelationKind::Table,
                };
                if object.kind.is_table() && !session.all_columns_visible(object.oid).await? {
                    let action = if object.kind == ObjectKind::ForeignTable {
                        "the Columns tab in Properties"
                    } else {
                        "Show CREATE TABLE"
                    };
                    return Err(Error::QueryFailed(format!(
                        "Full table DDL requires visibility of all columns. Use {action} to inspect visible columns."
                    )));
                }
                session.generate_relation_ddl(schema, name, kind).await?
            };
            Content::Ddl(ddl.into())
        }
    };
    Ok(data)
}
