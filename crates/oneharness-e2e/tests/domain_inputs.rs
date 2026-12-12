// llmlint: ignore-file[e2e_not_mocked] Every journey here asserts where a sealed run's file-backed input and interrupt land in the live area, with the harness only as the vehicle: the paid, authenticated Claude Code and Codex CLIs cannot run in the deterministic gate, so only that harness subprocess is replaced, at the variant `bin` / `--bin` seam, while the built `oneharness`, the domain store, its encryption and every file are real; `just skill-isolation` drives the real CLIs through the same sealed path.
//! What a sealed run is handed beside its prompt — a file-backed input, and a
//! supervisor's interrupt — driven through the real binary over the mock harness.
use oneharness_core::io::scratch::ScratchDir;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The `initialize` account a sealed `api-key` run accepts.
const VERIFIED_ACCOUNT: &str =
    r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#;

/// Native Windows, where a sealed Claude Code turn is refused (it has no
/// sandbox there): these journeys are about what a sealed run is handed, so
/// there they seal a Codex turn instead.
const NATIVE_WINDOWS: bool = cfg!(windows);

/// The cleared variant a sealed run here starts.
const VEHICLE: &str = if NATIVE_WINDOWS {
    "codex:cleared"
} else {
    "claude-code:cleared"
};

/// A captured real `codex exec --json` turn billed by a stored API key.
const CODEX_TURN: &str = include_str!("fixtures/codex-api-key.stdout.jsonl");

/// The environment a sealed [`VEHICLE`] turn answering `reply` runs under:
/// its key, and the mock's turn.
fn vehicle_turn(reply: &str) -> Vec<(&'static str, String)> {
    if NATIVE_WINDOWS {
        vec![
            ("OPENAI_API_KEY", "synthetic-key".into()),
            (
                "MOCK_STDOUT",
                CODEX_TURN.replace("\"text\":\"ok\"", &format!("\"text\":\"{reply}\"")),
            ),
        ]
    } else {
        vec![
            ("ANTHROPIC_API_KEY", "synthetic-key".into()),
            ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT.into()),
            (
                "MOCK_STDOUT",
                format!(r#"{{"type":"result","result":"{reply}"}}"#),
            ),
        ]
    }
}

/// A local stand-in for a provider's prompt-less key check: every request
/// answers 200. It lives as long as the test process.
fn key_check() -> &'static str {
    static URL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    URL.get_or_init(|| {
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
    })
}

fn binary(name: &str) -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

fn cli() -> Command {
    let mut command = Command::new(binary("oneharness"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("ONEHARNESS_") {
            command.env_remove(key);
        }
    }
    command
        .env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION)
        .env("ONEHARNESS_CODEX_KEY_CHECK_URL", key_check());
    command
}

/// `oneharness domain exec hidden` running `prelude` and then `oneharness
/// <args>` from inside the live area it opens (a sealed run starts only
/// there). `prelude` runs in the area's `work` directory, with `$0` set to
/// `operand`.
fn in_live_area(config: &Path, prelude: &str, operand: &Path) -> Command {
    let mut command = cli();
    command
        .args(["domain", "exec", "hidden", "--config"])
        .arg(config)
        .args(["--", "sh", "-c"])
        .arg(format!(
            "cd \"$_ONEHARNESS_DOMAIN_LIVE/work\" && {prelude} && exec \"$@\""
        ))
        .arg(operand)
        .arg(binary("oneharness"));
    command
}

fn files(path: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(path).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.push(path);
        }
    }
    found
}

/// One sealed [`VEHICLE`] profile whose every shared place is inside `dir`.
struct Sealed {
    root: PathBuf,
    shared: PathBuf,
    pointer: PathBuf,
    config: PathBuf,
}

