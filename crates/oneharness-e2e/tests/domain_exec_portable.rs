//! `oneharness domain exec` on every platform the binary ships for: the
//! command it runs is the built CLI itself, so the journey needs no shell.

use oneharness_core::io::scratch::ScratchDir;
use std::path::PathBuf;
use std::process::Command;

fn binary(name: &str) -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

#[test]
fn exec_hands_back_its_commands_exit_status_and_leaves_no_live_area() {
    let scratch = ScratchDir::new("domain-exec-portable").unwrap();
    let (root, config) = (scratch.join("root"), scratch.join("oneharness.toml"));
    std::fs::write(
        &config,
        format!(
            "[domains.priv]\nroot = '{}'\nkey = {{ file = '{}' }}\n",
            root.display(),
            scratch.join("key").display()
        ),
    )
    .unwrap();
    let cli = || {
        let mut command = Command::new(binary("oneharness"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("ONEHARNESS_") {
                command.env_remove(key);
            }
        }
        command
    };
    let initialized = cli()
        .args(["domain", "init", "priv", "--json", "--config"])
        .arg(&config)
        .output()
        .unwrap();
    assert!(initialized.status.success(), "{initialized:?}");
    // The command reads the domain it runs inside, and exec exits as it did:
    // 0 for a declared domain, the CLI's usage error for an undeclared one.
    for (shown, code) in [("priv", 0), ("undeclared", 2)] {
        let output = cli()
            .args(["domain", "exec", "priv", "--config"])
            .arg(&config)
            .arg("--")
            .arg(binary("oneharness"))
            .args(["domain", "show", shown, "--json", "--config"])
            .arg(&config)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code), "{shown}: {output:?}");
        if code == 0 {
            let declaration: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(declaration["root"], root.display().to_string());
        }
        assert_eq!(std::fs::read_dir(root.join("live")).unwrap().count(), 0);
    }
}

#[test]
fn a_library_caller_with_no_command_or_an_uncleared_variant_opens_nothing() {
    use oneharness_core::domain::config::DomainDeclaration;
    use oneharness_core::io::confidentiality::{Domain, ExecError};

    let scratch = ScratchDir::new("domain-exec-library").unwrap();
    let root = scratch.join("root");
    let declaration: DomainDeclaration = toml::from_str(&format!(
        "root = '{}'\nkey = {{ file = '{}' }}",
        root.display(),
        scratch.join("key").display()
    ))
    .unwrap();
    let domain = Domain::new("priv".into(), declaration).unwrap();
    domain.init().unwrap();
    assert!(matches!(domain.exec(None, &[]), Err(ExecError::Spawn)));
    let uncleared = "claude-code:anything".parse().unwrap();
    assert!(matches!(
        domain.exec(Some(&uncleared), &["never-run".to_string()]),
        Err(ExecError::NotCleared)
    ));
    assert!(!root.join("live").exists());
}

/// A directory link every platform can make unprivileged: a symlink on Unix,
/// a junction on Windows.
fn link_dir(target: &std::path::Path, link: &std::path::Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let made = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}

