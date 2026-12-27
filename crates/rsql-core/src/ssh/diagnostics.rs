use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use russh::MethodKind;
use russh::keys::{HashAlg, PublicKey};

pub(crate) const MAX_EVENTS: usize = 256;
pub(crate) const MAX_BYTES: usize = 64 * 1024;
pub(crate) const TRUNCATION_MARKER: &str = "... (SSH debug log truncated)";

/// Optional per-attempt collector for ordered, bounded SSH diagnostic events.
#[derive(Clone, Default)]
#[allow(dead_code)]
pub(crate) struct SshDiagnostics {
    inner: Option<Arc<DiagnosticsState>>,
}

#[allow(dead_code)]
struct DiagnosticsState {
    started: Instant,
    events: Mutex<EventBuffer>,
}

#[allow(dead_code)]
struct EventBuffer {
    lines: Vec<String>,
    bytes: usize,
    truncated: bool,
}

#[allow(dead_code)]
impl SshDiagnostics {
    pub(crate) fn enabled() -> Self {
        todo!("implement SshDiagnostics::enabled in step 2/3")
    }

    pub(crate) fn disabled() -> Self {
        Self::default()
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.inner.is_some()
    }

    pub(crate) fn record(&self, _message: impl AsRef<str>) {
        todo!("implement SshDiagnostics::record in step 2/3")
    }

    #[cfg(test)]
    pub(crate) fn record_at(&self, _elapsed: Duration, _message: impl AsRef<str>) {
        todo!("implement SshDiagnostics::record_at in step 2/3")
    }

    pub(crate) fn render(&self) -> Option<String> {
        todo!("implement SshDiagnostics::render in step 2/3")
    }
}

#[allow(dead_code)]
pub(crate) fn format_elapsed(elapsed: Duration, message: &str) -> String {
    format!("[+{}ms] {message}", elapsed.as_millis())
}

#[allow(dead_code)]
pub(crate) fn format_methods(methods: &[MethodKind]) -> String {
    if methods.is_empty() {
        return "none".to_string();
    }
    methods
        .iter()
        .map(<&str>::from)
        .collect::<Vec<_>>()
        .join(", ")
}

#[allow(dead_code)]
pub(crate) fn format_fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_diagnostics_render_none_and_do_no_retention() {
        let diag = SshDiagnostics::disabled();
        assert!(!diag.is_enabled());
        diag.record("should not be stored");
        assert_eq!(diag.render(), None);
    }

    #[test]
    fn events_are_ordered_and_have_monotonic_elapsed_prefixes() {
        let diag = SshDiagnostics::enabled();
        diag.record_at(Duration::from_millis(0), "SSH connect started");
        diag.record_at(Duration::from_millis(12), "TCP session established");
        diag.record_at(Duration::from_millis(45), "Host key accepted");

        let rendered = diag.render().expect("enabled diagnostics should render");
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(
            lines,
            vec![
                "[+0ms] SSH connect started",
                "[+12ms] TCP session established",
                "[+45ms] Host key accepted",
            ]
        );
    }

    #[test]
    fn diagnostics_enforce_event_limit_with_single_truncation_marker() {
        let diag = SshDiagnostics::enabled();
        for index in 0..(MAX_EVENTS + 40) {
            diag.record_at(
                Duration::from_millis(index as u64),
                format!("event {index}"),
            );
        }

        let rendered = diag.render().expect("enabled diagnostics should render");
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(lines.len(), MAX_EVENTS + 1);
        assert_eq!(lines.last().copied(), Some(TRUNCATION_MARKER));
        assert_eq!(
            rendered.matches(TRUNCATION_MARKER).count(),
            1,
            "truncation marker should appear once"
        );
    }

    #[test]
    fn diagnostics_enforce_byte_limit_on_utf8_boundaries() {
        let diag = SshDiagnostics::enabled();
        let multibyte = "é".repeat(1024); // 2048 UTF-8 bytes per event
        for index in 0..64 {
            diag.record_at(
                Duration::from_millis(index),
                format!("chunk-{index}-{multibyte}"),
            );
        }

        let rendered = diag.render().expect("enabled diagnostics should render");
        assert!(rendered.ends_with(TRUNCATION_MARKER));
        let body = rendered
            .strip_suffix(TRUNCATION_MARKER)
            .unwrap()
            .trim_end_matches('\n');
        assert!(
            body.len() <= MAX_BYTES,
            "retained body {} exceeds MAX_BYTES {}",
            body.len(),
            MAX_BYTES
        );
        assert_eq!(rendered.matches(TRUNCATION_MARKER).count(), 1);
    }

    #[test]
    fn diagnostics_never_format_password_or_keyboard_response_fields() {
        let secret_password = "super-secret-ssh-password-12345";
        let secret_response = "secret-otp-response-67890";
        let diag = SshDiagnostics::enabled();
        let method_summary = format_methods(&[
            MethodKind::PublicKey,
            MethodKind::Password,
            MethodKind::KeyboardInteractive,
        ]);
        diag.record_at(
            Duration::from_millis(5),
            format!("Password rejected; server allows: {method_summary}"),
        );
        diag.record_at(
            Duration::from_millis(9),
            "Keyboard-interactive responded to 1 non-echo prompt",
        );

        let rendered = diag.render().expect("enabled diagnostics should render");
        assert!(!rendered.contains(secret_password));
        assert!(!rendered.contains(secret_response));
        assert!(rendered.contains("publickey, password, keyboard-interactive"));
    }
}
