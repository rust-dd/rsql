mod keys;
mod prompts;
mod report;
mod runner;
mod session;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

pub(crate) use keys::default_identity_paths;
pub(crate) use report::AuthError;
pub(crate) use session::{AuthSession, RusshAuthSession};

use super::diagnostics::SshDiagnostics;
use runner::{AuthRunner, Step};

const MAX_PUBLIC_KEY_IDENTITIES: usize = 16;
const MAX_KEYBOARD_INTERACTIVE_ROUNDS: usize = 8;

pub(crate) struct AuthRequest<'a> {
    pub user: &'a str,
    pub password: Option<&'a str>,
    pub key_path: Option<&'a str>,
    pub default_identity_paths: &'a [PathBuf],
}

pub(crate) async fn authenticate<S: AuthSession>(
    session: &mut S,
    request: &AuthRequest<'_>,
    diagnostics: &SshDiagnostics,
) -> Result<(), AuthError> {
    let mut runner = AuthRunner::new(session, request, diagnostics);
    loop {
        match runner.run_methods().await? {
            Step::LoggedIn => return Ok(()),
            // The server may now accept a method it refused as a first factor.
            Step::Partial => runner.restart(),
            Step::Rejected => return Err(runner.into_error()),
        }
    }
}
