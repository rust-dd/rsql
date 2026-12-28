use super::*;

#[test]
fn unencrypted_key_loads_without_password() {
    let dir = TempDir::new().unwrap();
    let (path, expected) = write_ed25519_key(&dir, "id_ed25519");

    let loaded = keys::load_secret_key(expand_key_path(&format!("{} ", path.display())), None)
        .expect("load unencrypted key from a path with trailing whitespace");
    assert_eq!(
        loaded.public_key().fingerprint(HashAlg::Sha256),
        expected.public_key().fingerprint(HashAlg::Sha256)
    );
}

#[test]
fn expand_key_path_expands_tilde_prefix() {
    let home = Path::new("/Users/tester");
    assert_eq!(
        expand_key_path_with_home("~/.ssh/id_rsa", Some(home)),
        PathBuf::from("/Users/tester/.ssh/id_rsa")
    );
    assert_eq!(
        expand_key_path_with_home("~", Some(home)),
        PathBuf::from("/Users/tester")
    );
    assert_eq!(
        expand_key_path_with_home("/abs/path/id_rsa", Some(home)),
        PathBuf::from("/abs/path/id_rsa")
    );
    assert_eq!(
        expand_key_path_with_home("~other/.ssh/id_rsa", Some(home)),
        PathBuf::from("~other/.ssh/id_rsa")
    );
    assert_eq!(
        expand_key_path_with_home("~/.ssh/id_rsa", None),
        PathBuf::from("~/.ssh/id_rsa")
    );
    assert_eq!(
        expand_key_path_with_home(" ~/.ssh/id_rsa \n", Some(home)),
        PathBuf::from("/Users/tester/.ssh/id_rsa"),
        "pasted paths keep their surrounding whitespace"
    );
}

#[tokio::test]
async fn key_file_only_success_skips_password_methods() {
    let dir = TempDir::new().unwrap();
    let (path, key) = write_ed25519_key(&dir, "id_ed25519");
    let expected_fp = FakeAuthSession::fingerprint_of(key.public_key());

    let mut session = FakeAuthSession::default();
    session.pubkey_results.push_back(Ok(AuthResult::Success));

    let request = AuthRequest {
        user: "ubuntu",
        password: None,
        key_path: Some(key_path_str(&path)),
        default_identity_paths: &[],
    };
    let diag = SshDiagnostics::enabled();

    authenticate(&mut session, &request, &diag)
        .await
        .expect("key-only auth should succeed");

    assert_eq!(
        session.calls,
        vec![RecordedCall::PublicKey {
            fingerprint: expected_fp,
            hash_alg: None,
        }]
    );
    let log = diag.render().unwrap();
    assert!(!log.contains("Password"));
    assert!(!log.contains("Keyboard-interactive"));
}

#[tokio::test]
async fn encrypted_key_without_passphrase_reports_specific_failure() {
    let dir = TempDir::new().unwrap();
    let passphrase = "secret-key-passphrase-xyz";
    let (path, _) = write_encrypted_ed25519_key(&dir, "id_locked", passphrase);
    let agent_key = make_agent_key();

    let mut session = FakeAuthSession {
        agent_source: AgentKeySource::Identities(vec![agent_key]),
        ..Default::default()
    };
    session
        .agent_results
        .push_back(Ok(AgentAuthOutcome::Auth(AuthResult::Success)));

    let request = AuthRequest {
        user: "ubuntu",
        password: None,
        key_path: Some(key_path_str(&path)),
        default_identity_paths: &[],
    };
    let diag = SshDiagnostics::enabled();

    authenticate(&mut session, &request, &diag)
        .await
        .expect("should fall back to agent after encrypted key fails");

    assert!(
        !session
            .calls
            .iter()
            .any(|call| matches!(call, RecordedCall::PublicKey { .. })),
        "unusable encrypted key must not be offered"
    );
    let log = diag.render().unwrap();
    assert!(!log.contains(passphrase));
    assert!(
        log.contains("key is encrypted and no passphrase was provided"),
        "{log}"
    );
}

#[tokio::test]
async fn wrong_key_falls_back_to_password() {
    let dir = TempDir::new().unwrap();
    let (path, key) = write_ed25519_key(&dir, "id_wrong");
    let fp = FakeAuthSession::fingerprint_of(key.public_key());

    let mut session = FakeAuthSession::default();
    session
        .pubkey_results
        .push_back(Ok(FakeAuthSession::failure(&[MethodKind::Password], false)));
    session.password_results.push_back(Ok(AuthResult::Success));

    let request = AuthRequest {
        user: "ubuntu",
        password: Some("ssh-pass-secret"),
        key_path: Some(key_path_str(&path)),
        default_identity_paths: &[],
    };
    let diag = SshDiagnostics::enabled();

    authenticate(&mut session, &request, &diag)
        .await
        .expect("password fallback should succeed");

    assert_eq!(
        session.calls,
        vec![
            RecordedCall::PublicKey {
                fingerprint: fp,
                hash_alg: None,
            },
            RecordedCall::Password,
        ]
    );
    assert!(!diag.render().unwrap().contains("ssh-pass-secret"));
}

