// llmlint: ignore-file[e2e_not_mocked] Every journey here asserts where a sealed run's failure, schema and fallback output is stored, which needs a harness that fails on demand: the paid, authenticated Claude Code and Codex CLIs cannot run in the deterministic gate, so only that harness subprocess is replaced, at the variant `bin` / `--bin` seam, while the built `oneharness`, the domain store, its encryption and every file are real; `just skill-isolation` drives the real CLIs through the same sealed path.
//! Failure, fallback and schema content crosses only the encrypted boundary.
use oneharness_core::io::scratch::ScratchDir;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Whether this build runs on native Windows, where a sealed Claude Code turn
/// is refused before spawn (Claude Code has no sandbox there), so the
/// journey drives sealed Codex instead. The one platform switch in this file,
/// so the Windows path can be simulated on another host.
const NATIVE_WINDOWS: bool = cfg!(windows);

/// The sealed harness the journey drives: Claude Code, or Codex on native
/// Windows. Its subject is what crosses the domain boundary, which is the
/// same whichever harness carries the turn.
const VEHICLE: &str = if NATIVE_WINDOWS {
    "codex"
} else {
    "claude-code"
};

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

/// One Codex `exec --json` turn whose final message is `text`.
fn codex_turn(text: &str) -> String {
    [
        json!({"type": "thread.started", "thread_id": "0198f0d0-7b31-7000-8000-00000000fa11"}),
        json!({"type": "turn.started"}),
        json!({"type": "item.completed", "item": {"id": "item_0", "type": "agent_message", "text": text}}),
        json!({"type": "turn.completed", "usage": {"input_tokens": 1, "cached_input_tokens": 0,
            "cache_write_input_tokens": 0, "output_tokens": 1, "reasoning_output_tokens": 0}}),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n")
}

/// One Codex `exec --json` turn that failed with `message`.
fn codex_failed_turn(message: &str) -> String {
    [
        json!({"type": "thread.started", "thread_id": "0198f0d0-7b31-7000-8000-00000000fa12"}),
        json!({"type": "turn.started"}),
        json!({"type": "error", "message": message}),
        json!({"type": "turn.failed", "error": {"message": message}}),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n")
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
        if key.to_string_lossy().starts_with("ONEHARNESS_")
            || key.to_string_lossy().starts_with("MOCK_")
        {
            command.env_remove(key);
        }
    }
    command.env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION);
    command
}
fn files(path: &Path) -> BTreeSet<PathBuf> {
    let mut found = BTreeSet::new();
    for entry in std::fs::read_dir(path).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.insert(path);
        }
    }
    found
}
fn env_table(stdout: &str, stderr: &str, exit: i32) -> String {
    // A sealed Codex turn logs its own key into the run's home.
    let key = if VEHICLE == "codex" {
        "OPENAI_API_KEY = 'synthetic-key', "
    } else {
        ""
    };
    format!(
        "{{ {key}MOCK_STDOUT = {}, MOCK_STDERR = {}, MOCK_EXIT = '{}' }}",
        serde_json::to_string(stdout).unwrap(),
        serde_json::to_string(stderr).unwrap(),
        exit
    )
}

