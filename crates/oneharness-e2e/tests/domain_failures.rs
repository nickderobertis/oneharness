//! Failure, fallback and schema content crosses only the encrypted boundary.
use oneharness_core::io::scratch::ScratchDir;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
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
    format!(
        "{{ MOCK_STDOUT = {}, MOCK_STDERR = {}, MOCK_EXIT = '{}' }}",
        serde_json::to_string(stdout).unwrap(),
        serde_json::to_string(stderr).unwrap(),
        exit
    )
}

#[test]
fn sealed_failures_schema_errors_and_fallback_are_shape_only() {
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
            let first_stdout = if scenario == "schema" {
                json!({"type":"result","result":"schema-reply-canary","structured_output":{"schema-output-canary":true}}).to_string()
            } else {
                json!({"type":"result","is_error":true,"result":"Not logged in · Please run /login failure-stdout-canary"}).to_string()
            };
            let second_stdout =
                json!({"type":"result","result":"fallback-reply-canary"}).to_string();
            let chain = if scenario == "fallback" {
                "[\"claude-code:first\",\"claude-code:second\"]"
            } else {
                "[\"claude-code:first\"]"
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
[harness.claude-code.variant.first]
bin = '{}'
billing = "api-key"
cleared_domains = ["hidden"]
env = {}
[harness.claude-code.variant.second]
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
            command.args(["domain", "exec", "hidden", "--config"]).arg(&config)
                .args(["--", "sh", "-c", r#"cd "$_ONEHARNESS_DOMAIN_LIVE/work" && exec "$@""#, "sh"])
                .arg(binary("oneharness"))
                .args(["run", "--config"]).arg(&config)
                .args(["--prompt", "failure-prompt-canary", "--timeout", "5"])
                .env("ANTHROPIC_API_KEY", "synthetic-key")
                .env("MOCK_BILLING_ACCOUNT", r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#);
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
                "{scenario}/{view}: {}",
                String::from_utf8_lossy(&output.stderr)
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
                    assert_eq!(report["results"][0]["schema_valid"], false);
                    assert!(report["results"][0]["schema_error"].is_null());
                } else {
                    assert_eq!(report["results"][0]["exit_code"], 7);
                    assert_eq!(report["results"][0]["failure_kind"], "auth");
                }
                if scenario == "fallback" {
                    assert_eq!(report["fallback"]["ran"], "claude-code:second");
                    assert_eq!(report["results"].as_array().unwrap().len(), 2);
                    assert_eq!(report["results"][1]["harness_id"], "claude-code:second");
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
                    .env("ONEHARNESS_DOMAIN", "hidden")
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

/// A resume target the harness does not hold is a missing session, sealed or
/// not: a sealed Claude Code that refuses it exits before it answers the
/// billing gate's `initialize`, and that is no billing failure. A harness that
/// ends unanswered without saying so still is one.
#[test]
fn a_missing_resume_target_is_a_missing_session_and_never_billing() {
    const MISSING: &str = "0199a1b2-0000-7000-8000-000000000000";
    let refusal = format!("No conversation found with session ID: {MISSING}");
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "resm").unwrap();
    let root = scratch.join("r");
    let key = scratch.join("key");
    std::fs::write(&key, [13u8; 32]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    for (stderr, kind) in [
        (refusal.as_str(), "session_not_found"),
        ("the harness ended", "billing"),
    ] {
        let config = scratch.join("oneharness.toml");
        std::fs::write(
            &config,
            format!(
                r#"
domain = "hidden"
harnesses = ["claude-code:first"]
[domains.hidden]
root = '{}'
key = {{file = '{}'}}
billing = "api-key"
[harness.claude-code.variant.first]
bin = '{}'
billing = "api-key"
cleared_domains = ["hidden"]
env = {}
"#,
                root.display(),
                key.display(),
                binary("oneharness-mock-harness").display(),
                env_table("", stderr, 1),
            ),
        )
        .unwrap();
        let output = cli()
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
            .args(["--resume", MISSING, "--prompt", "again", "--format", "json"])
            .env("ANTHROPIC_API_KEY", "synthetic-key")
            .output()
            .unwrap();
        let report: Value =
            serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{kind}: {output:?}"));
        let result = &report["results"][0];
        assert_eq!(result["status"], "nonzero", "{kind}: {report}");
        assert_eq!(result["failure_kind"], kind, "{kind}: {report}");
        // The outward shape of a sealed report: the kind, never the text.
        assert_eq!(result["stderr"], "", "{kind}: {report}");
        assert!(result["error"].is_null(), "{kind}: {report}");
    }

    // Unsealed, the same refusal reads the same way.
    let output = cli()
        .args(["run", "--harness", "claude-code", "--bin"])
        .arg(format!(
            "claude-code={}",
            binary("oneharness-mock-harness").display()
        ))
        .args(["--resume", MISSING, "--prompt", "again", "--format", "json"])
        .env("ONEHARNESS_NO_CONFIG", "1")
        .env("MOCK_STDERR", &refusal)
        .env("MOCK_EXIT", "1")
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report["results"][0]["failure_kind"], "session_not_found",
        "{report}"
    );
}
