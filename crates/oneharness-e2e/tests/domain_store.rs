//! Domain administration and decryption through the shipped CLI boundary.
use oneharness_core::io::{confidentiality::Domain, scratch::ScratchDir};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
fn binary() -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("oneharness{}", std::env::consts::EXE_SUFFIX))
}
fn cli(config: &Path, args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .arg("--config")
        .arg(config)
        .env_remove("ONEHARNESS_NO_CONFIG")
        .env_remove("ONEHARNESS_DOMAIN")
        .output()
        .unwrap()
}
/// `oneharness history show --domain hidden <id>`, read from inside `hidden`,
/// the only place a decrypting read is made.
fn read_inside(config: &Path, id: &str) -> Output {
    Command::new(binary())
        .args(["history", "show", "--domain", "hidden", id, "--config"])
        .arg(config)
        .env_remove("ONEHARNESS_NO_CONFIG")
        .env("ONEHARNESS_DOMAIN", "hidden")
        .output()
        .unwrap()
}
#[test]
fn sealed_history_honors_no_config_and_recovers_through_discovery() {
    // `--no-config` reads no file, so no domain is declared: a sealed read
    // under it is refused before the store is opened, even where discovery
    // from the working directory would have found the declaration.
    let scratch = ScratchDir::new("domain-cli-no-config").unwrap();
    let root = scratch.join("private");
    let key = root.join("key");
    let config_path = scratch.join("oneharness.toml");
    let config = format!(
        "[domains.hidden]\nroot = {:?}\nkey = {{file = {:?}}}\n",
        root.to_string_lossy(),
        key.to_string_lossy()
    );
    std::fs::write(&config_path, &config).unwrap();
    let user = scratch.join("user.toml");
    std::fs::write(&user, "").unwrap();
    assert!(cli(&config_path, &["domain", "init", "hidden", "--json"])
        .status
        .success());
    let parsed: oneharness_core::domain::config::FileConfig = toml::from_str(&config).unwrap();
    Domain::new("hidden".into(), parsed.domains["hidden"].clone())
        .unwrap()
        .store()
        .unwrap()
        .put("history", "session", b"synthetic-no-config-canary\n")
        .unwrap();
    let audits = || {
        let audit = cli(&config_path, &["domain", "audit", "hidden", "--json"]);
        assert!(audit.status.success());
        serde_json::from_slice::<serde_json::Value>(&audit.stdout)
            .unwrap()
            .as_array()
            .unwrap()
            .len()
    };
    let discovered = |extra: &[&str]| {
        Command::new(binary())
            .args(["history", "show", "--domain", "hidden", "session"])
            .args(extra)
            .current_dir(&*scratch)
            .env("ONEHARNESS_CONFIG", &user)
            .env_remove("ONEHARNESS_NO_CONFIG")
            .env("ONEHARNESS_DOMAIN", "hidden")
            .output()
            .unwrap()
    };
    let refused = discovered(&["--no-config"]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(refused.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&refused.stderr).contains("synthetic-no-config-canary"));
    assert_eq!(audits(), 0);
    let shown = discovered(&[]);
    assert!(
        shown.status.success(),
        "{}",
        String::from_utf8_lossy(&shown.stderr)
    );
    assert!(String::from_utf8_lossy(&shown.stdout).contains("synthetic-no-config-canary"));
    assert_eq!(audits(), 1);
}
/// A domain `hidden` initialized under a fresh scratch directory, holding one
/// sealed record `session` with a synthetic canary; returns the scratch, the
/// domain root and the config path.
fn initialized_domain(tag: &str) -> (ScratchDir, PathBuf, PathBuf) {
    let scratch = ScratchDir::new(tag).unwrap();
    let root = scratch.join("private");
    let config_path = scratch.join("oneharness.toml");
    let config = format!(
        "[domains.hidden]\nroot = {:?}\nkey = {{file = {:?}}}\n",
        root.to_string_lossy(),
        root.join("key").to_string_lossy()
    );
    std::fs::write(&config_path, &config).unwrap();
    assert!(cli(&config_path, &["domain", "init", "hidden"])
        .status
        .success());
    let parsed: oneharness_core::domain::config::FileConfig = toml::from_str(&config).unwrap();
    Domain::new("hidden".into(), parsed.domains["hidden"].clone())
        .unwrap()
        .store()
        .unwrap()
        .put(
            "history",
            "session",
            b"{\"content\":\"attribution-canary\"}\n",
        )
        .unwrap();
    (scratch, root, config_path)
}
/// `history show --domain hidden session` with `env` as the reader's own
/// attribution variables (and no others).
fn read_as(config: &Path, env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(binary());
    command
        .args([
            "history", "show", "--domain", "hidden", "session", "--config",
        ])
        .arg(config)
        .env_remove("ONEHARNESS_NO_CONFIG")
        .env_remove("ONEHARNESS_DOMAIN")
        .env_remove("ONEHARNESS_SESSION")
        .env_remove("ONEHARNESS_RUN_ID");
    for (name, value) in env {
        command.env(name, value);
    }
    command.output().unwrap()
}
#[test]
fn malformed_attribution_is_recorded_as_none_and_never_grants_membership() {
    // A membership, session or run id outside its grammar attributes nothing:
    // the audit entry omits it, and a malformed membership is inside no
    // domain — not even the one it nearly names.
    let (_scratch, root, config) = initialized_domain("domain-cli-attribution");
    let longest = "s".repeat(128);
    let too_long = "s".repeat(129);
    let refused = read_as(
        &config,
        &[
            ("ONEHARNESS_DOMAIN", "Hidden"),
            ("ONEHARNESS_SESSION", ""),
            ("ONEHARNESS_RUN_ID", "run-1"),
        ],
    );
    // A well-formed membership of another domain is outside this one too.
    let elsewhere = read_as(&config, &[("ONEHARNESS_DOMAIN", "other")]);
    assert_eq!(elsewhere.status.code(), Some(2), "{elsewhere:?}");
    assert!(elsewhere.stdout.is_empty());
    // A session name is kept up to 128 characters and omitted past them.
    let kept = read_as(
        &config,
        &[
            ("ONEHARNESS_DOMAIN", "hidden"),
            ("ONEHARNESS_SESSION", &longest),
        ],
    );
    assert!(kept.status.success(), "{kept:?}");
    let dropped = read_as(
        &config,
        &[
            ("ONEHARNESS_DOMAIN", "hidden"),
            ("ONEHARNESS_SESSION", &too_long),
        ],
    );
    assert!(dropped.status.success(), "{dropped:?}");
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    assert!(refused.stdout.is_empty());
    let permitted = read_as(
        &config,
        &[
            ("ONEHARNESS_DOMAIN", "hidden"),
            ("ONEHARNESS_SESSION", "a\u{7}b"),
            ("ONEHARNESS_RUN_ID", "0198f0d0"),
        ],
    );
    assert!(permitted.status.success(), "{permitted:?}");
    assert!(String::from_utf8_lossy(&permitted.stdout).contains("attribution-canary"));
    let entries: Vec<serde_json::Value> = std::fs::read_to_string(root.join("audit.jsonl"))
        .unwrap()
        .lines()
        .map(|line| {
            let mut entry: serde_json::Value = serde_json::from_str(line).unwrap();
            for volatile in ["at", "pid"] {
                entry.as_object_mut().unwrap().remove(volatile);
            }
            entry
        })
        .collect();
    let entry = |outcome: &str| {
        serde_json::json!({
            "reader": "oneharness history show",
            "ref": "hidden:history/session",
            "outcome": outcome,
        })
    };
    let mut other = entry("refused");
    other["membership"] = "other".into();
    let mut inside = entry("permitted");
    inside["membership"] = "hidden".into();
    let mut named = inside.clone();
    named["session"] = longest.into();
    assert_eq!(
        entries,
        [entry("refused"), other, named, inside.clone(), inside]
    );
}
#[test]
fn a_refusal_that_cannot_be_audited_is_still_refused_and_says_so() {
    // The refusal does not depend on its audit entry: with the audit log
    // unwritable it still refuses (exit 2, nothing decrypted), and its
    // warning names neither the domain's root nor any of its content.
    let (scratch, root, config) = initialized_domain("domain-cli-unaudited");
    let audit = root.join("audit.jsonl");
    let _ = std::fs::remove_file(&audit);
    std::fs::create_dir(&audit).unwrap();
    let refused = read_as(&config, &[]);
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    assert!(refused.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("the refused read could not be audited"),
        "{stderr}"
    );
    assert!(
        stderr.contains("decrypts only from inside the domain"),
        "{stderr}"
    );
    assert!(!stderr.contains("attribution-canary"), "{stderr}");
    assert!(!stderr.contains(&*scratch.to_string_lossy()), "{stderr}");
}
#[test]
fn domain_initialization_decryption_and_audited_wrong_key() {
    let scratch = ScratchDir::new("domain-cli-store").unwrap();
    let root = scratch.join("private");
    let key = root.join("key");
    let config_path = scratch.join("oneharness.toml");
    let config = format!(
        "[domains.hidden]\nroot = {:?}\nkey = {{file = {:?}}}\n",
        root.to_string_lossy(),
        key.to_string_lossy()
    );
    std::fs::write(&config_path, &config).unwrap();
    let initialized = cli(&config_path, &["domain", "init", "hidden", "--json"]);
    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );
    assert!(!cli(&config_path, &["domain", "init", "hidden"])
        .status
        .success());
    let declaration = cli(&config_path, &["domain", "show", "hidden", "--json"]);
    assert!(declaration.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&declaration.stdout).unwrap()["root"],
        root.to_string_lossy().as_ref()
    );
    let human = cli(&config_path, &["domain", "show", "hidden"]);
    assert!(human.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&human.stdout).unwrap(),
        serde_json::from_slice::<serde_json::Value>(&declaration.stdout).unwrap()
    );
    assert!(String::from_utf8_lossy(&human.stdout).contains("\n  \"root\""));

    let parsed: oneharness_core::domain::config::FileConfig = toml::from_str(&config).unwrap();
    let domain = Domain::new("hidden".into(), parsed.domains["hidden"].clone()).unwrap();
    domain
        .store()
        .unwrap()
        .put(
            "history",
            "session",
            b"{\"content\":\"synthetic-canary\"}\n",
        )
        .unwrap();
    let shown = read_inside(&config_path, "session");
    assert!(shown.status.success());
    assert!(String::from_utf8_lossy(&shown.stdout).contains("synthetic-canary"));
    let original = std::fs::read(&key).unwrap();
    std::fs::write(&key, [0; 32]).unwrap();
    let failed = read_inside(&config_path, "session");
    assert!(!failed.status.success());
    assert!(!String::from_utf8_lossy(&failed.stderr).contains("synthetic-canary"));
    std::fs::write(&key, original).unwrap();
    let audit = cli(&config_path, &["domain", "audit", "hidden", "--json"]);
    let entries: Vec<serde_json::Value> = serde_json::from_slice(&audit.stdout).unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries
        .iter()
        .all(|entry| entry["reader"] == "oneharness history show"));
    // Both reads were let through from inside the domain, so both record
    // `permitted`: the entry is written before the store is opened, and the
    // wrong key's failed decryption does not change what it says.
    assert!(entries.iter().all(|entry| entry["outcome"] == "permitted"));
    let human = cli(&config_path, &["domain", "audit", "hidden"]);
    assert!(human.status.success());
    assert_eq!(
        serde_json::from_slice::<Vec<serde_json::Value>>(&human.stdout).unwrap(),
        entries
    );
    let audit_path = root.join("audit.jsonl");
    let original_audit = std::fs::read(&audit_path).unwrap();
    for malformed in [
        "malformed-audit-canary",
        "null",
        "[]",
        "{}",
        r#"{"at":1,"reader":"reader","pid":1,"ref":"invalid-reference"}"#,
        r#"{"at":1,"reader":"reader","pid":0,"ref":"hidden:history/session"}"#,
        r#"{"at":1,"reader":"reader","pid":1,"ref":"other:history/session"}"#,
    ] {
        std::fs::write(&audit_path, malformed).unwrap();
        let corrupt = cli(&config_path, &["domain", "audit", "hidden"]);
        assert!(!corrupt.status.success(), "{malformed}");
        assert!(corrupt.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&corrupt.stderr).contains("malformed-audit-canary"));
    }
    std::fs::write(&audit_path, original_audit).unwrap();
    let recovered = cli(&config_path, &["domain", "audit", "hidden"]);
    assert!(recovered.status.success());
    assert_eq!(
        serde_json::from_slice::<Vec<serde_json::Value>>(&recovered.stdout).unwrap(),
        entries
    );
}