#[test]
fn a_root_declared_through_a_link_is_one_resolved_path_and_guarded_by_every_spelling() {
    use oneharness_core::domain::config::DomainDeclaration;
    use oneharness_core::io::confidentiality::Domain;
    use std::io::Write;

    let scratch = ScratchDir::new("domain-linked-root").unwrap();
    std::fs::create_dir(scratch.join("real")).unwrap();
    link_dir(&scratch.join("real"), &scratch.join("link"));
    let declared = scratch.join("link").join("root");
    let declaration = format!(
        "root = '{}'\nkey = {{ file = '{}' }}\n",
        declared.display(),
        scratch.join("key").display()
    );
    let config = scratch.join("oneharness.toml");
    std::fs::write(&config, format!("[domains.priv]\n{declaration}")).unwrap();

    // The library resolves the root once: the link is gone from the root and
    // from every live area opened under it, before and after the root exists.
    let parsed: DomainDeclaration = toml::from_str(&declaration).unwrap();
    let domain = Domain::new("priv".into(), parsed.clone()).unwrap();
    let root = domain.root().to_path_buf();
    assert_ne!(root, declared);
    assert_eq!(
        std::fs::canonicalize(root.parent().unwrap()).unwrap(),
        std::fs::canonicalize(scratch.join("real")).unwrap()
    );
    assert!(
        root.ancestors()
            .all(|ancestor| !std::fs::symlink_metadata(ancestor)
                .is_ok_and(|found| found.is_symlink()))
    );
    domain.init().unwrap();
    assert_eq!(Domain::new("priv".into(), parsed).unwrap().root(), root);
    let live = domain.open_live("area").unwrap();
    assert_eq!(live.path(), root.join("live").join("area"));

    // The guard holds an outside process off the root by the declared spelling
    // and the resolved one, and lets a process inside the domain through.
    let asked = |own: Option<&str>, named: &std::path::Path| {
        let mut guard = Command::new(binary("oneharness"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("ONEHARNESS_") {
                guard.env_remove(key);
            }
        }
        guard
            .args(["domain", "guard", "--format", "claude-code", "--config"])
            .arg(&config)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        if let Some(own) = own {
            guard.env("ONEHARNESS_DOMAIN", own);
        }
        let mut child = guard.spawn().unwrap();
        let payload = serde_json::json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "Read",
            "tool_input": { "file_path": named.join("live").display().to_string() },
        });
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
        if output.stdout.is_empty() {
            return false;
        }
        let verdict: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            verdict["hookSpecificOutput"]["permissionDecision"], "deny",
            "{verdict}"
        );
        true
    };
    // A link nobody declared spells the root a third way, which the guard
    // places by resolving the path the call names.
    link_dir(scratch.path(), &scratch.join("real").join("via"));
    let undeclared = scratch.join("link").join("via").join("real").join("root");
    assert_ne!(undeclared, root);
    for spelling in [&declared, &root, &undeclared] {
        assert!(asked(None, spelling), "{}", spelling.display());
        assert!(!asked(Some("priv"), spelling), "{}", spelling.display());
    }
    assert!(!asked(None, &scratch.join("elsewhere")));
}

/// The `initialize` account a sealed `api-key` Claude Code run accepts.
const VERIFIED_ACCOUNT: &str =
    r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#;
/// A captured real `codex exec --json` turn billed by a stored API key.
const CODEX_TURN: &str = include_str!("fixtures/codex-api-key.stdout.jsonl");

/// A local stand-in for a provider's prompt-less key check: every request
/// answers 200. It lives as long as the test process.
fn key_check() -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/models", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request = Vec::new();
            let mut chunk = [0; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => request.extend_from_slice(&chunk[..read]),
                }
            }
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            );
        }
    });
    url
}

/// What `--flag` is followed by in `argv`, up to the next flag.
fn after<'a>(argv: &'a [serde_json::Value], flag: &str) -> Vec<&'a str> {
    argv.iter()
        .skip_while(|arg| *arg != flag)
        .skip(1)
        .map_while(|arg| arg.as_str().filter(|arg| !arg.starts_with("--")))
        .collect()
}

