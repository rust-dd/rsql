use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use russh::MethodKind;
use russh::keys::{HashAlg, PublicKey};

pub(crate) const MAX_EVENTS: usize = 256;
pub(crate) const MAX_BYTES: usize = 64 * 1024;
pub(crate) const TRUNCATION_MARKER: &str = "... (SSH debug log truncated)";

/// Optional per-attempt collector for ordered, bounded SSH diagnostic events.
#[derive(Clone, Default)]
pub(crate) struct SshDiagnostics {
    inner: Option<Arc<DiagnosticsState>>,
}

struct DiagnosticsState {
    started: Instant,
    events: Mutex<EventBuffer>,
}

struct EventBuffer {
    lines: Vec<String>,
    bytes: usize,
    truncated: bool,
}

impl SshDiagnostics {
    pub(crate) fn enabled() -> Self {
        Self {
            inner: Some(Arc::new(DiagnosticsState {
                started: Instant::now(),
                events: Mutex::new(EventBuffer {
                    lines: Vec::new(),
                    bytes: 0,
                    truncated: false,
                }),
            })),
        }
    }

    pub(crate) fn disabled() -> Self {
        Self::default()
    }

    /// Appends a line with the time since the collector was created. A
    /// disabled collector drops the message.
    pub(crate) fn record(&self, message: impl AsRef<str>) {
        let Some(state) = self.inner.as_ref() else {
            return;
        };
        let elapsed = state.started.elapsed();
        push_event(state, elapsed, message.as_ref());
    }

    pub(crate) fn render(&self) -> Option<String> {
        let state = self.inner.as_ref()?;
        // A panic elsewhere in the process can poison the lock; the lines it
        // guards are still valid, so recover them instead of panicking too.
        let buffer = state.events.lock().unwrap_or_else(PoisonError::into_inner);
        let mut output = buffer.lines.join("\n");
        if buffer.truncated {
            if !output.is_empty() {
                output.push('\n');
            }
            output.push_str(TRUNCATION_MARKER);
        }
        Some(output)
    }
}

fn push_event(state: &DiagnosticsState, elapsed: Duration, message: &str) {
    let line = format_elapsed(elapsed, message);
    let mut buffer = state.events.lock().unwrap_or_else(PoisonError::into_inner);
    if buffer.truncated {
        return;
    }
    let separator = usize::from(!buffer.lines.is_empty());
    let next_bytes = buffer.bytes.saturating_add(separator + line.len());
    if buffer.lines.len() >= MAX_EVENTS || next_bytes > MAX_BYTES {
        buffer.truncated = true;
        return;
    }
    buffer.bytes = next_bytes;
    buffer.lines.push(line);
}

pub(crate) fn format_elapsed(elapsed: Duration, message: &str) -> String {
    format!("[+{}ms] {message}", elapsed.as_millis())
}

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

pub(crate) fn format_fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_enforce_event_limit_with_single_truncation_marker() {
        let diag = SshDiagnostics::enabled();
        for index in 0..(MAX_EVENTS + 40) {
            diag.record(format!("event {index}"));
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
            diag.record(format!("chunk-{index}-{multibyte}"));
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
}
