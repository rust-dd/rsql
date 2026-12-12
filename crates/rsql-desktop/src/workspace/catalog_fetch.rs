use super::*;

pub(super) async fn fetch(
    svc: &ApplicationServices,
    id: &str,
    node: &Node,
    cancel: oneshot::Receiver<()>,
) -> Result<Data, rsql_core::Error> {
    svc.run_metadata(
        id,
        async {
            let _ = cancel.await;
        },
        async |session| {
            Ok(match node {
                Node::Schemas => Data::Names(session.load_schemas().await?),
                Node::Databases => Data::Names(session.load_databases().await?),
                Node::Tablespaces => Data::Details(
                    session
                        .load_tablespaces()
                        .await?
                        .into_iter()
                        .map(|(name, owner, location)| {
                            let detail = if location.is_empty() {
                                owner
                            } else {
                                format!("{owner} {location}")
                            };
                            DetailLeaf::new(name, detail)
                        })
                        .collect(),
                ),
                Node::Schema(s) => Data::Index(Arc::new(session.load_schema_index(s).await?)),
                Node::Children(object, kind) => {
                    if object.project != id {
                        return Err(rsql_core::Error::QueryFailed(
                            "Metadata object belongs to another project".into(),
                        ));
                    }
                    session.begin_snapshot().await?;
                    let (schema, name) = (&object.schema, &object.name);
                    let actual = session.load_relation(schema, name).await?;
                    if ObjectRef::relation(id, actual) != *object {
                        return Err(rsql_core::Error::QueryFailed(
                            "Object identity changed; refresh the catalog".into(),
                        ));
                    }
                    let data = match kind {
                        Child::Indexes => Data::Indexes(
                            session
                                .load_indexes(schema, name)
                                .await?
                                .into_iter()
                                .map(Into::into)
                                .collect(),
                        ),
                        Child::Columns => Data::Columns(
                            session
                                .load_visible_columns(schema, name)
                                .await?
                                .into_iter()
                                .map(ColumnLeaf::from)
                                .collect(),
                        ),
                        Child::Constraints => Data::Details(
                            session
                                .load_constraints(schema, name)
                                .await?
                                .into_iter()
                                .map(|c| DetailLeaf {
                                    name: c.identity.name,
                                    detail: match c.kind.as_str() {
                                        "c" => "CHECK",
                                        "f" => "FOREIGN KEY",
                                        "p" => "PRIMARY KEY",
                                        "u" => "UNIQUE",
                                        "x" => "EXCLUSION",
                                        kind => kind,
                                    }
                                    .to_owned(),
                                    definition: Some(c.definition.into()),
                                })
                                .collect(),
                        ),
                        Child::Triggers => Data::Details(
                            session
                                .load_triggers(schema, name)
                                .await?
                                .into_iter()
                                .map(|(name, event, timing)| {
                                    DetailLeaf::new(name, format!("{timing} {event}"))
                                })
                                .collect(),
                        ),
                        Child::Rules => Data::Details(
                            session
                                .load_rules(schema, name)
                                .await?
                                .into_iter()
                                .map(|(name, event)| {
                                    let detail = match event.as_str() {
                                        "1" => "SELECT",
                                        "2" => "UPDATE",
                                        "3" => "INSERT",
                                        "4" => "DELETE",
                                        event => event,
                                    };
                                    DetailLeaf::new(name, detail.to_owned())
                                })
                                .collect(),
                        ),
                        Child::Policies => Data::Details(
                            session
                                .load_policies(schema, name)
                                .await?
                                .into_iter()
                                .map(|(name, mode, command)| {
                                    DetailLeaf::new(name, format!("{mode} {command}"))
                                })
                                .collect(),
                        ),
                    };
                    session.commit_snapshot().await?;
                    data
                }
                Node::Section(
                    s,
                    section @ (Section::Tables | Section::Views | Section::MaterializedViews),
                ) => Data::Relations(
                    session
                        .load_relation_group(
                            s,
                            match section {
                                Section::Tables => &[
                                    RelationKind::Table,
                                    RelationKind::PartitionedTable,
                                    RelationKind::ForeignTable,
                                ],
                                Section::Views => &[RelationKind::View],
                                Section::MaterializedViews => &[RelationKind::MaterializedView],
                                _ => unreachable!(),
                            },
                            *section != Section::Views,
                        )
                        .await?
                        .into_iter()
                        .map(|r| RelationEntry {
                            object: ObjectRef::relation(id, r.identity),
                            size: r.size,
                        })
                        .collect(),
                ),
                Node::Section(s, section @ (Section::Functions | Section::TriggerFunctions)) => {
                    Data::Routines(
                        session
                            .load_routines(s)
                            .await?
                            .into_iter()
                            .filter(|r| r.is_trigger == (*section == Section::TriggerFunctions))
                            .map(|r| RoutineEntry {
                                object: ObjectRef::routine(id, r.identity),
                                arguments: r.arguments,
                                return_type: r.return_type,
                            })
                            .collect(),
                    )
                }
                Node::Relation(..) => unreachable!("display-only folder"),
            })
        },
    )
    .await
}