#[tokio::test]
async fn rsa_key_uses_best_server_hash() {
    let dir = TempDir::new().unwrap();
    let (path, key) = write_rsa_key(&dir, "id_rsa");
    let fp = FakeAuthSession::fingerprint_of(key.public_key());

    let cases = [
        (
            Some(Some(HashAlg::Sha512)),
            Some(HashAlg::Sha512),
            "rsa-sha2-512",
        ),
        (
            Some(Some(HashAlg::Sha256)),
            Some(HashAlg::Sha256),
            "rsa-sha2-256",
        ),
        (Some(None), None, "ssh-rsa"),
        (None, None, "rsa"),
    ];

    for (advertised, expected_hash, expected_label) in cases {
        let mut session = FakeAuthSession {
            rsa_hash: Ok(advertised),
            ..Default::default()
        };
        session.pubkey_results.push_back(Ok(AuthResult::Success));

        let request = AuthRequest {
            user: "ubuntu",
            password: None,
            key_path: Some(key_path_str(&path)),
            default_identity_paths: &[],
        };
        let diag = SshDiagnostics::enabled();

        authenticate(&mut session, &request, &diag)
            .await
            .expect("rsa key auth should succeed");

        assert_eq!(
            session.calls,
            vec![
                RecordedCall::BestRsaHash,
                RecordedCall::PublicKey {
                    fingerprint: fp.clone(),
                    hash_alg: expected_hash,
                },
            ],
            "unexpected calls for advertised={advertised:?}"
        );
        let log = diag.render().unwrap().to_lowercase();
        assert!(
            log.contains(expected_label),
            "expected '{expected_label}' in log: {log}"
        );
    }
}

#[tokio::test]
async fn agent_identities_are_tried_after_explicit_key() {
    let dir = TempDir::new().unwrap();
    let (explicit_path, explicit_key) = write_ed25519_key(&dir, "explicit");
    let (default_path, _default_key) = write_ed25519_key(&dir, "id_ed25519");
    let agent_key = make_agent_key();
    let explicit_fp = FakeAuthSession::fingerprint_of(explicit_key.public_key());
    let agent_fp = FakeAuthSession::fingerprint_of(&agent_key.public_key());

    let mut session = FakeAuthSession {
        agent_source: AgentKeySource::Identities(vec![agent_key]),
        ..Default::default()
    };
    session
        .pubkey_results
        .push_back(Ok(FakeAuthSession::failure(
            &[MethodKind::PublicKey],
            false,
        )));
    session
        .agent_results
        .push_back(Ok(AgentAuthOutcome::Auth(AuthResult::Success)));

    let defaults = [default_path];
    let request = AuthRequest {
        user: "ubuntu",
        password: None,
        key_path: Some(key_path_str(&explicit_path)),
        default_identity_paths: &defaults,
    };
    let diag = SshDiagnostics::enabled();

    authenticate(&mut session, &request, &diag)
        .await
        .expect("agent fallback should succeed");

    assert_eq!(
        session.calls,
        vec![
            RecordedCall::PublicKey {
                fingerprint: explicit_fp,
                hash_alg: None,
            },
            RecordedCall::AgentList,
            RecordedCall::AgentKey {
                fingerprint: agent_fp,
                hash_alg: None,
            },
        ]
    );
}

#[tokio::test]
async fn unavailable_agent_falls_back_to_default_identity() {
    let dir = TempDir::new().unwrap();
    let (id_ed25519_path, id_ed25519_key) = write_ed25519_key(&dir, "id_ed25519");
    let (id_ecdsa_path, _) = write_ed25519_key(&dir, "id_ecdsa");
    let fp = FakeAuthSession::fingerprint_of(id_ed25519_key.public_key());

    let mut session = FakeAuthSession::default();
    session.pubkey_results.push_back(Ok(AuthResult::Success));

    let defaults = [id_ed25519_path, id_ecdsa_path];
    let request = AuthRequest {
        user: "ubuntu",
        password: None,
        key_path: None,
        default_identity_paths: &defaults,
    };
    let diag = SshDiagnostics::enabled();

    authenticate(&mut session, &request, &diag)
        .await
        .expect("default identity fallback should succeed");

    assert_eq!(
        session.calls,
        vec![
            RecordedCall::AgentList,
            RecordedCall::PublicKey {
                fingerprint: fp,
                hash_alg: None,
            },
        ]
    );
}

