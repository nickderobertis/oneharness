//! Sealed billing gates driven through the real binary and subprocess responder.
use oneharness_core::io::scratch::ScratchDir;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

fn bin(name: &str) -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

fn config(dir: &Path, harness: &str) -> PathBuf {
    let root = dir.join("domain");
    let key = dir.join("key");
    let path = dir.join("oneharness.toml");
    std::fs::write(
        &path,
        format!(
            r#"
domain = "synthetic"
harnesses = ["{harness}:api-key", "{harness}:later"]
[domains.synthetic]
root = '{}'
billing = "api-key"
key = {{ file = '{}' }}
[harness.{harness}.variant.api-key]
bin = '{}'
billing = "api-key"
cleared_domains = ["synthetic"]
[harness.{harness}.variant.later]
bin = '{}'
billing = "api-key"
cleared_domains = ["synthetic"]
env = {{ MOCK_ARGV_FILE = '{}' }}
"#,
            root.display(),
            key.display(),
            bin("oneharness-mock-harness").display(),
            bin("oneharness-mock-harness").display(),
            dir.join("later-spawned").display()
        ),
    )
    .unwrap();
    std::fs::write(&key, [7u8; 32]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    path
}

#[test]
fn sealed_claude_replays_initialize_accounts_without_leaking_the_prompt() {
    // Credential-only fields from spike-harness-auth-writes captures. Account
    // identities are omitted; billing evidence remains exactly as captured.
    let accounts: Value =
        serde_json::from_str(include_str!("fixtures/billing-accounts.json")).unwrap();
    for (index, name) in ["none", "subscription", "both", "api-key"]
        .iter()
        .enumerate()
    {
        let account = &accounts[*name];
        let passes = *name == "api-key";
        let scratch = ScratchDir::new(&format!("billing-account-{index}")).unwrap();
        let config = config(&scratch, "claude-code");
        let input = scratch.join("input");
        let output = Command::new(bin("oneharness"))
            .args(["run", "--config"])
            .arg(config)
            .args([
                "--prompt",
                "synthetic-prompt-canary",
                "--format",
                "json",
                "--timeout",
                "5",
            ])
            .env_remove("ONEHARNESS_NO_CONFIG")
            .env_remove("ONEHARNESS_DOMAIN")
            .env("ONEHARNESS_HISTORY_DIR", scratch.join("history"))
            .env("ANTHROPIC_API_KEY", "synthetic-key")
            .env("MOCK_BILLING_ACCOUNT", account.to_string())
            .env("MOCK_BILLING_INPUT", &input)
            .output()
            .unwrap();
        let report: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stderr)));
        let frames = std::fs::read_to_string(input).unwrap();
        assert!(frames.contains("initialize"));
        assert_eq!(frames.contains("synthetic-prompt-canary"), passes);
        assert!(!String::from_utf8_lossy(&output.stdout).contains("synthetic-prompt-canary"));
        assert!(!scratch.join("later-spawned").exists());
        let result = &report["results"][0];
        if passes {
            assert_eq!(result["status"], "ok");
        } else {
            assert_eq!(result["failure_kind"], "billing");
        }
    }
}

#[test]
fn sealed_codex_refuses_before_spawn() {
    let scratch = ScratchDir::new("billing-codex-refusal").unwrap();
    let config = config(&scratch, "codex");
    let input = scratch.join("input");
    let output = Command::new(bin("oneharness"))
        .args(["run", "--config"])
        .arg(config)
        .args(["--prompt", "synthetic-prompt", "--format", "json"])
        .env_remove("ONEHARNESS_NO_CONFIG")
        .env_remove("ONEHARNESS_DOMAIN")
        .env("ONEHARNESS_HISTORY_DIR", scratch.join("history"))
        .env("MOCK_INPUT_FILE", &input)
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["results"][0]["failure_kind"], "billing");
    assert!(!input.exists());
    assert!(!scratch.join("later-spawned").exists());
}