#[test]
fn hook_recorder_seals_content_and_shares_shape() {
    use sha2::{Digest, Sha256};
    use std::io::Write;
    use std::process::Stdio;
    let scratch = ScratchDir::new("domain-hook-store").unwrap();
    let root = scratch.join("private");
    let shared = scratch.join("shared");
    let config_path = scratch.join("oneharness.toml");
    let config = format!(
        "history_dir = {:?}\n[domains.hidden]\nroot = {:?}\nkey = {{file = {:?}}}\n",
        shared.to_string_lossy(),
        root.to_string_lossy(),
        root.join("key").to_string_lossy()
    );
    std::fs::write(&config_path, &config).unwrap();
    assert!(cli(&config_path, &["domain", "init", "hidden"])
        .status
        .success());
    let payload = serde_json::json!({"session_id":"session-canary", "cwd":"/cwd-canary", "hook_event_name":"UserPromptSubmit", "prompt":"prompt-canary"});
    let payloads = [
        payload.clone(),
        payload,
        serde_json::json!({"session_id":"session-canary", "cwd":"/cwd-canary", "hook_event_name":"PreToolUse", "tool_use_id":"tool-id-canary", "tool_name":"Bash", "tool_input":{"command":"input-canary"}}),
        serde_json::json!({"session_id":"session-canary", "cwd":"/cwd-canary", "hook_event_name":"PostToolUse", "tool_use_id":"tool-id-canary", "tool_name":"Bash", "tool_input":{"command":"input-canary"}, "tool_response":"output-canary"}),
        serde_json::json!({"session_id":"session-canary", "cwd":"/cwd-canary", "hook_event_name":"Stop"}),
    ];
    for payload in payloads {
        let mut child = Command::new(binary())
            .current_dir(&*scratch)
            .args(["history", "record", "claude-code"])
            .env_remove("ONEHARNESS_NO_CONFIG")
            .env_remove("ONEHARNESS_LAUNCHED_RUN")
            .env("ONEHARNESS_CONFIG", &config_path)
            .env("ONEHARNESS_DOMAIN", "hidden")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty());
    }
    fn sweep(path: &Path) {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            assert!(!path.to_string_lossy().contains("canary"));
            if path.is_dir() {
                sweep(&path);
            } else {
                let text = std::fs::read_to_string(&path).unwrap();
                assert!(!text.contains("canary"), "{}", path.display());
            }
        }
    }
    sweep(&shared);
    let id = format!("{:x}", Sha256::digest(b"session-canary"));
    let shown = read_inside(&config_path, &id);
    assert!(
        shown.status.success(),
        "{}",
        String::from_utf8_lossy(&shown.stderr)
    );
    let full = String::from_utf8(shown.stdout).unwrap();
    assert!(full.contains("prompt-canary"));
    assert!(full.contains("cwd-canary"));
    assert!(full.contains("session-canary"));
    assert!(full.contains("input-canary"));
    assert!(full.contains("output-canary"));
    let mut records = Vec::new();
    for project in std::fs::read_dir(&shared).unwrap() {
        let project = project.unwrap().path();
        if !project.is_dir() || project.file_name().unwrap() == ".index.d" {
            continue;
        }
        for session in std::fs::read_dir(project).unwrap() {
            let session = session.unwrap().path();
            if session.extension().is_some_and(|ext| ext == "jsonl") {
                let entries = oneharness_core::io::history::read_session_display(&session).unwrap();
                let wire = serde_json::to_value(entries).unwrap();
                assert!(wire.to_string().contains("category"), "{wire}");
                records.extend(oneharness_core::io::history::read_session(&session).unwrap());
            }
        }
    }
    // Repeating a submitted prompt is a second user turn; both must close.
    assert_eq!(records.len(), 2);
    for record in records {
        assert_eq!(record.domain.as_deref(), Some("hidden"));
        assert!(record.prompt.is_empty());
        assert!(record.text.is_none());
    }
}