#[test]
fn sealed_failures_schema_errors_and_fallback_are_shape_only() {
    let checked = key_check();
    for scenario in ["failure", "schema", "fallback"] {
        let views = if scenario == "schema" {
            vec!["json", "text"]
        } else {
            vec!["json", "text", "stream"]
        };
        for view in views {
            let scratch = ScratchDir::under(
                &oneharness_e2e::short_temp_root(),
                &format!("{}{}", &scenario[..2], &view[..1]),
            )
            .unwrap();
            let root = scratch.join("failure-root-canary");
            let key = scratch.join("key");
            let shared = scratch.join("shared");
            let pointer = shared.join("pointer");
            let config = scratch.join("oneharness.toml");
            let schema = scratch.join("schema.json");
            std::fs::write(&key, [13u8; 32]).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
            }
            std::fs::write(&schema, r#"{"type":"object","required":["schema-error-canary"],"properties":{"schema-error-canary":{"type":"string"}}}"#).unwrap();
            let first_stdout = match (VEHICLE, scenario == "schema") {
                ("codex", true) => codex_turn("schema-reply-canary {\"schema-output-canary\":true}"),
                ("codex", false) => codex_failed_turn("exceeded retry limit, last status: 429 Too Many Requests: rate limit reached failure-stdout-canary"),
                (_, true) => json!({"type":"result","result":"schema-reply-canary","structured_output":{"schema-output-canary":true}}).to_string(),
                (_, false) => json!({"type":"result","is_error":true,"result":"Not logged in · Please run /login failure-stdout-canary"}).to_string(),
            };
            let second_stdout = if VEHICLE == "codex" {
                codex_turn("fallback-reply-canary")
            } else {
                json!({"type":"result","result":"fallback-reply-canary"}).to_string()
            };
            let chain = if scenario == "fallback" {
                format!("[\"{VEHICLE}:first\",\"{VEHICLE}:second\"]")
            } else {
                format!("[\"{VEHICLE}:first\"]")
            };
            std::fs::write(
                &config,
                format!(
                    r#"
domain = "hidden"
harnesses = {chain}
history_dir = '{}'
history_pointer_file = '{}'
[domains.hidden]
root = '{}'
key = {{file = '{}'}}
billing = "api-key"
[harness.{VEHICLE}.variant.first]
bin = '{}'
billing = "api-key"
cleared_domains = ["hidden"]
env = {}
[harness.{VEHICLE}.variant.second]
bin = '{}'
billing = "api-key"
cleared_domains = ["hidden"]
env = {}
"#,
                    shared.display(),
                    pointer.display(),
                    root.display(),
                    key.display(),
                    binary("oneharness-mock-harness").display(),
                    env_table(
                        &first_stdout,
                        "failure-stderr-canary",
                        if scenario == "schema" { 0 } else { 7 }
                    ),
                    binary("oneharness-mock-harness").display(),
                    env_table(&second_stdout, "fallback-stderr-canary", 0)
                ),
            )
            .unwrap();
            let before = files(&scratch);
            let canaries = [
                "failure-root-canary",
                "failure-prompt-canary",
                "failure-stdout-canary",
                "failure-stderr-canary",
                "fallback-reply-canary",
                "fallback-stderr-canary",
                "schema-reply-canary",
                "schema-output-canary",
                "schema-error-canary",
            ];
            // The run starts inside the live area `domain exec` opens for it.
            let mut command = cli();
            command
                .args(["domain", "exec", "hidden", "--config"])
                .arg(&config)
                .args([
                    "--",
                    "sh",
                    "-c",
                    r#"cd "$_ONEHARNESS_DOMAIN_LIVE/work" && exec "$@""#,
                    "sh",
                ])
                .arg(binary("oneharness"))
                .args(["run", "--config"])
                .arg(&config)
                .args(["--prompt", "failure-prompt-canary", "--timeout", "5"]);
            if VEHICLE == "codex" {
                command.env("ONEHARNESS_CODEX_KEY_CHECK_URL", &checked);
            } else {
                command
                    .env("ANTHROPIC_API_KEY", "synthetic-key")
                    .env("MOCK_BILLING_ACCOUNT", r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#);
            }
            if view == "stream" {
                command.args(["--stream", "--format", "json"]);
            } else {
                command.args(["--format", view]);
            }
            if scenario == "schema" {
                command
                    .arg("--schema")
                    .arg(&schema)
                    .args(["--schema-max-retries", "0"]);
            }
            let output = command.output().unwrap();
            assert_eq!(
                output.status.code(),
                Some(if scenario == "fallback" { 0 } else { 1 }),
                "{scenario}/{view}: {}\n{}",
                String::from_utf8_lossy(&output.stderr),
                String::from_utf8_lossy(&output.stdout)
            );
            let stdout = String::from_utf8(output.stdout).unwrap();
            let stderr = String::from_utf8(output.stderr).unwrap();
            for canary in canaries {
                assert!(
                    !stdout.contains(canary) && !stderr.contains(canary),
                    "{scenario}/{view} CLI leaked {canary}"
                );
            }
            if view != "text" {
                let report: Value = if view == "stream" {
                    serde_json::from_str::<Value>(stdout.lines().last().unwrap()).unwrap()["report"]
                        .clone()
                } else {
                    serde_json::from_str(&stdout).unwrap()
                };
                if scenario == "schema" {
                    assert_eq!(report["results"][0]["schema_valid"], false, "{report}");
                    assert!(report["results"][0]["schema_error"].is_null(), "{report}");
                } else {
                    // A refused login on Claude Code; a rate limit on Codex.
                    let kind = if VEHICLE == "codex" {
                        "rate_limit"
                    } else {
                        "auth"
                    };
                    assert_eq!(report["results"][0]["exit_code"], 7, "{report}");
                    assert_eq!(report["results"][0]["failure_kind"], kind, "{report}");
                }
                if scenario == "fallback" {
                    let second = format!("{VEHICLE}:second");
                    assert_eq!(report["fallback"]["ran"], second.as_str(), "{report}");
                    assert_eq!(report["results"].as_array().unwrap().len(), 2);
                    assert_eq!(report["results"][1]["harness_id"], second.as_str());
                    assert_eq!(report["results"][1]["status"], "ok");
                }
            }
            for path in files(&scratch).difference(&before) {
                let content = std::fs::read(path).unwrap();
                for canary in canaries {
                    if !path.starts_with(&root) {
                        assert!(
                            !path.to_string_lossy().contains(canary),
                            "shared path leaked {canary}"
                        );
                    }
                    assert!(
                        !String::from_utf8_lossy(&content).contains(canary),
                        "{scenario}/{view} file {} leaked {canary}",
                        path.display()
                    );
                }
            }
            assert_eq!(std::fs::read_dir(root.join("live")).unwrap().count(), 0);
            let mut full = String::new();
            for line in std::fs::read_to_string(&pointer).unwrap().lines() {
                let pointer: Value = serde_json::from_str(line).unwrap();
                assert_eq!(pointer["domain"], "hidden");
                let decrypted = cli()
                    .args([
                        "history",
                        "show",
                        "--domain",
                        "hidden",
                        pointer["history_id"].as_str().unwrap(),
                        "--config",
                    ])
                    .arg(&config)
                    .output()
                    .unwrap();
                assert!(
                    decrypted.status.success(),
                    "{}",
                    String::from_utf8_lossy(&decrypted.stderr)
                );
                full.push_str(&String::from_utf8(decrypted.stdout).unwrap());
            }
            let mut expected = vec!["failure-prompt-canary", "failure-stderr-canary"];
            if scenario == "schema" {
                expected.extend([
                    "schema-reply-canary",
                    "schema-output-canary",
                    "schema-error-canary",
                ]);
            } else {
                expected.push("failure-stdout-canary");
            }
            if scenario == "fallback" {
                expected.extend(["fallback-reply-canary", "fallback-stderr-canary"]);
            }
            for canary in expected {
                assert!(
                    full.contains(canary),
                    "{scenario}/{view} decrypt missing {canary}"
                );
            }
        }
    }
}
