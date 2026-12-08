//! The shared boundary is observed as a consumer sees it: a real CLI, files,
//! and an audited decrypt, with a distinct marker for each content channel.
use oneharness_core::io::scratch::ScratchDir;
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
        if key.to_string_lossy().starts_with("ONEHARNESS_") {
            command.env_remove(key);
        }
    }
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
    let scratch = ScratchDir::new("domain-canary-sweep").unwrap();
    let root = scratch.join("root-path-canary");
    let key = scratch.join("key");
    let shared = scratch.join("shared");
    let pointer = shared.join("pointer");
    let cfg = scratch.join("oneharness.toml");
    std::fs::write(&key, [9u8; 32]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    std::fs::write(
        &cfg,
        format!(
            r#"
domain = "hidden"
harnesses = ["claude-code:cleared"]
history_dir = '{}'
history_pointer_file = '{}'
[domains.hidden]
root = '{}'
key = {{ file = '{}' }}
billing = "api-key"
[harness.claude-code.variant.cleared]
bin = '{}'
billing = "api-key"
cleared_domains = ["hidden"]
"#,
            shared.display(),
            pointer.display(),
            root.display(),
            key.display(),
            binary("oneharness-mock-harness").display()
        ),
    )
    .unwrap();
    let stdout = concat!(
        "{\"type\":\"system\",\"subtype\":\"init\",\"apiKeySource\":\"ANTHROPIC_API_KEY\",\"session_id\":\"session-canary\"}\n",
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"call-canary\",\"name\":\"tool-name-canary\",\"input\":{\"value\":\"tool-input-canary\"}}]}}\n",
        "{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"call-canary\",\"content\":\"tool-output-canary\"}]}}\n",
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"skill-call\",\"name\":\"Skill\",\"input\":{\"skill\":\"skill-name-canary\"}}]}}\n",
        "{\"type\":\"result\",\"result\":\"reply-canary\",\"session_id\":\"session-canary\"}\n");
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
        let output = cli().args(["run", "--config"]).arg(&cfg)
            .args([stream, "--prompt", "prompt-canary", "--format", format, "--timeout", "5"])
            .env_remove("ONEHARNESS_NO_CONFIG").env_remove("ONEHARNESS_DOMAIN")
            .env("ANTHROPIC_API_KEY", "synthetic-key")
            .env("MOCK_BILLING_ACCOUNT", r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#)
            .env("MOCK_STDOUT", stdout).output().unwrap();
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
    let pointers = std::fs::read_to_string(pointer).unwrap();
    for line in pointers.lines() {
        let pointer: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(pointer["domain"], "hidden");
        let id = pointer["history_id"].as_str().unwrap();
        let output = cli()
            .args(["history", "show", "--domain", "hidden", id, "--config"])
            .arg(&cfg)
            .env_remove("ONEHARNESS_NO_CONFIG")
            .env_remove("ONEHARNESS_DOMAIN")
            .output()
            .unwrap();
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
}