#[test]
fn environment_backed_domain_root_and_key_round_trip_and_fail_closed() {
    let scratch = ScratchDir::new("domain-env-store").unwrap();
    let config = scratch.join("oneharness.toml");
    let root = scratch.join("private");
    let key = scratch.join("key");
    std::fs::write(
        &config,
        "[domains.hidden]\nroot_from = 'DOMAIN_TEST_ROOT'\nkey = {file_from = 'DOMAIN_TEST_KEY'}\n",
    )
    .unwrap();
    let invoke = |key_path: Option<&Path>| {
        let mut command = Command::new(binary());
        command
            .args(["domain", "init", "hidden", "--config"])
            .arg(&config)
            .env_remove("ONEHARNESS_NO_CONFIG")
            .env_remove("ONEHARNESS_DOMAIN")
            .env("DOMAIN_TEST_ROOT", &root)
            .env_remove("DOMAIN_TEST_KEY");
        if let Some(path) = key_path {
            command.env("DOMAIN_TEST_KEY", path);
        }
        command.output().unwrap()
    };
    assert!(!invoke(None).status.success());
    assert!(!root.exists());
    assert!(!invoke(Some(Path::new("relative"))).status.success());
    assert!(!root.exists());
    assert!(invoke(Some(&key)).status.success());
    assert_eq!(std::fs::read(&key).unwrap().len(), 32);
    assert!(!invoke(Some(&key)).status.success());
}

