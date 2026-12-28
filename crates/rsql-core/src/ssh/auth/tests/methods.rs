use super::*;

#[tokio::test]
async fn password_rejection_falls_back_to_keyboard_interactive() {
    let secret_password = "keyboard-interactive-secret-value";
    let mut session = FakeAuthSession::default();
    session
        .password_results
        .push_back(Ok(FakeAuthSession::failure(
            &[MethodKind::KeyboardInteractive],
            false,
        )));
    session.ki_start_result = Some(Ok(KeyboardInteractiveAuthResponse::InfoRequest {
        name: "Auth".into(),
        instructions: "Enter password".into(),
        prompts: vec![Prompt {
            prompt: "Password:".into(),
            echo: false,
        }],
    }));
    session
        .ki_respond_results
        .push_back(Ok(KeyboardInteractiveAuthResponse::Success));

    let request = AuthRequest {
        user: "ubuntu",
        password: Some(secret_password),
        key_path: None,
        default_identity_paths: &[],
    };
    let diag = SshDiagnostics::enabled();

    authenticate(&mut session, &request, &diag)
        .await
        .expect("keyboard-interactive fallback should succeed");

    assert_eq!(
        session.calls,
        vec![
            RecordedCall::Password,
            RecordedCall::KeyboardInteractiveStart,
            RecordedCall::KeyboardInteractiveRespond {
                answers: vec![secret_password.to_string()],
            },
        ]
    );
    assert!(!diag.render().unwrap().contains(secret_password));
}

#[tokio::test]
async fn keyboard_interactive_rejects_unsupported_echo_prompts() {
    let secret_password = "must-not-be-sent-on-echo";
    let mut session = FakeAuthSession::default();
    session
        .password_results
        .push_back(Ok(FakeAuthSession::failure(
            &[MethodKind::KeyboardInteractive],
            false,
        )));
    session.ki_start_result = Some(Ok(KeyboardInteractiveAuthResponse::InfoRequest {
        name: "OTP".into(),
        instructions: "Enter verification code".into(),
        prompts: vec![Prompt {
            prompt: "Code:".into(),
            echo: true,
        }],
    }));

    let request = AuthRequest {
        user: "ubuntu",
        password: Some(secret_password),
        key_path: None,
        default_identity_paths: &[],
    };
    let diag = SshDiagnostics::enabled();

    let err = authenticate(&mut session, &request, &diag)
        .await
        .expect_err("echoed prompt must not be answered automatically");

    assert!(
        session
            .calls
            .contains(&RecordedCall::KeyboardInteractiveRespond {
                answers: vec![String::new()],
            }),
        "the exchange must end with an empty answer: {:?}",
        session.calls
    );
    assert!(!err.contains(secret_password));
    assert!(!diag.render().unwrap().contains(secret_password));
    assert!(err.contains("keyboard-interactive: skipped ("), "{err}");
}

#[tokio::test]
async fn keyboard_interactive_sends_password_only_to_password_prompts() {
    let secret_password = "must-not-be-sent-as-token";
    let mut session = FakeAuthSession::default();
    session
        .password_results
        .push_back(Ok(FakeAuthSession::failure(
            &[MethodKind::KeyboardInteractive],
            false,
        )));
    session.ki_start_result = Some(Ok(KeyboardInteractiveAuthResponse::InfoRequest {
        name: "MFA".into(),
        instructions: "Enter your token".into(),
        prompts: vec![Prompt {
            prompt: "Token:".into(),
            echo: false,
        }],
    }));

    let request = AuthRequest {
        user: "ubuntu",
        password: Some(secret_password),
        key_path: None,
        default_identity_paths: &[],
    };
    let diag = SshDiagnostics::enabled();

    let err = authenticate(&mut session, &request, &diag)
        .await
        .expect_err("a token prompt must not be answered with the password");

    assert!(
        session
            .calls
            .contains(&RecordedCall::KeyboardInteractiveRespond {
                answers: vec![String::new()],
            }),
        "the exchange must end with an empty answer: {:?}",
        session.calls
    );
    assert!(err.contains("keyboard-interactive: skipped ("), "{err}");
    assert!(!err.contains(secret_password));
    assert!(!diag.render().unwrap().contains(secret_password));
}

#[tokio::test]
async fn keyboard_interactive_round_limit_is_enforced() {
    let mut session = FakeAuthSession::default();
    session
        .password_results
        .push_back(Ok(FakeAuthSession::failure(
            &[MethodKind::KeyboardInteractive],
            false,
        )));
    session.ki_start_result = Some(Ok(KeyboardInteractiveAuthResponse::InfoRequest {
        name: "Challenge".into(),
        instructions: "".into(),
        prompts: vec![Prompt {
            prompt: "Password:".into(),
            echo: false,
        }],
    }));
    for _ in 0..(MAX_KEYBOARD_INTERACTIVE_ROUNDS + 3) {
        session
            .ki_respond_results
            .push_back(Ok(KeyboardInteractiveAuthResponse::InfoRequest {
                name: "Challenge".into(),
                instructions: "".into(),
                prompts: vec![Prompt {
                    prompt: "Password:".into(),
                    echo: false,
                }],
            }));
    }

    let request = AuthRequest {
        user: "ubuntu",
        password: Some("pw-secret"),
        key_path: None,
        default_identity_paths: &[],
    };
    let diag = SshDiagnostics::enabled();

    let err = authenticate(&mut session, &request, &diag)
        .await
        .expect_err("round limit should stop keyboard-interactive");

    let rounds = session
        .calls
        .iter()
        .filter(|call| matches!(call, RecordedCall::KeyboardInteractiveRespond { .. }))
        .count();
    assert_eq!(rounds, MAX_KEYBOARD_INTERACTIVE_ROUNDS);
    let password_sent = session
        .calls
        .iter()
        .filter(|call| {
            **call
                == RecordedCall::KeyboardInteractiveRespond {
                    answers: vec!["pw-secret".to_string()],
                }
        })
        .count();
    assert_eq!(password_sent, 1, "a repeated prompt must not get it again");
    assert!(
        err.contains("keyboard-interactive: stopped after 8 rounds"),
        "{err}"
    );
    assert!(!diag.render().unwrap().contains("pw-secret"));
}