/// The guard's `--allowlist` words in a sealed Codex home's `hooks.json`.
fn guard_allowlist(record: &serde_json::Value) -> String {
    let hooks = record["config"]["hooks.json"]["file"]
        .as_str()
        .unwrap_or_else(|| panic!("no hooks.json: {record}"));
    let hooks: serde_json::Value = serde_json::from_str(hooks).unwrap();
    let command = hooks["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap_or_else(|| panic!("no guard hook: {hooks}"));
    command
        .split_once(" --allowlist ")
        .unwrap_or_else(|| panic!("the guard holds no allowlist: {command}"))
        .1
        .to_string()
}

/// The sealed Codex home's `config.toml` a recorded start was handed.
fn codex_config(record: &serde_json::Value) -> toml::Table {
    record["config"]["config.toml"]["file"]
        .as_str()
        .unwrap_or_else(|| panic!("no config.toml: {record}"))
        .parse()
        .unwrap()
}

/// `domain exec --harness` hands the harness it starts exactly the allowlist
/// a sealed `run` of the same variant gives for the same grant — Claude
/// Code's `dontAsk` allow rules (`--allowedTools` for a run, its user
/// settings for a session) and Codex's guard `--allowlist`, with the same
/// sandbox in its home (on Windows, Codex's confined `elevated` backend) —
/// wherever a sealed `run` of it runs. On native Windows, where Claude Code
/// has no sandbox, both refuse a sealed Claude Code start with exit 2, naming
/// the same reason and alternatives, and no harness starts. A cleared
/// harness with no proven per-run mechanism (OpenCode) is refused the same
/// way by both on every platform, naming its own reason (on Windows, the
/// platform's).
#[test]
fn exec_with_a_harness_applies_the_allowlist_a_sealed_run_gives() {
    use serde_json::{json, Value};

    let granted = oneharness_core::domain::grant::platform_withheld_reason().is_none();
    // Claude Code's sandbox socket is budgeted by the root's depth.
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dx-grant").unwrap();
    let canary = if cfg!(windows) {
        "C:/opt/sealed/canary"
    } else {
        "/opt/sealed/canary"
    };
    let mock = binary("oneharness-mock-harness");
    let (config, record) = (
        scratch.join("oneharness.toml"),
        scratch.join("sealed.jsonl"),
    );
    std::fs::create_dir_all(scratch.join("home")).unwrap();
    // llmlint: ignore-block[e2e_not_mocked] The mock harness stands in for Claude Code and Codex because the paid, authenticated CLIs cannot run in the deterministic gate, so only those subprocesses are replaced, through each variant's `bin`; the built `oneharness` and every file are real. The `skill-isolation` target drives the real CLIs through the same `domain exec --harness`.
    std::fs::write(
        &config,
        format!(
            r#"domain = "phi"
allowed_tools = ["Read", "Bash({canary}:*)"]
[domains.phi]
root = '{root}'
key = {{ file = '{key}' }}
billing = "api-key"
[harness.claude-code.variant.api-key]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["phi"]
env = {{ ANTHROPIC_API_KEY = "anthropic-synthetic-key" }}
[harness.codex.variant.api-key]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["phi"]
env = {{ OPENAI_API_KEY = "openai-synthetic-key" }}
[harness.opencode.variant.api-key]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["phi"]
"#,
            root = scratch.join("root").display(),
            key = scratch.join("key").display(),
            mock = mock.display(),
        ),
    )
    .unwrap();
    // llmlint: ignore-end[e2e_not_mocked]
    let checked = key_check();
    let cli = || {
        let mut command = Command::new(binary("oneharness"));
        for (key, _) in std::env::vars_os() {
            let key = key.to_string_lossy();
            if ["ONEHARNESS_", "MOCK_", "XDG_", "GIT_"]
                .iter()
                .any(|prefix| key.starts_with(prefix))
            {
                command.env_remove(&*key);
            }
        }
        for name in [
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "CODEX_HOME",
            "CLAUDE_CONFIG_DIR",
            "CODEX_API_KEY",
        ] {
            command.env_remove(name);
        }
        command
            .env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION)
            .env("HOME", scratch.join("home"))
            .env("USERPROFILE", scratch.join("home"))
            .env("ONEHARNESS_CODEX_KEY_CHECK_URL", &checked)
            .env("ONEHARNESS_ANTHROPIC_KEY_CHECK_URL", &checked)
            .env("MOCK_SEALED_RECORD", &record)
            .current_dir(scratch.path());
        command
    };
    let initialized = cli()
        .args(["domain", "init", "phi", "--json", "--config"])
        .arg(&config)
        .output()
        .unwrap();
    assert!(initialized.status.success(), "{initialized:?}");
    // `command` started from the `work` directory of a live area `domain
    // exec` opens, as a sealed session is, with no shell on any platform.
    let in_area = |command: &[&str], envs: &[(&str, &str)]| {
        let _ = std::fs::remove_file(&record);
        cli()
            .args(["domain", "exec", "phi", "--config"])
            .arg(&config)
            .arg("--")
            .arg(&mock)
            .args(command)
            .env("MOCK_IN_LIVE_WORK", "{}")
            .envs(envs.iter().copied())
            .output()
            .unwrap()
    };
    let records = || -> Vec<Value> {
        std::fs::read_to_string(&record)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|record| record["argv"][0] != "login")
            .collect()
    };
    let (oh, config_text) = (binary("oneharness"), config.to_str().unwrap());
    for (harness, turn) in [
        (
            "claude-code:api-key",
            vec![
                ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
                (
                    "MOCK_STDOUT",
                    r#"{"type":"result","result":"synthetic-reply"}"#,
                ),
            ],
        ),
        ("codex:api-key", vec![("MOCK_STDOUT", CODEX_TURN)]),
    ] {
        let run = in_area(
            &[
                oh.to_str().unwrap(),
                "run",
                "--config",
                config_text,
                "--prompt",
                "p",
                "--timeout",
                "60",
                "--format",
                "json",
                "--harness",
                harness,
            ],
            &turn,
        );
        let ran = records();
        let exec = in_area(
            &[
                oh.to_str().unwrap(),
                "domain",
                "exec",
                "phi",
                "--config",
                config_text,
                "--harness",
                harness,
                "--",
                mock.to_str().unwrap(),
                "session",
            ],
            &[],
        );
        let session = records();
        if cfg!(windows) && harness.starts_with("claude-code") {
            for (verb, output, started) in [("run", &run, &ran), ("exec", &exec, &session)] {
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert_eq!(
                    output.status.code(),
                    Some(2),
                    "{harness} {verb}: {output:?}"
                );
                for named in [
                    format!(
                        "`{harness}`: Claude Code offers no released sandbox on native Windows"
                    ),
                    "use a sealed Codex profile".to_string(),
                    "run Claude Code under WSL2".to_string(),
                ] {
                    assert!(stderr.contains(&named), "{harness} {verb}: {stderr}");
                }
                assert!(started.is_empty(), "{harness} {verb} started {started:?}");
            }
            continue;
        }
        for (verb, output, started) in [("run", &run, &ran), ("exec", &exec, &session)] {
            assert!(output.status.success(), "{harness} {verb}: {output:?}");
            assert!(
                !String::from_utf8_lossy(&output.stderr).contains("withheld"),
                "{harness} {verb}: {output:?}"
            );
            assert_eq!(started.len(), 1, "{harness} {verb}: {started:?}");
        }
        let (ran, session) = (&ran[0], &session[0]);
        if harness.starts_with("claude-code") {
            let argv = ran["argv"].as_array().unwrap();
            let settings: Value =
                serde_json::from_str(session["config"]["settings.json"]["file"].as_str().unwrap())
                    .unwrap();
            let allowed = ["Read".to_string(), format!("Bash({canary}:*)")];
            assert_eq!(after(argv, "--permission-mode"), ["dontAsk"], "{argv:?}");
            assert_eq!(after(argv, "--allowedTools"), allowed, "{argv:?}");
            assert_eq!(settings["permissions"]["defaultMode"], "dontAsk");
            assert_eq!(
                settings["permissions"]["allow"],
                json!(allowed),
                "{settings}"
            );
        } else {
            // Quoted for the shell Codex runs a hook in: `cmd` on Windows.
            let expected = if cfg!(windows) {
                format!("Read \"Bash({canary}:*)\"")
            } else {
                format!("Read 'Bash({canary}:*)'")
            };
            assert_eq!(guard_allowlist(ran), expected);
            assert_eq!(guard_allowlist(session), expected);
            // The same sandbox in both homes: the live area the one
            // writable root, no network, and on Windows the elevated backend
            // with no login shell.
            let (ran_config, session_config) = (codex_config(ran), codex_config(session));
            for config in [&ran_config, &session_config] {
                assert_eq!(config["sandbox_mode"].as_str(), Some("workspace-write"));
                assert_eq!(
                    config["sandbox_workspace_write"]["network_access"].as_bool(),
                    Some(false)
                );
                let backend = config.get("windows").and_then(|table| table.get("sandbox"));
                if cfg!(windows) {
                    assert_eq!(backend.and_then(toml::Value::as_str), Some("elevated"));
                    assert_eq!(config["allow_login_shell"].as_bool(), Some(false));
                } else {
                    assert_eq!(backend, None, "{config}");
                }
            }
            assert_eq!(
                ran_config.get("windows"),
                session_config.get("windows"),
                "run and exec name different Windows backends"
            );
        }
    }
    // A Codex variant naming the backend that holds no network is refused by
    // both, naming it, on every platform; none starts.
    let unelevated = scratch.join("unelevated.toml");
    std::fs::write(
        &unelevated,
        std::fs::read_to_string(&config).unwrap().replace(
            "env = { OPENAI_API_KEY = \"openai-synthetic-key\" }",
            "env = { OPENAI_API_KEY = \"openai-synthetic-key\" }\nargs = [\"-c\", 'windows.sandbox=\"unelevated\"']",
        ),
    )
    .unwrap();
    let unelevated_text = unelevated.to_str().unwrap();
    for (verb, command) in [
        (
            "run",
            vec![
                oh.to_str().unwrap(),
                "run",
                "--config",
                unelevated_text,
                "--prompt",
                "p",
                "--harness",
                "codex:api-key",
            ],
        ),
        (
            "exec",
            vec![
                oh.to_str().unwrap(),
                "domain",
                "exec",
                "phi",
                "--config",
                unelevated_text,
                "--harness",
                "codex:api-key",
                "--",
                mock.to_str().unwrap(),
                "session",
            ],
        ),
    ] {
        let output = in_area(&command, &[("MOCK_STDOUT", CODEX_TURN)]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(2),
            "unelevated {verb}: {output:?}"
        );
        assert!(
            stderr.contains(
                "`codex:api-key` carries `windows.sandbox=unelevated`, which escapes the harness \
                 sandbox a sealed turn runs in"
            ),
            "unelevated {verb}: {stderr}"
        );
        assert!(records().is_empty(), "unelevated {verb} started a harness");
    }
    // A granted executable whose path holds `%`, which `cmd` expands inside
    // any quoting: on Windows both refuse it, naming it, before anything
    // starts; elsewhere the POSIX hook shell carries it and both start Codex.
    let percent_canary = canary.replace("sealed", "sealed%PATH%");
    let percent = scratch.join("percent.toml");
    std::fs::write(
        &percent,
        std::fs::read_to_string(&config)
            .unwrap()
            .replace(canary, &percent_canary),
    )
    .unwrap();
    let percent_text = percent.to_str().unwrap();
    for (verb, command) in [
        (
            "run",
            vec![
                oh.to_str().unwrap(),
                "run",
                "--config",
                percent_text,
                "--prompt",
                "p",
                "--timeout",
                "60",
                "--format",
                "json",
                "--harness",
                "codex:api-key",
            ],
        ),
        (
            "exec",
            vec![
                oh.to_str().unwrap(),
                "domain",
                "exec",
                "phi",
                "--config",
                percent_text,
                "--harness",
                "codex:api-key",
                "--",
                mock.to_str().unwrap(),
                "session",
            ],
        ),
    ] {
        let output = in_area(&command, &[("MOCK_STDOUT", CODEX_TURN)]);
        let started = records();
        if cfg!(windows) {
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(2), "percent {verb}: {output:?}");
            assert!(
                stderr.contains(&percent_canary)
                    && stderr.contains("holds `%`, which `cmd` expands inside any quoting"),
                "percent {verb}: {stderr}"
            );
            assert!(started.is_empty(), "percent {verb} started {started:?}");
        } else {
            assert!(output.status.success(), "percent {verb}: {output:?}");
            assert_eq!(started.len(), 1, "percent {verb}: {started:?}");
            assert_eq!(
                guard_allowlist(&started[0]),
                format!("Read 'Bash({percent_canary}:*)'")
            );
        }
    }
    // A cleared harness with no proven per-run mechanism: `run` withholds
    // its grant on every platform, so a session refuses it before spawn,
    // naming the harness's own reason (or, on Windows, the platform's).
    let reason = if granted {
        "is not a no-mutation guarantee"
    } else {
        "withheld on Windows"
    };
    for (verb, command) in [
        (
            "run",
            vec![
                oh.to_str().unwrap(),
                "run",
                "--config",
                config_text,
                "--prompt",
                "p",
                "--harness",
                "opencode:api-key",
            ],
        ),
        (
            "exec",
            vec![
                oh.to_str().unwrap(),
                "domain",
                "exec",
                "phi",
                "--config",
                config_text,
                "--harness",
                "opencode:api-key",
                "--",
                mock.to_str().unwrap(),
                "session",
            ],
        ),
    ] {
        let output = in_area(&command, &[]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "opencode {verb}: {output:?}");
        assert!(
            stderr.contains("`opencode:api-key` withholds the run-level allowlist")
                && stderr.contains(reason),
            "opencode {verb}: {stderr}"
        );
        assert!(records().is_empty(), "opencode {verb} started a harness");
    }
    assert_eq!(
        std::fs::read_dir(scratch.join("root/live"))
            .unwrap()
            .count(),
        0
    );
}
