// llmlint: ignore-file[e2e_not_mocked] Every journey here asserts what the domain boundary lets out of a sealed run's transcript, so it needs a transcript holding a canary in each channel: the paid, authenticated Claude Code and Codex CLIs cannot run in the deterministic gate, so only that harness subprocess is replaced, at the variant `bin` / `--bin` seam, while the built `oneharness`, the domain store, its encryption and every file are real; the transcripts are captured Claude Code and Codex shapes, and `just skill-isolation` drives the real CLIs through the same sealed path.
//! The shared boundary is observed as a consumer sees it: a real CLI, files,
//! and an audited decrypt, with a distinct marker for each content channel.
use oneharness_core::io::scratch::ScratchDir;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Whether this build runs on native Windows, where a sealed Claude Code turn
/// is refused before spawn (Claude Code has no sandbox there), so the
/// journey drives sealed Codex instead. The one platform switch in this file,
/// so the Windows path can be simulated on another host.
const NATIVE_WINDOWS: bool = cfg!(windows);

/// The sealed harness the journey drives: Claude Code, or Codex on native
/// Windows. Its subject is which content channels cross the domain
/// boundary, which each harness's transcript carries alike.
const VEHICLE: &str = if NATIVE_WINDOWS {
    "codex"
} else {
    "claude-code"
};

/// Claude Code's transcript, one marker per content channel.
const CLAUDE_TRANSCRIPT: &str = concat!(
    "{\"type\":\"system\",\"subtype\":\"init\",\"apiKeySource\":\"ANTHROPIC_API_KEY\",\"session_id\":\"session-canary\"}\n",
    "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"call-canary\",\"name\":\"tool-name-canary\",\"input\":{\"value\":\"tool-input-canary\"}}]}}\n",
    "{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"call-canary\",\"content\":\"tool-output-canary\"}]}}\n",
    "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"skill-call\",\"name\":\"Skill\",\"input\":{\"skill\":\"skill-name-canary\"}}]}}\n",
    "{\"type\":\"result\",\"result\":\"reply-canary\",\"session_id\":\"session-canary\"}\n");

