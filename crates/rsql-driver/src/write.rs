use crate::Error;

#[derive(Debug)]
pub enum WriteOutcome<T> {
    Committed {
        value: T,
        cleanup_error: Option<Error>,
    },
    Failed(Error),
    Indeterminate(Error),
}
