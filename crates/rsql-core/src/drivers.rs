//! The database drivers this build knows about. A new driver is one more entry in `ALL`.

use rsql_driver::driver::Driver;

use crate::Error;

static PGSQL: rsql_pgsql::session::PgDriver = rsql_pgsql::session::PgDriver;

static ALL: &[&dyn Driver] = &[&PGSQL];

pub fn all() -> &'static [&'static dyn Driver] {
    ALL
}

/// The driver stored as `id` in a profile's `driver` column.
pub fn find(id: &str) -> Result<&'static dyn Driver, Error> {
    ALL.iter()
        .copied()
        .find(|driver| driver.id() == id)
        .ok_or_else(|| Error::ConnectionFailed(format!("Unsupported database driver \"{id}\".")))
}