/// Codex's `exec --json` transcript, with the same marker per channel: an
/// MCP tool call's name, input and output, a skill read by its command, and
/// the reply, which names the session marker (a Codex thread id is a UUID).
/// Each tool item opens with `item.started`, as Codex's do, so the run's
/// history carries its timing.
const CODEX_TRANSCRIPT: &str = concat!(
    "{\"type\":\"thread.started\",\"thread_id\":\"0198f0d0-7b31-7000-8000-00000000c0de\"}\n",
    "{\"type\":\"turn.started\"}\n",
    "{\"type\":\"item.started\",\"item\":{\"id\":\"call-canary\",\"type\":\"mcp_tool_call\",\"server\":\"server\",\"tool\":\"tool-name-canary\",\"arguments\":{\"value\":\"tool-input-canary\"},\"result\":null,\"status\":\"in_progress\"}}\n",
    "{\"type\":\"item.completed\",\"item\":{\"id\":\"call-canary\",\"type\":\"mcp_tool_call\",\"server\":\"server\",\"tool\":\"tool-name-canary\",\"arguments\":{\"value\":\"tool-input-canary\"},\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"tool-output-canary\"}]},\"status\":\"completed\"}}\n",
    "{\"type\":\"item.started\",\"item\":{\"id\":\"item_2\",\"type\":\"command_execution\",\"command\":\"cat skills/skill-name-canary/SKILL.md\",\"aggregated_output\":\"\",\"exit_code\":null,\"status\":\"in_progress\"}}\n",
    "{\"type\":\"item.completed\",\"item\":{\"id\":\"item_2\",\"type\":\"command_execution\",\"command\":\"cat skills/skill-name-canary/SKILL.md\",\"aggregated_output\":\"\",\"exit_code\":0,\"status\":\"completed\"}}\n",
    "{\"type\":\"item.completed\",\"item\":{\"id\":\"item_3\",\"type\":\"agent_message\",\"text\":\"reply-canary session-canary\"}}\n",
    "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":1,\"cached_input_tokens\":0,\"cache_write_input_tokens\":0,\"output_tokens\":1,\"reasoning_output_tokens\":0}}\n",
);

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
    command.env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION);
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
#[test]
fn sealed_cli_content_is_only_in_the_audited_domain_record() {
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dcs").unwrap();
    let root = scratch.join("root-path-canary");
    let key = scratch.join("key");
    let shared = scratch.join("shared");
    let pointer = shared.join("pointer");
    let cfg = scratch.join("oneharness.toml");
    let harness_env = scratch.join("harness-env.json");
    std::fs::write(&key, [9u8; 32]).unwrap();
    oneharness_core::io::confidentiality::restrict_to_owner(&key).unwrap();
    std::fs::write(
        &cfg,
        format!(
            r#"
domain = "hidden"
harnesses = ["{VEHICLE}:cleared"]
history_dir = '{}'
history_pointer_file = '{}'
[domains.hidden]
root = '{}'
key = {{ file = '{}' }}
billing = "api-key"
[harness.{VEHICLE}.variant.cleared]
bin = '{}'
billing = "api-key"
cleared_domains = ["hidden"]
{key}
"#,
            shared.display(),
            pointer.display(),
            root.display(),
            key.display(),
            binary("oneharness-mock-harness").display(),
            // A sealed Codex turn logs its own key into the run's home.
            key = if VEHICLE == "codex" {
                "env = { OPENAI_API_KEY = 'synthetic-key' }"
            } else {
                ""
            },
        ),
    )
    .unwrap();
    let checked = key_check();
    let stdout = if VEHICLE == "codex" {
        CODEX_TRANSCRIPT
    } else {
        CLAUDE_TRANSCRIPT
    };
    let canaries = [
        "skill-name-canary",
        "prompt-canary",
        "reply-canary",
        "session-canary",
        "tool-name-canary",
        "tool-input-canary",
        "tool-output-canary",
        "call-canary",
        "root-path-canary",
    ];
    for (format, stream) in [
        ("json", "--no-stream"),
        ("text", "--no-stream"),
        ("json", "--stream"),
        ("text", "--stream"),
    ] {
        // The run starts inside the live area `domain exec` opens for it.
        let output = cli().args(["domain", "exec", "hidden", "--config"]).arg(&cfg)
            .args(["--", "sh", "-c", r#"cd "$_ONEHARNESS_DOMAIN_LIVE/work" && exec "$@""#, "sh"])
            .arg(binary("oneharness"))
            .args(["run", "--config"]).arg(&cfg)
            .args([stream, "--prompt", "prompt-canary", "--format", format, "--timeout", "5"])
            .env_remove("ONEHARNESS_NO_CONFIG").env_remove("ONEHARNESS_DOMAIN")
            .envs(if VEHICLE == "codex" {
                vec![("ONEHARNESS_CODEX_KEY_CHECK_URL", checked.as_str())]
            } else {
                vec![
                    ("ANTHROPIC_API_KEY", "synthetic-key"),
                    ("MOCK_BILLING_ACCOUNT", r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#),
                ]
            })
            .env("MOCK_STDOUT", stdout)
            .env("MOCK_ENV_FILE", &harness_env).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let outward = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        if format == "json" && stream == "--stream" {
            let frames: Vec<serde_json::Value> = String::from_utf8_lossy(&output.stdout)
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            assert!(
                frames.iter().any(|frame| frame["type"] == "event"),
                "{frames:?}"
            );
        }
        for canary in canaries {
            assert!(!outward.contains(canary), "CLI leaked {canary}: {outward}");
        }
    }
    for path in files(&shared) {
        let content = std::fs::read_to_string(&path).unwrap();
        for canary in canaries {
            assert!(
                !content.contains(canary),
                "shared file {} leaked {canary}",
                path.display()
            );
        }
    }
    let assert_index_domains = || {
        let mut kinds = std::collections::BTreeSet::new();
        for path in files(&shared.join(".index.d")) {
            if path
                .extension()
                .is_some_and(|extension| extension == "ndjson")
            {
                for line in std::fs::read_to_string(path).unwrap().lines() {
                    let entry: serde_json::Value = serde_json::from_str(line).unwrap();
                    if matches!(entry["kind"].as_str(), Some("run" | "event")) {
                        assert_eq!(entry["domain"], "hidden", "{entry}");
                        kinds.insert(entry["kind"].as_str().unwrap().to_owned());
                    }
                }
            }
        }
        assert!(kinds.contains("run"));
        assert!(kinds.contains("event"));
    };
    assert_index_domains();
    std::fs::remove_dir_all(shared.join(".index.d")).unwrap();
    let reindexed = cli()
        .args(["history", "reindex", "--history-dir"])
        .arg(&shared)
        .arg("--no-config")
        .output()
        .unwrap();
    assert!(reindexed.status.success(), "{reindexed:?}");
    assert_index_domains();
    assert_eq!(std::fs::read_dir(root.join("live")).unwrap().count(), 0);
    let ids: Vec<String> = std::fs::read_to_string(pointer)
        .unwrap()
        .lines()
        .map(|line| {
            let pointer: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(pointer["domain"], "hidden");
            pointer["history_id"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(ids.len(), 4);
    // Every harness a run spawns is handed the run it serves, and no session
    // the run was not given.
    let env: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&harness_env).unwrap()).unwrap();
    // Only the attribution variables reach a message, never the rest of the
    // inherited environment.
    let handed = (env.get("ONEHARNESS_RUN_ID"), env.get("ONEHARNESS_SESSION"));
    assert!(
        handed
            .0
            .and_then(serde_json::Value::as_str)
            .is_some_and(|id| ids.iter().any(|known| known == id)),
        "{handed:?}"
    );
    assert!(handed.1.is_none(), "{handed:?}");
    let read = |id: &str| {
        let mut command = cli();
        command
            .args(["history", "show", "--domain", "hidden", id, "--config"])
            .arg(&cfg)
            .env_remove("ONEHARNESS_NO_CONFIG");
        command
    };
    // A reader inside the domain: the same read, through `domain exec`.
    let inside = |id: &str| {
        let mut command = cli();
        command
            .args(["domain", "exec", "hidden", "--config"])
            .arg(&cfg)
            .arg("--")
            .arg(binary("oneharness"))
            .args(["history", "show", "--domain", "hidden", id, "--config"])
            .arg(&cfg)
            .env_remove("ONEHARNESS_NO_CONFIG");
        command
    };
    for id in &ids {
        let output = inside(id).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let full = String::from_utf8(output.stdout).unwrap();
        for canary in &canaries[..7] {
            assert!(full.contains(canary), "decrypt missing {canary}");
        }
    }
    // From outside the domain the same read is refused, whether or not its
    // key can be read: membership is decided before any key is opened, so
    // the refusal is the same either way and never a key error.
    let id = &ids[0];
    let refused = read(id).output().unwrap();
    let away = scratch.join("key-away");
    std::fs::rename(&key, &away).unwrap();
    let keyless = read(id)
        .env("ONEHARNESS_RUN_ID", READER_RUN)
        .env("ONEHARNESS_SESSION", "reader-session")
        .output()
        .unwrap();
    std::fs::rename(&away, &key).unwrap();
    for output in [&refused, &keyless] {
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("decrypts only from inside the domain"),
            "{stderr}"
        );
        assert!(!stderr.contains("key"), "{stderr}");
        for canary in canaries {
            assert!(
                !stderr.contains(canary),
                "the refusal leaked {canary}: {stderr}"
            );
        }
        assert!(!stderr.contains(&*root.to_string_lossy()), "{stderr}");
        assert!(!stderr.contains(&*scratch.to_string_lossy()), "{stderr}");
    }
    assert_eq!(refused.stderr, keyless.stderr);
    // A read inside the domain whose caller runs under a run and a session.
    let attributed = inside(id)
        .env("ONEHARNESS_RUN_ID", READER_RUN)
        .env("ONEHARNESS_SESSION", "reader-session")
        .output()
        .unwrap();
    assert!(attributed.status.success(), "{attributed:?}");
    // The audit names every reader: the verb it ran, whether it was inside,
    // and the run and session it ran under, with neither content nor key.
    let audit = std::fs::read_to_string(root.join("audit.jsonl")).unwrap();
    for canary in canaries {
        assert!(!audit.contains(canary), "the audit leaked {canary}");
    }
    for key_material in ["\t\t\t\t", "09090909", "CQkJCQkJ"] {
        assert!(
            !audit.contains(key_material),
            "the audit holds key material"
        );
    }
    let entries: Vec<serde_json::Value> = audit
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|entry: &serde_json::Value| entry["ref"] == format!("hidden:history/{id}"))
        .map(|mut entry| {
            for volatile in ["at", "pid"] {
                entry.as_object_mut().unwrap().remove(volatile);
            }
            entry
        })
        .collect();
    let entry = |outcome: &str, member: bool, attributed: bool| {
        let mut entry = serde_json::json!({
            "reader": "oneharness history show",
            "ref": format!("hidden:history/{id}"),
            "outcome": outcome,
        });
        if member {
            entry["membership"] = "hidden".into();
        }
        if attributed {
            entry["run_id"] = READER_RUN.into();
            entry["session"] = "reader-session".into();
        }
        entry
    };
    assert_eq!(
        entries,
        [
            entry("permitted", true, false),
            entry("refused", false, false),
            entry("refused", false, true),
            entry("permitted", true, true),
        ]
    );
}

/// A run id a reader's environment carries (a canonical UUIDv7).
const READER_RUN: &str = "01890a5d-ac96-774b-bcce-b302099a8057";

/// Every file under `path` with its content, by path.
#[cfg(unix)]
fn listing(path: &Path) -> std::collections::BTreeMap<PathBuf, String> {
    files(path)
        .into_iter()
        .map(|file| {
            // Lossy text, so a file that should not be there is readable in
            // the failure that reports it.
            let content = String::from_utf8_lossy(&std::fs::read(&file).unwrap()).into_owned();
            (file, content)
        })
        .collect()
}

#[cfg(unix)]
#[test]
fn export_content_and_check_output_are_only_in_the_audited_domain_record() {
    use oneharness_core::domain::config::DomainDeclaration;
    use oneharness_core::io::confidentiality::{Domain, ExportRequest};
    use std::os::unix::fs::PermissionsExt;

    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dce").unwrap();
    // What the journey itself holds the canaries in: the caller's input and
    // the check that prints them. Everything else is what the export wrote.
    let fixtures = scratch.join("fixtures");
    let outside = scratch.join("outside");
    let root = scratch.join("root");
    // The export's temporary directory is inside the listed tree too.
    let tmp = outside.join("tmp");
    for directory in [&fixtures, &outside, &tmp] {
        std::fs::create_dir(directory).unwrap();
    }
    let check = fixtures.join("check");
    std::fs::write(
        &check,
        "#!/bin/sh\ninput=$(cat)\necho check-stdout-canary\necho check-stderr-canary >&2\n\
         case \"$input\" in *failing-content-canary*) exit 1;; esac\n",
    )
    .unwrap();
    std::fs::set_permissions(&check, std::fs::Permissions::from_mode(0o755)).unwrap();
    let declaration = format!(
        "root = '{}'\nkey = {{ file = '{}' }}\n[[export.note]]\nname = 'scan'\ncommand = ['{}']\n",
        root.display(),
        fixtures.join("key").display(),
        check.display()
    );
    let cfg = outside.join("oneharness.toml");
    std::fs::write(
        &cfg,
        format!(
            "history = true\nhistory_dir = '{}'\nhistory_pointer_file = '{}'\n[domains.hidden]\n{}",
            outside.join("shared").display(),
            outside.join("pointer").display(),
            declaration.replace("[[export.note]]", "[[domains.hidden.export.note]]")
        ),
    )
    .unwrap();
    let domain = Domain::new(
        "hidden".into(),
        toml::from_str::<DomainDeclaration>(&declaration).unwrap(),
    )
    .unwrap();
    domain.init().unwrap();
    let canaries = [
        "passing-content-canary",
        "failing-content-canary",
        "check-stdout-canary",
        "check-stderr-canary",
    ];
    let before = listing(&outside);
    for (content, code) in [("passing-content-canary", 0), ("failing-content-canary", 1)] {
        let input = fixtures.join("input.json");
        std::fs::write(&input, format!(r#"{{"content":{{"text":"{content}"}}}}"#)).unwrap();
        for json in [true, false] {
            let mut command = cli();
            command
                .args(["domain", "export", "--domain", "hidden", "--kind", "note"])
                .arg("--input")
                .arg(&input)
                .arg("--config")
                .arg(&cfg)
                .env("TMPDIR", &tmp)
                .current_dir(&outside);
            if json {
                command.arg("--json");
            }
            let output = command.output().unwrap();
            assert_eq!(output.status.code(), Some(code), "{output:?}");
            let outward = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            for canary in canaries {
                assert!(
                    !outward.contains(canary),
                    "export leaked {canary}: {outward}"
                );
            }
            if json {
                // The verdict keeps each check's name and outcome, and nothing else.
                let verdict: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
                let outcome = if code == 0 { "pass" } else { "fail" };
                assert_eq!(
                    verdict,
                    serde_json::json!({"verdict": outcome, "checks": [{"name": "scan", "verdict": outcome}]})
                );
            }
        }
    }
    // Nothing outside the root changed: no shared history, index or pointer,
    // and no other file, was written.
    assert_eq!(listing(&outside), before);
    // Under the root nothing holds a canary in the clear, and no live area
    // was left behind.
    for (path, content) in listing(&root) {
        for canary in canaries {
            assert!(
                !content.contains(canary),
                "{} holds {canary}",
                path.display()
            );
        }
    }
    // The checks ran in a live area the export opened and closed.
    assert_eq!(std::fs::read_dir(root.join("live")).unwrap().count(), 0);
    // A library error names nothing of the request it refused.
    let request = ExportRequest {
        kind: "note".into(),
        content: serde_json::json!("library-content-canary"),
        history_ids: vec!["../library-id-canary".into()],
    };
    let described = format!("{request:?}");
    let error = domain.export(request).unwrap_err();
    for text in [described, format!("{error} {error:?}")] {
        assert!(!text.contains("canary"), "{text}");
    }
    // Every canary reads back, with the key, from the export records.
    let store = domain.store().unwrap();
    let mut records = String::new();
    for record in files(&root.join("history/export")) {
        let id = record.file_name().unwrap().to_str().unwrap();
        let reference = format!("hidden:export/{id}").parse().unwrap();
        records
            .push_str(&String::from_utf8(store.get(&reference, "canary-sweep").unwrap()).unwrap());
    }
    for canary in canaries {
        assert!(records.contains(canary), "the export records lack {canary}");
    }
    assert_eq!(records.lines().count(), 4);
}
