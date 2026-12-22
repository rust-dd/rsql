use std::future::Future;

use rsql_core::{
    ApplicationServices, Error,
    catalog::{relation::StructureMetadata, routine::RoutineMetadata},
    properties::ObjectStats,
};

pub use rsql_core::object::{ObjectId, ObjectKind, ObjectRef};

/// An element key that is the id itself when the driver issued a number.
pub fn element_key(id: &ObjectId) -> usize {
    match id {
        ObjectId::Number(value) => *value as usize,
        ObjectId::Name(name) => {
            let mut hasher = std::hash::DefaultHasher::new();
            std::hash::Hash::hash(name, &mut hasher);
            std::hash::Hasher::finish(&hasher) as usize
        }
    }
}

#[derive(Debug, Clone)]
pub struct RoutineDetails {
    pub routine: RoutineMetadata,
    pub properties: ObjectStats,
    pub definition: String,
}

fn changed() -> Error {
    Error::QueryFailed("Object identity changed; refresh the catalog".into())
}

/// Reads one catalog snapshot. The existing service owns checkout, route and cancellation.
pub async fn load_structure(
    services: &ApplicationServices,
    object: &ObjectRef,
    cancelled: impl Future<Output = ()>,
) -> Result<StructureMetadata, Error> {
    services
        .run_metadata(&object.project, cancelled, async |session| {
            session.begin_snapshot().await?;
            let relation = session.load_relation(&object.schema, &object.name).await?;
            if ObjectRef::relation(&object.project, relation) != *object {
                return Err(changed());
            }
            if !session.owns_relation(&object.id).await? {
                return Err(Error::QueryFailed(
                    "A complete structure editing baseline requires table ownership.".into(),
                ));
            }
            let structure = session.load_structure(&object.schema, &object.name).await?;
            session.commit_snapshot().await?;
            Ok(structure)
        })
        .await
}

pub async fn load_routine(
    services: &ApplicationServices,
    object: &ObjectRef,
    cancelled: impl Future<Output = ()>,
) -> Result<RoutineDetails, Error> {
    let identity = object.routine_identity.as_ref().ok_or_else(changed)?;
    services
        .run_metadata(&object.project, cancelled, async |session| {
            session.begin_snapshot().await?;
            let routine = session.resolve_routine(identity).await?;
            if ObjectRef::routine(&object.project, routine.identity.clone()) != *object {
                return Err(changed());
            }
            let properties = session.load_routine_info(identity).await?;
            let definition = session.generate_routine_ddl(identity).await?;
            session.commit_snapshot().await?;
            Ok(RoutineDetails {
                routine,
                properties,
                definition,
            })
        })
        .await
}

pub mod properties;
