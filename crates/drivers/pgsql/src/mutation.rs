pub use rsql_driver::edit::{MutationKind, RowMutation};

pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