#[tokio::test]
async fn partial_success_requires_another_method() {
    let dir = TempDir::new().unwrap();
    let (path, _) = write_ed25519_key(&dir, "id_partial");

    let mut session = FakeAuthSession::default();
    session
        .pubkey_results
        .push_back(Ok(FakeAuthSession::failure(&[MethodKind::Password], true)));
    session.password_results.push_back(Ok(AuthResult::Success));

    let request = AuthRequest {
        user: "ubuntu",
        password: Some("second-factor-pass"),
        key_path: Some(key_path_str(&path)),
        default_identity_paths: &[],
    };
    let diag = SshDiagnostics::enabled();

    authenticate(&mut session, &request, &diag)
        .await
        .expect("second method after partial success should succeed");

    assert!(session.calls.contains(&RecordedCall::Password));
    assert!(diag.render().unwrap().to_lowercase().contains("partial"));
}

#[tokio::test]
async fn transport_error_stops_attempts_and_preserves_history() {
    let dir = TempDir::new().unwrap();
    let (path, _) = write_ed25519_key(&dir, "id_first");

    let mut session = FakeAuthSession::default();
    session
        .pubkey_results
        .push_back(Err(russh::Error::Disconnect));
    session.password_results.push_back(Ok(AuthResult::Success));

    let request = AuthRequest {
        user: "ubuntu",
        password: Some("should-not-be-tried"),
        key_path: Some(key_path_str(&path)),
        default_identity_paths: &[],
    };
    let diag = SshDiagnostics::enabled();

    let err = authenticate(&mut session, &request, &diag)
        .await
        .expect_err("transport error must abort immediately");

    assert!(!session.calls.contains(&RecordedCall::Password));
    assert!(err.contains(": session error ("), "{err}");
    assert!(
        !err.is_empty() && !err.contains("should-not-be-tried"),
        "error should retain history without leaking secret: {}",
        err
    );
}

#[tokio::test]
async fn all_methods_exhausted_error_names_each_attempt() {
    let dir = TempDir::new().unwrap();
    let (path, _) = write_ed25519_key(&dir, "id_exhausted");
    let agent_key = make_agent_key();
    let secret_password = "exhausted-secret-password";

    let mut session = FakeAuthSession {
        agent_source: AgentKeySource::Identities(vec![agent_key]),
        ..Default::default()
    };
    session
        .pubkey_results
        .push_back(Ok(FakeAuthSession::failure(
            &[MethodKind::PublicKey, MethodKind::Password],
            false,
        )));
    session
        .agent_results
        .push_back(Ok(AgentAuthOutcome::Auth(FakeAuthSession::failure(
            &[MethodKind::Password, MethodKind::KeyboardInteractive],
            false,
        ))));
    session
        .password_results
        .push_back(Ok(FakeAuthSession::failure(
            &[MethodKind::KeyboardInteractive],
            false,
        )));
    session.ki_start_result = Some(Ok(FakeAuthSession::ki_failure(&[], false)));

    let request = AuthRequest {
        user: "ubuntu",
        password: Some(secret_password),
        key_path: Some(key_path_str(&path)),
        default_identity_paths: &[],
    };
    let diag = SshDiagnostics::enabled();

    let err = authenticate(&mut session, &request, &diag)
        .await
        .expect_err("all methods exhausted");
    let msg = err.to_lowercase();
    assert!(msg.contains("id_exhausted"), "missing explicit key: {msg}");
    assert!(msg.contains("agent"), "missing agent outcome: {msg}");
    assert!(msg.contains("password"), "missing password outcome: {msg}");
    assert!(
        msg.contains("keyboard-interactive"),
        "missing keyboard-interactive outcome: {msg}"
    );
    assert!(!err.contains(secret_password));
}

#[tokio::test]
async fn no_available_credentials_returns_actionable_error() {
    let mut session = FakeAuthSession::default();
    let request = AuthRequest {
        user: "ubuntu",
        password: None,
        key_path: None,
        default_identity_paths: &[],
    };
    let diag = SshDiagnostics::disabled();

    let err = authenticate(&mut session, &request, &diag)
        .await
        .expect_err("no credentials should fail");
    let msg = err.to_lowercase();
    assert!(
        msg.contains("debug"),
        "expected error to direct user to debug logging: {msg}"
    );
    assert_eq!(diag.render(), None);
}
