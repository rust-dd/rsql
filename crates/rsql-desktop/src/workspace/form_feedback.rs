use super::{Operation, SharedString, toast::Toast};
use rsql_desktop::{
    connection::ConnectionProfile,
    profile_service::{Challenge, RouteReply},
};
use std::{sync::Arc, time::Duration};

pub(super) enum Feedback {
    Success(Message),
    Error(Message),
}

impl Feedback {
    pub(super) fn error(text: impl Into<String>) -> Self {
        Self::Error(Message::new(text.into(), None))
    }

    pub(super) fn message(&self) -> &Message {
        match self {
            Self::Success(message) | Self::Error(message) => message,
        }
    }

    pub(super) fn ssh_log(&self) -> Option<&Arc<String>> {
        self.message().ssh_log.as_ref()
    }

    pub(super) fn connection_failed(&self, profile: &ConnectionProfile) -> Toast {
        Toast::error(format!("Connection failed: {}", profile.display_name()))
            .description(&self.message().preview)
            .lifetime(Duration::from_secs(10))
    }
}

pub(super) struct Message {
    pub(super) full: Arc<String>,
    pub(super) preview: SharedString,
    pub(super) ssh_log: Option<Arc<String>>,
}

impl Message {
    fn new(full: String, ssh_log: Option<Arc<String>>) -> Self {
        let preview = preview(&full);
        Self {
            full: Arc::new(full),
            preview,
            ssh_log,
        }
    }

    pub(super) fn can_copy(&self) -> bool {
        self.full.len() > MAX_INLINE_BYTES
    }
}

const MAX_INLINE_BYTES: usize = 2048;

pub(super) fn preview(text: &str) -> SharedString {
    if text.len() <= MAX_INLINE_BYTES {
        return SharedString::from(text);
    }
    let end = text.floor_char_boundary(MAX_INLINE_BYTES);
    format!("{}…", &text[..end]).into()
}

pub(super) enum Outcome {
    Connected,
    Trust(Challenge, Option<Arc<String>>),
    Feedback(Feedback),
}

fn sanitize_ssh_log(target: &ConnectionProfile, log: Option<String>) -> Option<Arc<String>> {
    log.filter(|text| !text.is_empty())
        .map(|text| Arc::new(target.safe_error(text)))
}

impl Outcome {
    pub(super) fn prepare(
        reply: RouteReply,
        target: &ConnectionProfile,
        op: Operation,
        retry: bool,
    ) -> Self {
        let ssh_log = sanitize_ssh_log(target, reply.ssh_log);
        match reply.result {
            Ok(_) if op == Operation::Connect => Self::Connected,
            Ok(version) => Self::Feedback(Feedback::Success(Message::new(version, ssh_log))),
            Err(error) => match Challenge::parse(&error) {
                Some(_) if retry => Self::Feedback(Feedback::Error(Message::new(
                    "SSH key verification failed after approval.".into(),
                    ssh_log,
                ))),
                Some(challenge) => Self::Trust(challenge, ssh_log),
                None => Self::Feedback(Feedback::Error(Message::new(
                    target.safe_error(error),
                    ssh_log,
                ))),
            },
        }
    }

