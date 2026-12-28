use russh::MethodSet;

use crate::ssh::diagnostics::format_methods;

/// Why SSH authentication failed, as one sentence per attempted method.
pub(crate) type AuthError = String;

/// One method that did not get the user in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AuthAttempt {
    KeyUnusable {
        source: String,
        reason: String,
    },
    KeySkipped {
        source: String,
        reason: String,
    },
    AgentUnavailable {
        reason: String,
    },
    AgentSignFailed {
        fingerprint: String,
        reason: String,
    },
    MethodSkipped {
        method: &'static str,
        reason: String,
    },
    Rejected {
        method: String,
        partial_success: bool,
        remaining_methods: MethodSet,
    },
    KeyboardInteractiveRoundLimit {
        max_rounds: usize,
    },
    TransportError {
        stage: String,
        reason: String,
    },
}

pub(super) fn rejection_details(partial_success: bool, remaining_methods: &MethodSet) -> String {
    let mut parts = Vec::<String>::new();
    if partial_success {
        parts.push("partial success; additional method required".to_string());
    }
    if !remaining_methods.is_empty() {
        parts.push(format!(
            "server allows: {}",
            format_methods(remaining_methods)
        ));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("; {}", parts.join("; "))
    }
}

/// One clause of the failure message for `attempt`.
fn summarize_attempt(attempt: &AuthAttempt) -> String {
    match attempt {
        AuthAttempt::KeyUnusable { source, reason } => {
            format!("key {source}: unusable ({reason})")
        }
        AuthAttempt::KeySkipped { source, reason } => {
            format!("key {source}: skipped ({reason})")
        }
        AuthAttempt::AgentUnavailable { reason } => format!("agent: unavailable ({reason})"),
        AuthAttempt::AgentSignFailed {
            fingerprint,
            reason,
        } => format!("agent key {fingerprint}: signing failed ({reason})"),
        AuthAttempt::MethodSkipped { method, reason } => format!("{method}: skipped ({reason})"),
        AuthAttempt::Rejected {
            method,
            partial_success,
            remaining_methods,
        } => {
            let details = rejection_details(*partial_success, remaining_methods);
            format!("{method}: rejected{details}")
        }
        AuthAttempt::KeyboardInteractiveRoundLimit { max_rounds } => {
            format!("keyboard-interactive: stopped after {max_rounds} rounds")
        }
        AuthAttempt::TransportError { stage, reason } => {
            format!("{stage}: session error ({reason})")
        }
    }
}

/// The error shown when no method got the user in.
pub(super) fn build_auth_error(attempts: &[AuthAttempt]) -> AuthError {
    let nothing_to_try = attempts
        .iter()
        .all(|attempt| matches!(attempt, AuthAttempt::AgentUnavailable { .. }));
    if nothing_to_try {
        return "SSH authentication failed: no authentication method succeeded (no key file, agent identity, default identity, or password available). Enable Debug SSH session and run Test Connection for details.".to_string();
    }
    let details = attempts
        .iter()
        .map(summarize_attempt)
        .collect::<Vec<_>>()
        .join("; ");
    format!("SSH authentication failed: {details}")
}