#[tokio::test]
async fn password_is_tried_before_default_identities() {
    let dir = TempDir::new().unwrap();
    let (default_path, default_key) = write_ed25519_key(&dir, "id_ed25519");
    let fp = FakeAuthSession::fingerprint_of(default_key.public_key());
    let defaults = [default_path];

    // The password is what the user typed, so it goes out before any key
    // that RSQL found on its own.
    let mut session = FakeAuthSession::default();
    session
        .pubkey_results
        .push_back(Ok(FakeAuthSession::failure(
            &[MethodKind::PublicKey],
            false,
        )));
    session.password_results.push_back(Ok(AuthResult::Success));
    let request = AuthRequest {
        user: "ubuntu",
        password: Some("typed-password"),
        key_path: None,
        default_identity_paths: &defaults,
    };
    authenticate(&mut session, &request, &SshDiagnostics::disabled())
        .await
        .expect("password should succeed");
    assert_eq!(session.calls, vec![RecordedCall::Password]);

    // A rejected password hands over to the keys RSQL found.
    let mut session = FakeAuthSession::default();
    session
        .password_results
        .push_back(Ok(FakeAuthSession::failure(
            &[MethodKind::PublicKey],
            false,
        )));
    session.pubkey_results.push_back(Ok(AuthResult::Success));
    let request = AuthRequest {
        user: "ubuntu",
        password: Some("typed-password"),
        key_path: None,
        default_identity_paths: &defaults,
    };
    authenticate(&mut session, &request, &SshDiagnostics::disabled())
        .await
        .expect("default key should succeed after a rejected password");
    assert_eq!(
        session.calls,
        vec![
            RecordedCall::Password,
            RecordedCall::AgentList,
            RecordedCall::PublicKey {
                fingerprint: fp,
                hash_alg: None,
            },
        ]
    );
}

#[tokio::test]
async fn duplicate_agent_and_default_keys_are_attempted_once() {
    let dir = TempDir::new().unwrap();
    let (default_path, key) = write_ed25519_key(&dir, "id_ed25519");
    let fp = FakeAuthSession::fingerprint_of(key.public_key());
    let same_agent_key = AgentIdentity::PublicKey {
        key: key.public_key().clone(),
        comment: "duplicate".into(),
    };

    let mut session = FakeAuthSession {
        agent_source: AgentKeySource::Identities(vec![same_agent_key]),
        ..Default::default()
    };
    session
        .agent_results
        .push_back(Ok(AgentAuthOutcome::Auth(FakeAuthSession::failure(
            &[MethodKind::PublicKey],
            false,
        ))));

    let defaults = [default_path];
    let request = AuthRequest {
        user: "ubuntu",
        password: None,
        key_path: None,
        default_identity_paths: &defaults,
    };
    let diag = SshDiagnostics::enabled();

    let err = authenticate(&mut session, &request, &diag)
        .await
        .expect_err("should fail after single attempt");
    let key_attempts = session
        .calls
        .iter()
        .filter(|call| {
            matches!(
                call,
                RecordedCall::AgentKey { fingerprint, .. }
                    | RecordedCall::PublicKey { fingerprint, .. }
                    if fingerprint == &fp
            )
        })
        .count();
    assert_eq!(key_attempts, 1, "duplicate key must only be attempted once");
    assert!(!err.is_empty());
}

#[tokio::test]
async fn public_key_identity_cap_is_enforced() {
    let identities: Vec<AgentIdentity> = (0..(MAX_PUBLIC_KEY_IDENTITIES + 5))
        .map(|_| make_agent_key())
        .collect();

    let mut session = FakeAuthSession {
        agent_source: AgentKeySource::Identities(identities),
        ..Default::default()
    };
    for _ in 0..(MAX_PUBLIC_KEY_IDENTITIES + 5) {
        session
            .agent_results
            .push_back(Ok(AgentAuthOutcome::Auth(FakeAuthSession::failure(
                &[MethodKind::PublicKey],
                false,
            ))));
    }

    let request = AuthRequest {
        user: "ubuntu",
        password: None,
        key_path: None,
        default_identity_paths: &[],
    };
    let diag = SshDiagnostics::enabled();

    let _ = authenticate(&mut session, &request, &diag)
        .await
        .expect_err("all capped identities rejected");

    let agent_attempts = session
        .calls
        .iter()
        .filter(|call| matches!(call, RecordedCall::AgentKey { .. }))
        .count();
    assert_eq!(agent_attempts, MAX_PUBLIC_KEY_IDENTITIES);
    let log = diag.render().unwrap().to_lowercase();
    assert!(
        log.contains("5") && (log.contains("skipped") || log.contains("untried")),
        "expected remaining count diagnostic in log: {log}"
    );
}