    pub(super) fn error(text: impl Into<String>) -> Self {
        Self::Feedback(Feedback::error(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_profile() -> ConnectionProfile {
        ConnectionProfile {
            password: "db-secret-111".into(),
            ssh_password: "ssh-secret-222".into(),
            ..Default::default()
        }
    }

    fn sample_challenge_error() -> String {
        r#"SSH_HOST_KEY:{"id":"abc","host":"bastion.example.com","port":22,"fingerprint":"SHA256:xyz","previousFingerprint":null}"#.into()
    }

    #[test]
    fn successful_test_feedback_retains_sanitized_ssh_log() {
        let profile = sample_profile();
        let reply = RouteReply {
            result: Ok("PostgreSQL 17.0".into()),
            ssh_log: Some("connected with ssh-secret-222 and db-secret-111".into()),
        };

        let Outcome::Feedback(Feedback::Success(message)) =
            Outcome::prepare(reply, &profile, Operation::Test, false)
        else {
            panic!("expected success feedback");
        };
        let log = message.ssh_log.expect("ssh log should be retained");
        assert!(!log.contains("ssh-secret-222"));
        assert!(!log.contains("db-secret-111"));
        assert!(log.contains("connected with"));
    }

    #[test]
    fn failed_test_feedback_retains_sanitized_ssh_log() {
        let profile = sample_profile();
        let reply = RouteReply {
            result: Err("auth failed ssh-secret-222".into()),
            ssh_log: Some("password rejected ssh-secret-222".into()),
        };

        let Outcome::Feedback(Feedback::Error(message)) =
            Outcome::prepare(reply, &profile, Operation::Test, false)
        else {
            panic!("expected error feedback");
        };
        assert!(!message.full.contains("ssh-secret-222"));
        let log = message.ssh_log.expect("ssh log should be retained");
        assert!(!log.contains("ssh-secret-222"));
        assert!(log.contains("password rejected"));
    }

    #[test]
    fn host_key_challenge_retains_sanitized_ssh_log() {
        let profile = sample_profile();
        let reply = RouteReply {
            result: Err(sample_challenge_error()),
            ssh_log: Some("host key not trusted ssh-secret-222".into()),
        };

        let Outcome::Trust(challenge, ssh_log) =
            Outcome::prepare(reply, &profile, Operation::Test, false)
        else {
            panic!("expected host key trust challenge");
        };
        assert_eq!(challenge.host, "bastion.example.com");
        let log = ssh_log.expect("challenge ssh log should be retained");
        assert!(!log.contains("ssh-secret-222"));
        assert!(log.contains("host key not trusted"));
    }

    #[test]
    fn repeated_host_key_challenge_after_approval_keeps_verification_error_and_log() {
        let profile = sample_profile();
        let reply = RouteReply {
            result: Err(sample_challenge_error()),
            ssh_log: Some("retry host key rejected".into()),
        };

        let Outcome::Feedback(Feedback::Error(message)) =
            Outcome::prepare(reply, &profile, Operation::Test, true)
        else {
            panic!("expected verification failure feedback");
        };
        assert_eq!(
            message.full.as_str(),
            "SSH key verification failed after approval."
        );
        let log = message.ssh_log.expect("retry log should be retained");
        assert!(log.contains("retry host key rejected"));
    }

    #[test]
    fn normal_connect_has_no_ssh_log_and_still_returns_connected() {
        let profile = sample_profile();
        let reply = RouteReply {
            result: Ok("Connected".into()),
            ssh_log: None,
        };

        assert!(matches!(
            Outcome::prepare(reply, &profile, Operation::Connect, false),
            Outcome::Connected
        ));
    }

    #[test]
    fn empty_or_disabled_log_does_not_create_log_view_state() {
        let profile = sample_profile();
        for ssh_log in [None, Some(String::new())] {
            let reply = RouteReply {
                result: Ok("PostgreSQL 17.0".into()),
                ssh_log,
            };
            let Outcome::Feedback(Feedback::Success(message)) =
                Outcome::prepare(reply, &profile, Operation::Test, false)
            else {
                panic!("expected success feedback");
            };
            assert!(message.ssh_log.is_none());
        }
    }

    #[test]
    fn ssh_log_copy_identity_is_independent_from_main_result_identity() {
        let profile = sample_profile();
        let reply = RouteReply {
            result: Ok("PostgreSQL 17.0".into()),
            ssh_log: Some("PostgreSQL 17.0".into()),
        };

        let Outcome::Feedback(Feedback::Success(message)) =
            Outcome::prepare(reply, &profile, Operation::Test, false)
        else {
            panic!("expected success feedback");
        };
        let log = message.ssh_log.expect("ssh log should exist");
        assert!(!Arc::ptr_eq(&message.full, &log));
    }
}