fn sealed(dir: &Path) -> Sealed {
    let sealed = Sealed {
        root: dir.join("root-path-canary"),
        shared: dir.join("shared"),
        pointer: dir.join("shared").join("pointer"),
        config: dir.join("oneharness.toml"),
    };
    let key = dir.join("key");
    std::fs::write(&key, [5u8; 32]).unwrap();
    oneharness_core::io::confidentiality::restrict_to_owner(&key).unwrap();
    std::fs::write(
        &sealed.config,
        format!(
            r#"
domain = "hidden"
harnesses = ["{vehicle}"]
history_dir = '{shared}'
history_pointer_file = '{pointer}'
[domains.hidden]
root = '{root}'
key = {{ file = '{key}' }}
billing = "api-key"
[harness.claude-code.variant.cleared]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["hidden"]
[harness.codex.variant.cleared]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["hidden"]
"#,
            vehicle = VEHICLE,
            shared = sealed.shared.display(),
            pointer = sealed.pointer.display(),
            root = sealed.root.display(),
            key = key.display(),
            mock = binary("oneharness-mock-harness").display()
        ),
    )
    .unwrap();
    sealed
}

impl Sealed {
    /// The sealed session `id`, decrypted by the real CLI.
    fn decrypt(&self, id: &str) -> String {
        let output = cli()
            .args(["history", "show", "--domain", "hidden", id, "--config"])
            .arg(&self.config)
            .env("ONEHARNESS_DOMAIN", "hidden")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// Assert a sealed run succeeded. Its outward report withholds the
    /// harness's stdout and stderr, so a failure also names what the domain
    /// record holds for every run so far — a harness's panic among it.
    fn assert_ran(&self, output: &std::process::Output, outward: &str) {
        if output.status.success() {
            return;
        }
        let records: Vec<String> = std::fs::read_to_string(&self.pointer)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter_map(|pointer| {
                let output = cli()
                    .args(["history", "show", "--domain", "hidden"])
                    .arg(pointer["history_id"].as_str()?)
                    .arg("--config")
                    .arg(&self.config)
                    .env("ONEHARNESS_DOMAIN", "hidden")
                    .output()
                    .ok()?;
                Some(format!(
                    "{}{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ))
            })
            .collect();
        panic!(
            "sealed run failed: {outward}\nits domain records:\n{}",
            records.join("\n")
        );
    }

    /// No shared file, and nothing left in plaintext under the root, holds a canary.
    fn assert_nothing_shared_holds(&self, dir: &Path, canaries: &[&str], except: &[&Path]) {
        for path in files(dir) {
            if except.contains(&path.as_path()) || path == self.config {
                continue;
            }
            let content = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            for canary in canaries {
                assert!(
                    !content.contains(canary),
                    "{} holds {canary}",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn sealed_file_backed_input_lives_only_in_the_live_area_and_is_removed() {
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dif").unwrap();
    let sealed = sealed(&scratch);
    let record = scratch.join("system-file-record.json");
    let host_tmp = scratch.join("host-tmp");
    std::fs::create_dir_all(&host_tmp).unwrap();
    // The host's temporary directory is the run's own to replace: it is set
    // again inside the area, past the one `domain exec` routes there. Codex
    // takes a system text in a file only as its replacement
    // (`model_instructions_file`); Claude Code appends one.
    let output = in_live_area(&sealed.config, "export TMPDIR=\"$0\"", &host_tmp)
        .args(["run", "--config"])
        .arg(&sealed.config)
        .args([
            "--system",
            "system-file-canary",
            "--prompt",
            "prompt-canary",
        ])
        .args(NATIVE_WINDOWS.then_some("--replace-system"))
        .args(["--format", "json", "--timeout", "5"])
        .envs(vehicle_turn("reply-canary"))
        .env("MOCK_SYSTEM_FILE_RECORD", &record)
        .output()
        .unwrap();
    let outward = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    sealed.assert_ran(&output, &outward);
    let canaries = ["system-file-canary", "prompt-canary", "reply-canary"];
    for canary in canaries.iter().chain(&["root-path-canary"]) {
        assert!(!outward.contains(canary), "CLI leaked {canary}: {outward}");
    }

    // The harness read the text from a file in the run's own live area…
    let delivered: Value = serde_json::from_str(&std::fs::read_to_string(&record).unwrap())
        .expect("the harness was handed a native system file");
    assert_eq!(delivered["contents"], "system-file-canary");
    let path = PathBuf::from(delivered["path"].as_str().unwrap());
    // …spelled as the domain itself resolves its root, on every platform.
    let config: oneharness_core::domain::config::FileConfig =
        toml::from_str(&std::fs::read_to_string(&sealed.config).unwrap()).unwrap();
    let domain = oneharness_core::io::confidentiality::Domain::from_config(&config)
        .unwrap()
        .unwrap();
    let live = domain.root().join("live");
    assert!(
        path.starts_with(&live),
        "{} is outside the live area",
        path.display()
    );
    assert_eq!(path.parent().unwrap().file_name().unwrap(), "tmp");
    // …which is gone with the area once the exec returns, leaving the host's
    // temporary directory and every shared place without it.
    assert!(!path.exists());
    assert_eq!(std::fs::read_dir(&live).unwrap().count(), 0);
    assert_eq!(files(&host_tmp), Vec::<PathBuf>::new());
    sealed.assert_nothing_shared_holds(&scratch, &canaries, &[&record]);

    // Where the file was is itself a path under the root: only the domain
    // record, read with the key, names it.
    let pointers = std::fs::read_to_string(&sealed.pointer).unwrap();
    let pointer: Value = serde_json::from_str(pointers.lines().next().unwrap()).unwrap();
    let full = sealed.decrypt(pointer["history_id"].as_str().unwrap());
    // The record is JSON lines, so the path appears as JSON spells it: a
    // Windows path's separators are escaped there.
    let spelled = serde_json::to_string(path.to_str().unwrap()).unwrap();
    assert!(full.contains(spelled.trim_matches('"')), "{full}");
    assert!(full.contains("prompt-canary"), "{full}");
}

/// A sealed run handed required skills, a session to resume, a mock ruleset
/// and a spy log reports none of them outward: which skills it was given (name,
/// path, hash), which conversation it continued, what its tools were answered
/// with, and where that was logged are all content.
#[test]
fn sealed_run_inputs_beside_the_prompt_are_reported_only_in_the_domain_record() {
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dir").unwrap();
    let sealed = sealed(&scratch);
    let repo = scratch.join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let skill = repo.join(".claude/skills/skill-name-canary");
    std::fs::create_dir_all(&skill).unwrap();
    let skill_file = skill.join("SKILL.md");
    std::fs::write(
        &skill_file,
        "---\nname: skill-name-canary\ndescription: synthetic\n---\nskill-body-canary\n",
    )
    .unwrap();
    let rules = scratch.join("rules.json");
    std::fs::write(
        &rules,
        r#"{"rules":[{"match":{"tool":"Bash","event_contains":"mock-match-canary"},"action":{"deny":{"message":"mock-message-canary"}}}]}"#,
    )
    .unwrap();
    let spy = scratch.join("spy-path-canary.jsonl");
    // The sealed run works in a copy of the repository inside its live area.
    let run = |extra: &[&str]| {
        let output = in_live_area(&sealed.config, "cp -R \"$0\" repo", &repo)
            .args(["run", "--config"])
            .arg(&sealed.config)
            .args(["--cwd", "repo"])
            .args(["--prompt", "prompt-canary", "--format", "json"])
            .args(["--compact", "--timeout", "5"])
            .args(extra)
            .envs(vehicle_turn("reply-canary"))
            .output()
            .unwrap();
        let outward = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        sealed.assert_ran(&output, &outward);
        let report: Value = serde_json::from_slice(&output.stdout).expect("a JSON report");
        (report, outward)
    };
    let canaries = [
        "skill-name-canary",
        "skill-body-canary",
        "resume-canary",
        "mock-match-canary",
        "mock-message-canary",
        "spy-path-canary",
        "prompt-canary",
        "reply-canary",
        "root-path-canary",
    ];

    // The same inputs unsealed are echoed on the report, so their absence
    // below is the seal's doing and not a run that was never handed them.
    let open = scratch.join("open.toml");
    std::fs::write(
        &open,
        format!(
            "harnesses = [\"claude-code\"]\nhistory = false\n[harness.claude-code]\nbin = '{}'\n",
            binary("oneharness-mock-harness").display()
        ),
    )
    .unwrap();
    let inputs = [
        "--require-skill",
        "skill-name-canary",
        "--resume",
        "resume-canary",
        "--mock-rules",
        rules.to_str().unwrap(),
        "--spy-file",
        spy.to_str().unwrap(),
    ];
    let unsealed = cli()
        .args(["run", "--config"])
        .arg(&open)
        .arg("--cwd")
        .arg(&repo)
        .args(["--prompt", "p", "--format", "json", "--compact"])
        .args(inputs)
        .env("MOCK_STDOUT", r#"{"type":"result","result":"r"}"#)
        .output()
        .unwrap();
    let unsealed: Value = serde_json::from_slice(&unsealed.stdout).expect("a JSON report");
    assert_eq!(unsealed["resume"], "resume-canary");
    assert!(unsealed["mock_rules"].is_object(), "{unsealed}");
    assert!(unsealed["spy_file"].is_string(), "{unsealed}");
    assert_eq!(
        unsealed["results"][0]["skills"][0]["name"],
        "skill-name-canary"
    );

    let (report, outward) = run(&inputs);
    for canary in canaries {
        assert!(!outward.contains(canary), "CLI leaked {canary}: {outward}");
    }
    assert_eq!(report["resume"], Value::Null);
    assert_eq!(report["mock_rules"], Value::Null);
    assert_eq!(report["spy_file"], Value::Null);
    let result = &report["results"][0];
    assert_eq!(result["status"], "ok", "{report}");
    assert_eq!(result["domain"], "hidden", "{report}");
    assert_eq!(result.get("skills"), None, "{report}");
    assert_eq!(result["command"], serde_json::json!([]), "{report}");
    sealed.assert_nothing_shared_holds(&scratch, &canaries, &[&skill_file, &rules, &spy]);

    // Only the domain record, read with the key, says what the run was handed.
    let pointers = std::fs::read_to_string(&sealed.pointer).unwrap();
    let pointer: Value = serde_json::from_str(pointers.lines().last().unwrap()).unwrap();
    let full = sealed.decrypt(pointer["history_id"].as_str().unwrap());
    for held in ["skill-name-canary", "resume-canary", "prompt-canary"] {
        assert!(
            full.contains(held),
            "the domain record lacks {held}: {full}"
        );
    }
}

/// Wait for `condition`, as a supervisor would wait for a turn to be in flight.
#[cfg(unix)]
fn wait_until(label: &str, mut condition: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !condition() {
        assert!(std::time::Instant::now() < deadline, "timed out: {label}");
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

#[cfg(unix)]
#[test]
fn sealed_run_is_interrupted_through_the_cli_with_only_shape_outside() {
    use oneharness_core::io::confidentiality::Domain;
    use std::process::Stdio;
    // The control socket is bound inside the live area at an address longer
    // than any unix-socket address (104 bytes on macOS, 108 on Linux) — here
    // through a long session name, since a root that deep leaves no room for
    // Claude Code's own sandbox socket: the run binds it there and the
    // interrupt reaches it there.
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "si").unwrap();
    let sealed = sealed(&scratch);
    let session = "w".repeat(60);
    let config =
        oneharness_core::domain::config::parse(&std::fs::read_to_string(&sealed.config).unwrap())
            .unwrap();
    let domain = Domain::from_config(&config).unwrap().unwrap();
    // The supervisor's area: the run and its interrupt both inherit it.
    let live = domain.open_live("s").unwrap();
    let turn_log = scratch.join("turn.log");
    let sealed_cli = || {
        let mut command = cli();
        command
            .envs(live.child_env())
            .env("ONEHARNESS_CONFIG", &sealed.config)
            .current_dir(live.work_dir());
        command
    };

    let run = sealed_cli()
        .args(["run", "--control", "--session", &session, "--cwd"])
        .arg(live.work_dir())
        .args(["--prompt", "prompt-canary", "--format", "json"])
        .env("ANTHROPIC_API_KEY", "synthetic-key")
        .env("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT)
        .env("MOCK_TURN_LOG", &turn_log)
        .env("MOCK_TURN_HOLD", "1")
        .env(
            "MOCK_STDOUT",
            r#"{"type":"system","subtype":"init","apiKeySource":"ANTHROPIC_API_KEY","session_id":"session-canary"}"#,
        )
        .env(
            "MOCK_TURN_RESULT",
            r#"{"type":"result","subtype":"success","session_id":"session-canary","result":"reply-canary"}"#,
        )
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The billing handshake passed and the turn is genuinely in flight.
    wait_until("the sealed turn to start", || {
        std::fs::read_to_string(&turn_log).is_ok_and(|log| log.contains("prompt-canary"))
    });

    let interrupt = |input: Option<&str>| {
        let mut command = sealed_cli();
        command.args(["interrupt", "--session", &session, "--format", "json"]);
        if let Some(input) = input {
            command.args(["--input", input]);
        }
        command.output().unwrap()
    };
    let delivered = interrupt(Some("redirect-canary"));
    let output = run.wait_with_output().unwrap();
    // Nobody is listening once the run has returned.
    let refused = interrupt(None);

    let canaries = [
        "prompt-canary",
        "redirect-canary",
        "reply-canary",
        "session-canary",
    ];
    let mut outward = String::new();
    for output in [&delivered, &output, &refused] {
        outward.push_str(&String::from_utf8_lossy(&output.stdout));
        outward.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    for canary in canaries.iter().chain(&["root-path-canary"]) {
        assert!(!outward.contains(canary), "CLI leaked {canary}: {outward}");
    }
    assert!(delivered.status.success(), "{outward}");
    let answer: Value = serde_json::from_slice(&delivered.stdout).unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["mechanism"], "claude-control-request");
    sealed.assert_ran(&output, &outward);
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["results"][0]["domain"], "hidden", "{report}");
    assert_eq!(refused.status.code(), Some(1), "{outward}");
    let answer: Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert_eq!(answer["error"], "interrupt refused", "{answer}");

    // The harness really received the control frame and the redirection.
    let log = std::fs::read_to_string(&turn_log).unwrap();
    assert!(
        log.contains("INTERRUPTED") && log.contains("redirect-canary"),
        "{log}"
    );
    // Plaintext lasts as long as the supervisor's area: once that closes,
    // nothing shared and nothing under the root holds any of it.
    let ids = live.history_ids().unwrap();
    assert_eq!(ids.len(), 1, "{ids:?}");
    live.close().unwrap();
    sealed.assert_nothing_shared_holds(&scratch, &canaries, &[&turn_log]);

    // The run attached sealing to its own control channel, and the interrupt
    // CLI sealed its side: both read back, with the key, in the run's session.
    let full = sealed.decrypt(&ids[0]);
    for canary in canaries {
        assert!(full.contains(canary), "decrypt missing {canary}: {full}");
    }
    let evidence: Vec<Value> = full
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["type"] == "interrupt")
        .collect();
    assert!(
        evidence.iter().any(|line| line.get("evidence").is_some()),
        "the run sealed no interrupt evidence: {evidence:?}"
    );
    assert_eq!(
        evidence
            .iter()
            .filter(|line| line.get("raw_response").is_some())
            .count(),
        2,
        "the interrupt CLI seals each request it sent: {evidence:?}"
    );
}

/// The `interrupt` lines of a sealed session, decrypted by the real CLI.
#[cfg(unix)]
fn interrupt_lines(sealed: &Sealed, id: &str) -> Vec<Value> {
    sealed
        .decrypt(id)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["type"] == "interrupt")
        .collect()
}

#[cfg(unix)]
#[test]
fn an_interrupt_is_sealed_under_its_own_session_among_several_sharing_a_live_area() {
    use oneharness_core::io::confidentiality::Domain;
    use std::process::Stdio;
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "sm").unwrap();
    let sealed = sealed(&scratch);
    let config =
        oneharness_core::domain::config::parse(&std::fs::read_to_string(&sealed.config).unwrap())
            .unwrap();
    let domain = Domain::from_config(&config).unwrap().unwrap();
    // One supervisor's area, inherited by two concurrent sessions and by
    // every interrupt sent to either.
    let live = domain.open_live("s").unwrap();
    let sealed_cli = || {
        let mut command = cli();
        command
            .envs(live.child_env())
            .env("ONEHARNESS_CONFIG", &sealed.config)
            .current_dir(live.work_dir());
        command
    };
    let start = |session: &str| {
        let turn_log = scratch.join(format!("{session}.log"));
        let run = sealed_cli()
            .args(["run", "--control", "--session", session, "--cwd"])
            .arg(live.work_dir())
            .args(["--prompt", "prompt-canary", "--format", "json"])
            .env("ANTHROPIC_API_KEY", "synthetic-key")
            .env("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT)
            .env("MOCK_TURN_LOG", &turn_log)
            .env("MOCK_TURN_HOLD", "1")
            .env(
                "MOCK_STDOUT",
                r#"{"type":"system","subtype":"init","apiKeySource":"ANTHROPIC_API_KEY","session_id":"session-canary"}"#,
            )
            .env(
                "MOCK_TURN_RESULT",
                r#"{"type":"result","subtype":"success","session_id":"session-canary","result":"reply-canary"}"#,
            )
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        wait_until("the sealed turn to start", || {
            std::fs::read_to_string(&turn_log).is_ok_and(|log| log.contains("prompt-canary"))
        });
        run
    };
    let interrupt = |session: &str, input: &str| {
        sealed_cli()
            .args(["interrupt", "--session", session, "--format", "json"])
            .args(["--input", input])
            .output()
            .unwrap()
    };

    // `first` starts before `second`, so the area's ledger ends in `second`'s
    // id while `first` is the session interrupted.
    let first = start("first");
    let first_id = live.history_ids().unwrap();
    assert_eq!(first_id.len(), 1, "{first_id:?}");
    let second = start("second");
    let ids = live.history_ids().unwrap();
    assert_eq!(ids.len(), 2, "{ids:?}");
    assert_eq!(ids[0], first_id[0]);

    let delivered = interrupt("first", "redirect-first-canary");
    assert!(
        delivered.status.success(),
        "{}",
        String::from_utf8_lossy(&delivered.stderr)
    );
    assert!(first.wait_with_output().unwrap().status.success());
    // Both sides of the interrupt — the run's own evidence and the frames the
    // CLI exchanged — are in `first`'s record; `second`'s holds neither.
    let own = interrupt_lines(&sealed, &ids[0]);
    assert!(
        own.iter().any(|line| line.get("evidence").is_some()),
        "the run sealed no interrupt evidence under its own session: {own:?}"
    );
    assert_eq!(
        own.iter()
            .filter(|line| line.get("raw_response").is_some())
            .count(),
        1,
        "{own:?}"
    );
    assert!(
        own.iter()
            .all(|line| line.to_string().contains("redirect-first-canary")),
        "{own:?}"
    );
    let other = interrupt_lines(&sealed, &ids[1]);
    assert!(
        other.is_empty(),
        "another session holds the interrupt: {other:?}"
    );

    // A session no run began in this area has no record to hold an
    // interrupt: it is refused outright, and nothing is written anywhere.
    let unknown = interrupt("nobody", "redirect-nobody-canary");
    assert_eq!(unknown.status.code(), Some(2));
    assert!(unknown.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&unknown.stderr).contains("canary"));
    assert_eq!(interrupt_lines(&sealed, &ids[0]).len(), own.len());
    assert!(interrupt_lines(&sealed, &ids[1]).is_empty());

    // The other session is still running and still its own: its interrupt
    // lands in its record and adds nothing to the first's.
    let delivered = interrupt("second", "redirect-second-canary");
    assert!(
        delivered.status.success(),
        "{}",
        String::from_utf8_lossy(&delivered.stderr)
    );
    assert!(second.wait_with_output().unwrap().status.success());
    let other = interrupt_lines(&sealed, &ids[1]);
    assert_eq!(
        other
            .iter()
            .filter(|line| line.get("raw_response").is_some())
            .count(),
        1,
        "{other:?}"
    );
    assert!(
        other
            .iter()
            .all(|line| line.to_string().contains("redirect-second-canary")),
        "{other:?}"
    );
    assert_eq!(interrupt_lines(&sealed, &ids[0]).len(), own.len());
    live.close().unwrap();
}