#[test]
#[ignore = "driven in a child process by the interactive billing journey"]
fn interactive_billing_child() {
    use oneharness_core::domain::{billing::prepare, config::parse};
    use oneharness_core::io::confidentiality::Domain;
    let config_path = std::env::var("BILLING_TEST_CONFIG").unwrap();
    let text = std::fs::read_to_string(config_path).unwrap()
        + r#"
[harness.claude-code.variant.subscription]
billing = "subscription"
cleared_domains = ["synthetic"]
[harness.codex.variant.api-key]
billing = "api-key"
cleared_domains = ["synthetic"]
"#;
    let config = parse(&text).unwrap();
    let domain = Domain::from_config(&config).unwrap().unwrap();
    let live = domain.open_live("interactive").unwrap();
    let result = prepare(&domain, "claude-code:api-key", &live, true);
    if std::env::var_os("BILLING_TEST_SUCCESS").is_some() {
        let env = result.unwrap();
        assert!(env
            .iter()
            .any(|(name, value)| name == "ANTHROPIC_API_KEY" && value == "synthetic-key"));
        for name in oneharness_core::io::billing::SCRUBBED_ENV {
            assert!(!env.iter().any(|(key, _)| key == name));
        }
        let config_path = &env
            .iter()
            .find(|(name, _)| name == "CLAUDE_CONFIG_DIR")
            .unwrap()
            .1;
        assert!(Path::new(config_path).starts_with(live.path()));
        assert_eq!(std::fs::read_dir(config_path).unwrap().count(), 0);
        let transcript = Path::new(config_path).join("session.jsonl");
        std::fs::write(
            &transcript,
            "{\"type\":\"api-request-route\",\"credential\":\"key\"}\n",
        )
        .unwrap();
        assert!(live.claude_billing_valid().is_ok());
        std::fs::write(
            &transcript,
            "{\"type\":\"api-request-route\",\"credential\":\"subscription\"}\n",
        )
        .unwrap();
        assert!(live.claude_billing_valid().is_err());
        let second = prepare(&domain, "claude-code:api-key", &live, false).unwrap();
        assert_ne!(
            second
                .iter()
                .find(|(name, _)| name == "CLAUDE_CONFIG_DIR")
                .unwrap()
                .1,
            *config_path
        );
    } else {
        assert!(result.is_err());
    }
    assert!(prepare(&domain, "claude-code:subscription", &live, true).is_err());
    assert!(prepare(&domain, "codex:api-key", &live, true).is_err());
    live.close().unwrap();
}

#[test]
fn interactive_billing_checks_key_before_launch_and_fails_closed() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    for status in [200, 401, 0, -1] {
        let scratch = ScratchDir::new(&format!("interactive-billing-{status}")).unwrap();
        let config = config(&scratch, "claude-code");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = if status > 0 {
            Some(std::thread::spawn(move || {
                listener.set_nonblocking(true).unwrap();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                loop {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            stream
                                .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                                .unwrap();
                            let mut bytes = [0; 4096];
                            let len = stream.read(&mut bytes).unwrap();
                            let request = String::from_utf8_lossy(&bytes[..len]);
                            assert!(request.starts_with("GET /v1/models "));
                            assert!(request
                                .to_ascii_lowercase()
                                .contains("x-api-key: synthetic-key"));
                            write!(stream, "HTTP/1.1 {status} Reply\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}").unwrap();
                            break;
                        }
                        Err(error)
                            if error.kind() == std::io::ErrorKind::WouldBlock
                                && std::time::Instant::now() < deadline =>
                        {
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        Err(error) => panic!("key check never connected: {error}"),
                    }
                }
            }))
        } else {
            drop(listener);
            None
        };
        let mut child = Command::new(std::env::current_exe().unwrap());
        child
            .args(["--ignored", "--exact", "interactive_billing_child"])
            .env("BILLING_TEST_CONFIG", config)
            .env(
                "ONEHARNESS_ANTHROPIC_KEY_CHECK_URL",
                format!("http://{address}/v1/models"),
            )
            .env_remove("BILLING_TEST_SUCCESS");
        if status == -1 {
            child.env_remove("ANTHROPIC_API_KEY");
        } else {
            child.env("ANTHROPIC_API_KEY", "synthetic-key");
        }
        if status == 200 {
            child.env("BILLING_TEST_SUCCESS", "1");
        }
        let output = child.output().unwrap();
        if let Some(server) = server {
            server.join().unwrap();
        }
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