#[test]
fn sealed_hook_failures_are_sanitized_and_retry_recovers() {
    use sha2::{Digest, Sha256};
    use std::io::Write;
    use std::process::Stdio;
    let scratch = ScratchDir::new("hook-failure-recovery").unwrap();
    let root = scratch.join("private-root-canary");
    let shared = scratch.join("shared");
    let config_path = scratch.join("oneharness.toml");
    std::fs::write(
        &config_path,
        format!(
            "history_dir = {:?}\n[domains.hidden]\nroot = {:?}\nkey = {{file = {:?}}}\n",
            shared.to_string_lossy(),
            root.to_string_lossy(),
            root.join("key").to_string_lossy()
        ),
    )
    .unwrap();
    assert!(cli(&config_path, &["domain", "init", "hidden"])
        .status
        .success());
    let record = |payload: &[u8]| {
        let mut child = Command::new(binary())
            .current_dir(&*scratch)
            .args(["history", "record", "claude-code"])
            .env_remove("ONEHARNESS_NO_CONFIG")
            .env_remove("ONEHARNESS_LAUNCHED_RUN")
            .env("ONEHARNESS_CONFIG", &config_path)
            .env("ONEHARNESS_DOMAIN", "hidden")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(payload).unwrap();
        child.wait_with_output().unwrap()
    };
    let assert_failure = |output: Output| {
        assert!(!output.status.success(), "{output:?}");
        assert!(output.stdout.is_empty());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(!error.contains("canary"), "{error}");
        assert!(!error.contains(root.to_str().unwrap()), "{error}");
    };
    assert_failure(record(b"malformed-payload-canary"));
    let payload = br#"{"session_id":"hook-session-canary","hook_event_name":"UserPromptSubmit","prompt":"hook-prompt-canary"}"#;
    assert!(record(payload).status.success());
    let id = format!("{:x}", Sha256::digest(b"hook-session-canary"));
    let object = root.join("history/history").join(&id);
    let original = std::fs::read(&object).unwrap();
    std::fs::write(&object, "corrupt-record-canary").unwrap();
    assert_failure(record(payload));
    std::fs::remove_file(&object).unwrap();
    std::fs::create_dir(&object).unwrap();
    assert_failure(record(payload));
    std::fs::remove_dir(&object).unwrap();
    std::fs::write(&object, original).unwrap();
    let backup = scratch.join("key-backup");
    std::fs::rename(root.join("key"), &backup).unwrap();
    assert_failure(record(payload));
    std::fs::rename(backup, root.join("key")).unwrap();
    let shared_backup = scratch.join("shared-backup");
    std::fs::rename(&shared, &shared_backup).unwrap();
    std::fs::write(&shared, "persistence-fault-canary").unwrap();
    assert_failure(record(payload));
    std::fs::remove_file(&shared).unwrap();
    std::fs::rename(shared_backup, &shared).unwrap();
    assert!(record(payload).status.success());
    let shown = read_inside(&config_path, &id);
    assert!(shown.status.success(), "{shown:?}");
    assert!(String::from_utf8_lossy(&shown.stdout).contains("hook-prompt-canary"));
}
#[test]
fn init_creates_a_roots_missing_parents_owner_only_and_still_refuses_an_existing_root() {
    // A fresh host has no `domains` directory yet: init creates each missing
    // directory above the root, owner-only, and the root itself.
    let scratch = ScratchDir::new("domain-cli-init-parents").unwrap();
    // A directory that already exists above the root keeps its own mode.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&*scratch, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let domains = scratch.join("state").join("oneharness").join("domains");
    let root = domains.join("hidden");
    let config_path = scratch.join("oneharness.toml");
    std::fs::write(
        &config_path,
        format!(
            "[domains.hidden]\nroot = {:?}\nkey = {{file = {:?}}}\n",
            root.to_string_lossy(),
            scratch.join("hidden.key").to_string_lossy()
        ),
    )
    .unwrap();
    let initialized = cli(&config_path, &["domain", "init", "hidden", "--json"]);
    assert!(initialized.status.success(), "{initialized:?}");
    assert!(root.is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for created in [
            scratch.join("state"),
            scratch.join("state").join("oneharness"),
            domains.clone(),
            root.clone(),
        ] {
            let mode = std::fs::metadata(&created).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "{}", created.display());
        }
        let kept = std::fs::metadata(&*scratch).unwrap().permissions().mode() & 0o777;
        assert_eq!(kept, 0o755);
    }
    // An existing root is refused, and the domain it holds is left as it was.
    let key = std::fs::read(scratch.join("hidden.key")).unwrap();
    let again = cli(&config_path, &["domain", "init", "hidden", "--json"]);
    assert_eq!(again.status.code(), Some(2), "{again:?}");
    assert!(again.stdout.is_empty());
    assert!(root.is_dir());
    assert_eq!(std::fs::read(scratch.join("hidden.key")).unwrap(), key);
}
#[test]
fn init_under_an_ancestor_that_is_a_file_is_refused_and_creates_nothing() {
    let scratch = ScratchDir::new("domain-cli-init-blocked").unwrap();
    let blocker = scratch.join("blocker");
    std::fs::write(&blocker, "a file").unwrap();
    let key = scratch.join("hidden.key");
    let config_path = scratch.join("oneharness.toml");
    std::fs::write(
        &config_path,
        format!(
            "[domains.hidden]\nroot = {:?}\nkey = {{file = {:?}}}\n",
            blocker.join("domains").join("hidden").to_string_lossy(),
            key.to_string_lossy()
        ),
    )
    .unwrap();
    let refused = cli(&config_path, &["domain", "init", "hidden", "--json"]);
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    assert!(refused.stdout.is_empty());
    assert_eq!(std::fs::read(&blocker).unwrap(), b"a file");
    assert!(!key.exists());
}
