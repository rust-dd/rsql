use rsql_driver::object::ObjectId;

/// Reads back the PostgreSQL oid inside an id this driver issued.
pub trait Oid {
    fn oid(&self) -> u32;
}

impl Oid for ObjectId {
    /// Any other id yields InvalidOid, which matches no catalog row.
    fn oid(&self) -> u32 {
        match self {
            ObjectId::Number(value) => u32::try_from(*value).unwrap_or(0),
            ObjectId::Name(_) => 0,
        }
    }
}

pub fn ids(oids: Vec<u32>) -> Vec<ObjectId> {
    oids.into_iter().map(ObjectId::from).collect()
}
