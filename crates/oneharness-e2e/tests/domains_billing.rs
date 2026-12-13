// llmlint: ignore-file[e2e_not_mocked] Every journey here asserts oneharness's own billing gate (key selection, verification, refusal before spawn), with the harness only receiving the result: the paid, authenticated Claude Code and Codex CLIs cannot run in the deterministic gate, so only that harness subprocess is replaced, at the variant `bin` / `--bin` seam, while the built `oneharness`, the domain store, its encryption and every file are real; the paid `live-*` suites and `just skill-isolation` bill the real CLIs.
//! Sealed billing gates driven through the real binary and subprocess responder.
use oneharness_core::io::scratch::ScratchDir;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn bin(name: &str) -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

/// The `initialize` account a sealed `api-key` run accepts: the one credential
/// this crate verifies, and so the only kind a sealed journey can run on.
const VERIFIED_ACCOUNT: &str =
    r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#;

/// Whether this build is native Windows, where Claude Code has no sandbox
/// and a sealed Claude Code turn is refused before spawn: the one switch
/// every journey here reads its platform from.
const NATIVE_WINDOWS: bool = cfg!(windows);

/// The harness a journey about the domain's own behaviour (its credential,
/// history, live area, batch and parallel gating) seals its turn in: Claude
/// Code, whose handshake verifies its key, except on native Windows, where
/// a sealed turn runs only in Codex, verified by its login and key check.
const VEHICLE: &str = if NATIVE_WINDOWS {
    "codex"
} else {
    "claude-code"
};

/// A captured real `codex exec --json` turn billed by a stored API key.
const CODEX_TURN: &str = include_str!("fixtures/codex-api-key.stdout.jsonl");

/// The key variable a sealed turn of `harness` bills.
fn key_name(harness: &str) -> &'static str {
    if harness == "codex" {
        "OPENAI_API_KEY"
    } else {
        "ANTHROPIC_API_KEY"
    }
}

/// The stream a turn of `harness` answers `text` with.
fn reply(harness: &str, text: &str) -> String {
    if harness == "codex" {
        CODEX_TURN.replace(
            r#""text":"ok""#,
            &format!(r#""text":{}"#, Value::String(text.into())),
        )
    } else {
        serde_json::json!({"type": "result", "result": text}).to_string()
    }
}

/// `command` given the key `key` a sealed turn of `harness` bills, verified
/// the way that harness's key is: Claude Code's `initialize` account, or
/// Codex's login into its own home and a local key check answering 200.
fn verified<'a>(command: &'a mut Command, harness: &str, key: &str) -> &'a mut Command {
    command.env(key_name(harness), key);
    if harness == "codex" {
        command
            .env("ONEHARNESS_CODEX_KEY_CHECK_URL", codex_key_check())
            .env_remove("CODEX_HOME")
            .env_remove("MOCK_BILLING_ACCOUNT")
    } else {
        command.env("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT)
    }
}

/// A sealed Claude Code run on native Windows: refused with exit 2 before
/// anything spawns, naming why and what to use instead, with no report.
fn assert_claude_refused_natively(output: &Output, spawned: &[&Path]) {
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(oneharness_core::domain::sandbox::CLAUDE_WINDOWS_REFUSAL),
        "{stderr}"
    );
    for path in spawned {
        assert!(!path.exists(), "{} was spawned", path.display());
    }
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
[env]
LLVM_PROFILE_FILE = '{}'
"#,
            root.display(),
            key.display(),
            bin("oneharness-mock-harness").display(),
            bin("oneharness-mock-harness").display(),
            dir.join("later-spawned").display(),
            // A billing refusal stops the harness child, which then never
            // flushes its coverage profile; one truncated `.profraw` in the
            // target directory fails the whole coverage merge. Keep the
            // fixture's profile in this journey's own scratch instead.
            dir.join("killed-mock-%p.profraw").display()
        ),
    )
    .unwrap();
    std::fs::write(&key, [7u8; 32]).unwrap();
    oneharness_core::io::confidentiality::restrict_to_owner(&key).unwrap();
    path
}

/// `oneharness domain exec synthetic --config <config> -- <oneharness> ...`,
/// with the command started in the live area's `work` directory: a sealed run
/// executes only inside a live area its caller opened, so each sealed journey
/// is the real CLI opening one, running the turn there, and removing it.
/// `prelude` is shell run in that directory first (it may `cd`, `export` or
/// `unset`), so the run sees exactly the environment a journey arranges.
fn sealed_cli(config: &Path, prelude: &str) -> Command {
    let mut command = Command::new(bin("oneharness"));
    command
        .args(["domain", "exec", "synthetic", "--config"])
        .arg(config)
        .args([
            "--",
            "sh",
            "-c",
            &format!("cd \"$_ONEHARNESS_DOMAIN_LIVE/work\" && {prelude} exec \"$@\""),
            "sh",
        ])
        .arg(bin("oneharness"))
        .env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION)
        .env_remove("ONEHARNESS_NO_CONFIG")
        .env_remove("ONEHARNESS_DOMAIN");
    command
}

#[test]
fn sealed_claude_replays_initialize_accounts_without_leaking_the_prompt() {
    if NATIVE_WINDOWS {
        // No sandbox to seal the turn in, so no handshake is ever replayed.
        let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-acct").unwrap();
        let config = config(&scratch, "claude-code");
        let input = scratch.join("input");
        let output = sealed_cli(&config, "")
            .args(["run", "--config"])
            .arg(&config)
            .args(["--prompt", "synthetic-prompt-canary", "--format", "json"])
            .env("ONEHARNESS_HISTORY_DIR", scratch.join("history"))
            .env("ANTHROPIC_API_KEY", "synthetic-key")
            .env("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT)
            .env("MOCK_BILLING_INPUT", &input)
            .output()
            .unwrap();
        assert_claude_refused_natively(&output, &[&input, &scratch.join("later-spawned")]);
        return;
    }
    // Credential-only fields from spike-harness-auth-writes captures. Account
    // identities are omitted; billing evidence remains exactly as captured.
    let accounts: Value =
        serde_json::from_str(include_str!("fixtures/billing-accounts.json")).unwrap();
    for (index, name) in [
        "none",
        "subscription",
        "both",
        "api-key",
        "api-key",
        "third-party",
        "provider-absent",
        "token-other",
        "route-other",
    ]
    .iter()
    .enumerate()
    {
        let mut account = accounts.get(*name).unwrap_or(&accounts["api-key"]).clone();
        match *name {
            "third-party" => account["apiProvider"] = Value::String("thirdParty".into()),
            "provider-absent" => {
                account.as_object_mut().unwrap().remove("apiProvider");
            }
            "token-other" => account["tokenSource"] = Value::String("unexpected".into()),
            _ => (),
        }
        let passes = matches!(*name, "api-key" | "route-other");
        let scratch = ScratchDir::under(
            &oneharness_e2e::short_temp_root(),
            &format!("b-acct-{index}"),
        )
        .unwrap();
        let config = config(&scratch, "claude-code");
        let input = scratch.join("input");
        let output = sealed_cli(&config, "")
            .args(["run", "--config"])
            .arg(&config)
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
            .env(
                "MOCK_STDOUT",
                if *name == "route-other" {
                    "{\"type\":\"api-request-route\",\"credential\":\"subscription\"}"
                } else if index == 4 {
                    "{\"type\":\"system\",\"subtype\":\"init\",\"apiKeySource\":\"none\"}"
                } else {
                    "{\"type\":\"result\",\"result\":\"synthetic-reply\"}"
                },
            )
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
        assert_eq!(report["results"].as_array().unwrap().len(), 1);
        if passes && index != 4 && *name != "route-other" {
            assert_eq!(result["status"], "ok");
        } else {
            assert_eq!(result["failure_kind"], "billing");
        }
    }
}

#[test]
fn subscription_domain_rejects_api_key_before_prompt_but_unsealed_is_unchanged() {
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-submis").unwrap();
    let path = config(&scratch, "claude-code");
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("billing = \"api-key\"", "billing = \"subscription\"");
    std::fs::write(&path, &text).unwrap();
    let input = scratch.join("input");
    // A sealed run starts inside the live area `domain exec` opens; the
    // unsealed one is the CLI alone, where no area is needed.
    let run = |mut command: Command| {
        command
            .args(["run", "--config"])
            .arg(&path)
            .args([
                "--prompt",
                "synthetic-subscription-prompt",
                "--format",
                "json",
                "--timeout",
                "5",
            ])
            .env_remove("ONEHARNESS_NO_CONFIG")
            .env_remove("ONEHARNESS_DOMAIN")
            .env("ONEHARNESS_HISTORY_DIR", scratch.join("history"))
            .env("ANTHROPIC_API_KEY", "synthetic-key")
            .env("MOCK_BILLING_INPUT", &input)
            .env(
                "MOCK_STDOUT",
                r#"{"type":"result","result":"synthetic-reply"}"#,
            );
        command
    };
    let mut command = run(sealed_cli(&path, ""));
    command.env(
        "MOCK_BILLING_ACCOUNT",
        r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#,
    );
    if NATIVE_WINDOWS {
        // The subscription handshake is Claude Code's, which never starts
        // sealed here; the unsealed run below is unchanged all the same.
        let output = command.output().unwrap();
        assert_claude_refused_natively(&output, &[&input, &scratch.join("later-spawned")]);
        std::fs::write(&path, text.replace("domain = \"synthetic\"\n", "")).unwrap();
        let output = run(Command::new(bin("oneharness"))).output().unwrap();
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["results"][0]["status"], "ok", "{output:?}");
        assert!(
            !input.exists(),
            "unsealed run unexpectedly initialized billing"
        );
        return;
    }
    let output = command.output().unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["results"][0]["failure_kind"], "billing");
    assert_eq!(report["results"].as_array().unwrap().len(), 1);
    let frames = std::fs::read_to_string(&input).unwrap();
    assert!(frames.contains("initialize"));
    assert!(!frames.contains("synthetic-subscription-prompt"));
    assert!(!scratch.join("later-spawned").exists());

    command.env("MOCK_BILLING_ACCOUNT", r#"{"apiProvider":"firstParty"}"#);
    let output = command.output().unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["results"][0]["status"], "ok");
    assert!(std::fs::read_to_string(&input)
        .unwrap()
        .contains("synthetic-subscription-prompt"));

    for event in [
        r#"{"type":"system","subtype":"init","apiKeySource":"ANTHROPIC_API_KEY"}"#,
        r#"{"type":"api-request-route","credential":"key"}"#,
        // A route that does not name its credential proves nothing.
        r#"{"type":"api-request-route"}"#,
        r#"{"type":"api-request-route","credential":null}"#,
        r#"{"type":"api-request-route","credential":7}"#,
        r#"{"type":"api-request-route","credential":""}"#,
    ] {
        let output = command.env("MOCK_STDOUT", event).output().unwrap();
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["results"][0]["failure_kind"], "billing");
        assert_eq!(report["results"].as_array().unwrap().len(), 1);
        assert!(!scratch.join("later-spawned").exists());
    }
    // A route naming a credential other than the key agrees with the domain.
    let output = command
        .env(
            "MOCK_STDOUT",
            concat!(
                r#"{"type":"api-request-route","credential":"subscription"}"#,
                "\n",
                r#"{"type":"result","result":"synthetic-reply"}"#
            ),
        )
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["results"][0]["status"], "ok");
    command.env(
        "MOCK_STDOUT",
        r#"{"type":"result","result":"synthetic-reply"}"#,
    );
    // The transcript the harness leaves behind is held to the same rule as
    // its stream: a request routed on the key contradicts a subscription
    // handshake, ends the turn `billing` and never reaches the later twin.
    for (credential, agrees) in [("key", false), ("subscription", true)] {
        let output = command
            .env(
                "MOCK_BILLING_TRANSCRIPT",
                serde_json::json!({"type":"api-request-route", "credential":credential})
                    .to_string(),
            )
            .output()
            .unwrap();
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        let result = &report["results"][0];
        assert_eq!(report["results"].as_array().unwrap().len(), 1);
        assert!(!scratch.join("later-spawned").exists());
        if agrees {
            assert_eq!(result["status"], "ok", "{credential}: {result}");
        } else {
            assert_eq!(result["failure_kind"], "billing", "{credential}: {result}");
        }
    }
    command.env_remove("MOCK_BILLING_TRANSCRIPT");

    std::fs::write(&path, text.replace("domain = \"synthetic\"\n", "")).unwrap();
    std::fs::remove_file(&input).unwrap();
    let output = run(Command::new(bin("oneharness"))).output().unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["results"][0]["status"], "ok");
    assert!(
        !input.exists(),
        "unsealed run unexpectedly initialized billing"
    );
    std::fs::write(&path, text.replacen("billing = \"subscription\"", "", 1)).unwrap();
    let output = run(sealed_cli(&path, "")).output().unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["results"][0]["status"], "ok");
    assert!(
        !input.exists(),
        "a domain without a billing policy unexpectedly initialized billing"
    );
}

#[test]
fn sealed_harnesses_without_a_credential_verifier_refuse_before_spawn() {
    // Every registered harness but the one whose credential this crate
    // verifies, read from the registry so a harness added later is held to the
    // same refusal. The chain's second entry is a twin that would run (a
    // verified Claude Code, a Codex on native Windows): a billing refusal
    // must never fall through to it. Codex
    // under `api-key` is verified by its own login and key check
    // (`domain_codex`); here it has no key, so it too ends before a turn.
    let unverified: Vec<&str> = oneharness_core::domain::harness::all()
        .iter()
        .map(|spec| spec.id)
        .filter(|id| !oneharness_core::io::billing::CREDENTIAL_VERIFIED_HARNESSES.contains(id))
        .collect();
    assert_eq!(
        unverified,
        ["codex", "opencode", "goose", "qwen", "crush", "copilot", "cursor"]
    );
    // The twin a refusal must never fall through to: the verified Claude
    // Code, or on native Windows a second Codex variant.
    let twin = VEHICLE;
    for harness in unverified {
        for billing in ["api-key", "subscription"] {
            let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-unver").unwrap();
            let root = scratch.join("domain");
            let key = scratch.join("key");
            let path = scratch.join("oneharness.toml");
            let mock = bin("oneharness-mock-harness");
            std::fs::write(
                &path,
                format!(
                    r#"
domain = "synthetic"
harnesses = ["{harness}:cleared", "{twin}:later"]
[domains.synthetic]
root = '{}'
billing = "{billing}"
key = {{ file = '{}' }}
[harness.{harness}.variant.cleared]
bin = '{}'
billing = "{billing}"
cleared_domains = ["synthetic"]
env = {{ MOCK_ARGV_FILE = '{}' }}
[harness.{twin}.variant.later]
bin = '{}'
billing = "{billing}"
cleared_domains = ["synthetic"]
env = {{ MOCK_ARGV_FILE = '{}' }}
"#,
                    root.display(),
                    key.display(),
                    mock.display(),
                    scratch.join("spawned").display(),
                    mock.display(),
                    scratch.join("later-spawned").display()
                ),
            )
            .unwrap();
            std::fs::write(&key, [7u8; 32]).unwrap();
            oneharness_core::io::confidentiality::restrict_to_owner(&key).unwrap();
            // The unverified harness's own spawns, named by its variant: a
            // sealed run probes the later Claude Code twin's release with the
            // run's own environment before any turn, which is not a turn.
            let spawned = scratch.join("spawned");
            let input = scratch.join("input");
            let output = sealed_cli(&path, "")
                .args(["run", "--config"])
                .arg(&path)
                .args(["--prompt", "synthetic-prompt", "--format", "json"])
                .env_remove("ONEHARNESS_NO_CONFIG")
                .env_remove("ONEHARNESS_DOMAIN")
                .env("ANTHROPIC_API_KEY", "synthetic-key")
                .env_remove("OPENAI_API_KEY")
                .env("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT)
                .env("ONEHARNESS_HISTORY_DIR", scratch.join("history"))
                .env("MOCK_INPUT_FILE", &input)
                .output()
                .unwrap();
            let label = format!("{harness} under {billing}: {output:?}");
            assert!(!output.status.success(), "{label}");
            let report: Value = serde_json::from_slice(&output.stdout).expect(&label);
            let results = report["results"].as_array().expect(&label);
            assert_eq!(results.len(), 1, "{label}");
            assert_eq!(results[0]["failure_kind"], "billing", "{label}");
            assert_eq!(results[0]["harness"], harness, "{label}");
            assert!(!spawned.exists(), "{label}");
            assert!(!input.exists(), "{label}");
            assert!(!scratch.join("later-spawned").exists(), "{label}");
            assert!(
                !String::from_utf8_lossy(&output.stdout).contains("synthetic-prompt"),
                "{label}"
            );
        }
    }
}

#[test]
#[ignore = "driven in a child process by the interactive billing journey"]
fn interactive_billing_child() {
    use oneharness_core::domain::{billing::prepare, config::parse};
    use oneharness_core::io::confidentiality::Domain;
    let config_path = std::env::var("BILLING_TEST_CONFIG").unwrap();
    let mut text = std::fs::read_to_string(config_path).unwrap()
        + r#"
[harness.claude-code.variant.api-key.env_from]
ANTHROPIC_API_KEY = "BILLING_VARIANT_KEY"
[harness.claude-code.variant.subscription]
billing = "subscription"
cleared_domains = ["synthetic"]
[harness.codex.variant.api-key]
billing = "api-key"
cleared_domains = ["synthetic"]
unset_env = ["OPENAI_API_KEY"]
"#;
    if std::env::var_os("BILLING_TEST_UNSET_KEY").is_some() {
        text = text.replace(
            "[harness.claude-code.variant.api-key]",
            "[harness.claude-code.variant.api-key]\nunset_env = ['ANTHROPIC_API_KEY']",
        );
    }
    let config = parse(&text).unwrap();
    let domain = Domain::from_config(&config).unwrap().unwrap();
    let live = domain.open_live("interactive").unwrap();
    if std::env::var_os("BILLING_TEST_BLOCK_EVIDENCE").is_some() {
        std::fs::create_dir_all(domain.root().join("history")).unwrap();
        std::fs::write(domain.root().join("history/billing"), "blocked").unwrap();
    }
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
        assert!(live.claude_api_key_billing_valid().is_ok());
        #[cfg(unix)]
        {
            // A link standing where the harness directory was is refused even
            // though the transcript it leads to is clean, and the real
            // directory put back reads clean again.
            let harness = live.path().join("harness");
            let moved = live.path().join("moved-harness");
            std::fs::rename(&harness, &moved).unwrap();
            std::os::unix::fs::symlink(&moved, &harness).unwrap();
            assert!(live.claude_api_key_billing_valid().is_err());
            std::fs::remove_file(&harness).unwrap();
            std::fs::rename(&moved, &harness).unwrap();
            assert!(live.claude_api_key_billing_valid().is_ok());
        }
        std::fs::write(
            &transcript,
            "{\"type\":\"api-request-route\",\"credential\":\"subscription\"}\n",
        )
        .unwrap();
        assert!(live.claude_api_key_billing_valid().is_err());
        std::fs::remove_file(&transcript).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/nonexistent-domain-transcript", &transcript).unwrap();
            assert!(live.claude_api_key_billing_valid().is_err());
            std::fs::remove_file(&transcript).unwrap();
        }
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let path = std::ffi::CString::new(transcript.as_os_str().as_encoded_bytes()).unwrap();
            // SAFETY: path is a live NUL-terminated string; mkfifo retains no pointer.
            assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
            let mut writer = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&transcript)
                .unwrap();
            let writer = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(10));
                writer.write_all(b"{}\n").unwrap();
            });
            let result = live.claude_api_key_billing_valid();
            writer.join().unwrap();
            assert!(result.is_err(), "FIFO transcripts must be refused");
            std::fs::remove_file(&transcript).unwrap();
        }
        std::fs::write(&transcript, [0xff]).unwrap();
        assert!(live.claude_api_key_billing_valid().is_err());
        std::fs::write(&transcript, "{malformed").unwrap();
        assert!(live.claude_api_key_billing_valid().is_err());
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
    for status in [200, 302, 401, 0, -1, -2, -3, -4] {
        let scratch = ScratchDir::under(
            &oneharness_e2e::short_temp_root(),
            &format!("b-int-{status}"),
        )
        .unwrap();
        let config = config(&scratch, "claude-code");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = if status > 0 || status == -3 || status == -4 {
            Some(std::thread::spawn(move || {
                let status = if status == -3 { 200 } else { status };
                listener.set_nonblocking(true).unwrap();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                loop {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            // A BSD accept (macOS's) hands back a stream that
                            // inherited the listener's non-blocking flag.
                            stream.set_nonblocking(false).unwrap();
                            stream
                                .set_read_timeout(Some(std::time::Duration::from_secs(
                                    if status == -4 { 15 } else { 2 },
                                )))
                                .unwrap();
                            let mut bytes = [0; 4096];
                            let len = stream.read(&mut bytes).unwrap();
                            let request = String::from_utf8_lossy(&bytes[..len]);
                            assert!(request.starts_with("GET /v1/models "));
                            assert!(request
                                .to_ascii_lowercase()
                                .contains("x-api-key: synthetic-key"));
                            if status == -4 {
                                // Keep the response open until the real HTTP client's deadline closes it.
                                let mut remaining = Vec::new();
                                stream.read_to_end(&mut remaining).unwrap();
                                break;
                            }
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
            .env("BILLING_TEST_CONFIG", &config)
            .env(
                "ONEHARNESS_ANTHROPIC_KEY_CHECK_URL",
                format!("http://{address}/v1/models"),
            )
            .env_remove("BILLING_TEST_SUCCESS");
        if status == -1 {
            child
                .env_remove("ANTHROPIC_API_KEY")
                .env_remove("BILLING_VARIANT_KEY");
        } else {
            child
                .env("ANTHROPIC_API_KEY", "wrong-ambient-key")
                .env("BILLING_VARIANT_KEY", "synthetic-key");
        }
        if status == -2 {
            child.env("BILLING_TEST_UNSET_KEY", "1");
        }
        if status == -3 {
            child.env("BILLING_TEST_BLOCK_EVIDENCE", "1");
        }
        if status == 200 {
            child.env("BILLING_TEST_SUCCESS", "1");
        }
        let started = std::time::Instant::now();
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
        if status == -4 {
            assert!(started.elapsed() >= std::time::Duration::from_secs(9));
            assert!(started.elapsed() < std::time::Duration::from_secs(15));
            let parsed =
                oneharness_core::domain::config::parse(&std::fs::read_to_string(&config).unwrap())
                    .unwrap();
            let domain = oneharness_core::io::confidentiality::Domain::from_config(&parsed)
                .unwrap()
                .unwrap();
            assert!(!domain.root().join("live/interactive").exists());
            let objects: Vec<_> = std::fs::read_dir(domain.root().join("history/billing"))
                .unwrap()
                .collect();
            assert_eq!(objects.len(), 1);
            let id = objects[0].as_ref().unwrap().file_name();
            let reference = format!("synthetic:billing/{}", id.to_str().unwrap())
                .parse()
                .unwrap();
            let evidence: Value = serde_json::from_slice(
                &domain
                    .store()
                    .unwrap()
                    .get(&reference, "stalled-preflight-test")
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(evidence["stdout"], "\n000", "{evidence}");
        }
    }
}

/// One sealed [`VEHICLE`] turn over `config`, inside a live area (`prelude`
/// as [`sealed_cli`]'s), with `shape` adding to the command: the report, and
/// the key ([`key_name`]) the harness child was started with.
fn sealed_turn_key(
    scratch: &Path,
    config: &Path,
    prelude: &str,
    shape: impl FnOnce(&mut Command),
) -> (Value, Option<String>) {
    let record = scratch.join("environment.json");
    let mut command = sealed_cli(config, prelude);
    command
        .args(["run", "--config"])
        .arg(config)
        .args(["--prompt", "synthetic-prompt", "--format", "json"])
        .args(["--timeout", "5"])
        .env_remove("ONEHARNESS_NO_CONFIG")
        .env_remove("ONEHARNESS_DOMAIN")
        .env("ONEHARNESS_HISTORY_DIR", scratch.join("history"));
    verified(&mut command, VEHICLE, "ambient-key")
        .env("MOCK_ENV_FILE", &record)
        .env("MOCK_STDOUT", reply(VEHICLE, "synthetic-reply"));
    shape(&mut command);
    let output = command.output().unwrap();
    let report: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stderr)));
    let key = std::fs::read(record).ok().and_then(|bytes| {
        serde_json::from_slice::<Value>(&bytes).unwrap()[key_name(VEHICLE)]
            .as_str()
            .map(str::to_owned)
    });
    (report, key)
}

#[test]
fn sealed_credential_is_selected_through_every_layer_an_unsealed_run_reads() {
    // Each layer beats the ones before it, the ambient key included: `[env]`,
    // `[harness.<id>.env]`, the variant's own `env`, then `--env`.
    let (harness_table, variant_table) = (
        format!("[harness.{VEHICLE}.env]"),
        format!("[harness.{VEHICLE}.variant.api-key.env]"),
    );
    let layers = [
        ("[env]", "top-key"),
        (harness_table.as_str(), "harness-key"),
        (variant_table.as_str(), "variant-key"),
    ];
    let name = key_name(VEHICLE);
    for depth in 0..=layers.len() + 1 {
        let scratch = ScratchDir::under(
            &oneharness_e2e::short_temp_root(),
            &format!("b-layer-{depth}"),
        )
        .unwrap();
        let path = config(&scratch, VEHICLE);
        // The fixture ends inside its own `[env]` table, so the first layer's
        // key joins it rather than opening the table a second time.
        let mut text = std::fs::read_to_string(&path).unwrap();
        for (table, key) in layers.iter().take(depth) {
            if *table != "[env]" {
                text.push_str(&format!("{table}\n"));
            }
            text.push_str(&format!("{name} = '{key}'\n"));
        }
        std::fs::write(&path, text).unwrap();
        let explicit = depth > layers.len();
        let (report, key) = sealed_turn_key(&scratch, &path, "", |command| {
            if explicit {
                command.args(["--env", &format!("{name}=explicit-key")]);
            }
        });
        let expected = match depth {
            0 => "ambient-key",
            depth if explicit => {
                let _ = depth;
                "explicit-key"
            }
            depth => layers[depth - 1].1,
        };
        assert_eq!(report["results"][0]["status"], "ok", "{depth}: {report}");
        assert_eq!(key.as_deref(), Some(expected), "{depth}: {report}");
    }
}

#[test]
fn sealed_env_file_resolves_against_the_run_cwd_and_a_missing_one_refuses() {
    // The key file is named relative to the project the run is pointed at; the
    // process itself sits in another directory holding a decoy of that name.
    let write_key = |dir: &Path, key: &str| {
        std::fs::create_dir_all(dir.join("keys")).unwrap();
        let file = dir.join("keys").join("cleared.env");
        std::fs::write(&file, format!("{}={key}\n", key_name(VEHICLE))).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    };
    for present in [true, false] {
        let scratch = ScratchDir::under(
            &oneharness_e2e::short_temp_root(),
            &format!("b-envf-{present}"),
        )
        .unwrap();
        let path = config(&scratch, VEHICLE);
        let table = format!("[harness.{VEHICLE}.variant.api-key]\n");
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace(&table, &format!("{table}env_file = 'keys/cleared.env'\n"));
        std::fs::write(&path, text).unwrap();
        let (project, elsewhere) = (scratch.join("project"), scratch.join("elsewhere"));
        std::fs::create_dir_all(&project).unwrap();
        write_key(&elsewhere, "decoy-key");
        if present {
            write_key(&project, "project-key");
        }
        // The project and the decoy are copied into the live area the run
        // executes in, which a sealed run's working directory must be inside:
        // the process sits in the decoy's copy, pointed at the project's.
        let prelude = format!(
            "cp -R '{}' project && cp -R '{}' elsewhere && set -- \"$@\" --cwd \"$PWD/project\" && cd elsewhere &&",
            project.display(),
            elsewhere.display()
        );
        let (report, key) = sealed_turn_key(&scratch, &path, &prelude, |command| {
            command.env_remove(key_name(VEHICLE));
        });
        if present {
            assert_eq!(report["results"][0]["status"], "ok", "{report}");
            assert_eq!(key.as_deref(), Some("project-key"), "{report}");
        } else {
            // No key where the run was pointed: the turn stops `billing`,
            // nothing is spawned, and the next entry is not tried.
            assert_eq!(report["results"].as_array().unwrap().len(), 1, "{report}");
            assert_eq!(report["results"][0]["failure_kind"], "billing", "{report}");
            assert_eq!(key, None, "{report}");
            assert!(!scratch.join("later-spawned").exists());
            assert!(!report.to_string().contains("cleared.env"), "{report}");
        }
    }
}

#[cfg(unix)]
#[test]
fn sealed_interrupt_cli_encrypts_socket_frames() {
    use oneharness_core::domain::control::{sealed_socket_path, ControlReason, ControlResponse};
    use oneharness_core::io::confidentiality::Domain;
    use std::io::{BufRead, Write};
    for (passes, blocked) in [(false, false), (true, false), (true, true)] {
        // A domain root deeper than any unix-socket address: the socket is
        // inside the live area all the same, and the CLI has to reach it there.
        let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "int").unwrap();
        let deep = scratch.join("d".repeat(120));
        std::fs::create_dir(&deep).unwrap();
        let config_path = config(&deep, "claude-code");
        let config =
            oneharness_core::domain::config::parse(&std::fs::read_to_string(&config_path).unwrap())
                .unwrap();
        let domain = Domain::from_config(&config).unwrap().unwrap();
        let live = domain.open_live("turn").unwrap();
        live.append_history_id("cli-interrupt").unwrap();
        live.bind_session_history(
            &oneharness_core::domain::control::SealedSessionKey::of("s"),
            &"cli-interrupt".to_string().try_into().unwrap(),
        )
        .unwrap();
        if blocked {
            std::fs::create_dir_all(domain.root().join("history/history/cli-interrupt")).unwrap();
        }
        let path = sealed_socket_path(&live.path().join("session"), "s");
        assert!(path.as_os_str().len() + 1 > 108, "{}", path.display());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // This stand-in for the run speaks raw frames, so it binds by hand, and
        // by hand an address this long is only bindable through a link to its
        // directory. The CLI under test is told nothing of the link.
        let link = ScratchDir::under(&std::fs::canonicalize("/tmp").unwrap(), "int-link").unwrap();
        std::os::unix::fs::symlink(path.parent().unwrap(), link.join("d")).unwrap();
        let listener =
            std::os::unix::net::UnixListener::bind(link.join("d").join(path.file_name().unwrap()))
                .unwrap();
        assert!(path.exists());
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && std::time::Instant::now() < deadline =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(5))
                    }
                    Err(error) => panic!("interrupt CLI never connected: {error}"),
                }
            };
            // As above: macOS's accept inherits the listener's non-blocking flag.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                .unwrap();
            let mut request = String::new();
            std::io::BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut request)
                .unwrap();
            let response = if passes {
                ControlResponse::served(
                    oneharness_core::domain::control::ControlShape::ClaudeControlRequest,
                )
            } else {
                ControlResponse::refused("synthetic-socket-canary", ControlReason::NotRunning)
            };
            let mut response = serde_json::to_value(response).unwrap();
            response["diagnostic"] = Value::String("synthetic-socket-canary".into());
            writeln!(stream, "{response}").unwrap();
        });
        let output = Command::new(bin("oneharness"))
            .args(["interrupt", "--session", "s", "--format", "json"])
            .current_dir(&*scratch)
            .envs(live.child_env())
            .env("ONEHARNESS_CONFIG", config_path)
            .env_remove("ONEHARNESS_NO_CONFIG")
            .output()
            .unwrap();
        server.join().unwrap();
        assert_eq!(output.status.success(), passes && !blocked);
        assert!(!String::from_utf8_lossy(&output.stdout).contains("synthetic-socket-canary"));
        assert!(!String::from_utf8_lossy(&output.stderr).contains("synthetic-socket-canary"));
        if blocked {
            assert_eq!(output.status.code(), Some(2));
            assert!(output.stdout.is_empty());
            live.close().unwrap();
            continue;
        }
        let bytes = domain
            .store()
            .unwrap()
            .get(
                &"synthetic:history/cli-interrupt".parse().unwrap(),
                "cli-interrupt-test",
            )
            .unwrap();
        assert!(String::from_utf8(bytes)
            .unwrap()
            .contains("synthetic-socket-canary"));
        live.close().unwrap();
    }
}

#[test]
fn sealed_child_gets_only_isolated_paths_and_scrubbed_authentication() {
    use oneharness_core::io::confidentiality::Domain;
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-env").unwrap();
    let config_path = config(&scratch, VEHICLE);
    let config =
        oneharness_core::domain::config::parse(&std::fs::read_to_string(&config_path).unwrap())
            .unwrap();
    let domain = Domain::from_config(&config).unwrap().unwrap();
    let live = domain.open_live("turn").unwrap();
    let record = live.path().join("environment.json");
    let paths = [
        "TMPDIR",
        "TMP",
        "TEMP",
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_CACHE_HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        // The harness's own configuration directory.
        if VEHICLE == "codex" {
            "CODEX_HOME"
        } else {
            "CLAUDE_CONFIG_DIR"
        },
    ];
    let scrubbed = oneharness_core::io::billing::SCRUBBED_ENV;
    let mut command = Command::new(bin("oneharness"));
    verified(&mut command, VEHICLE, "synthetic-key");
    command
        .env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION)
        .args(["run", "--config"])
        .arg(config_path)
        .args([
            "--prompt",
            "synthetic-env-prompt",
            "--format",
            "json",
            "--timeout",
            "5",
        ])
        .envs(live.child_env())
        .current_dir(live.work_dir())
        .env_remove("ONEHARNESS_NO_CONFIG")
        .env("MOCK_STDOUT", reply(VEHICLE, "synthetic-reply"))
        .env("MOCK_ENV_FILE", &record)
        .env("ONEHARNESS_HISTORY_DIR", scratch.join("history"));
    for name in scrubbed {
        command.env(name, "synthetic-forbidden-auth");
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let env: Value = serde_json::from_slice(&std::fs::read(record).unwrap()).unwrap();
    assert_eq!(env["ONEHARNESS_DOMAIN"], "synthetic");
    if VEHICLE == "claude-code" {
        assert_eq!(env["CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC"], "1");
    }
    for name in scrubbed {
        assert!(env.get(name).is_none(), "{name}");
    }
    // An inherited area is named the way the domain spells its root: resolved
    // through any link (macOS's `/tmp`), with no verbatim drive prefix.
    for name in paths {
        assert!(
            Path::new(env[name].as_str().unwrap()).starts_with(live.path()),
            "{name}: {} is outside {}",
            env[name],
            live.path().display()
        );
    }
    live.close().unwrap();
}

#[test]
fn interactive_billing_refuses_misleading_http_authorities_and_escaped_keys() {
    for (index, (url, key)) in [
        (
            "http://127.0.0.1:80@remote.invalid/v1/models",
            "synthetic-key",
        ),
        (
            "http://localhost:80@remote.invalid/v1/models",
            "synthetic-key",
        ),
        ("http://remote.invalid/v1/models", "synthetic-key"),
        ("http://127.0.0.1:1/v1/models", "invalid\"key"),
        ("http://127.0.0.1:1/v1/models", "invalid\\key"),
        ("http://127.0.0.1:1/v1/models", ""),
        ("http://127.0.0.1:1/v1/models", "invalid\nkey"),
    ]
    .iter()
    .enumerate()
    {
        let scratch = ScratchDir::under(
            &oneharness_e2e::short_temp_root(),
            &format!("b-url-{index}"),
        )
        .unwrap();
        let config = config(&scratch, "claude-code");
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "interactive_billing_child"])
            .env("BILLING_TEST_CONFIG", config)
            .env("ONEHARNESS_ANTHROPIC_KEY_CHECK_URL", url)
            .env("BILLING_VARIANT_KEY", key)
            .env_remove("BILLING_TEST_SUCCESS")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(
            !scratch.join("domain/history/billing").exists(),
            "invalid URL or key reached the HTTP client"
        );
    }
}

#[test]
fn sealed_shared_history_open_failure_refuses_before_spawn() {
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-shared").unwrap();
    let path = config(&scratch, VEHICLE);
    let blocked = scratch.join("shared-history");
    std::fs::write(&blocked, "not-a-directory").unwrap();
    let spawned = scratch.join("spawned");
    let output = verified(&mut sealed_cli(&path, ""), VEHICLE, "synthetic-key")
        .args(["run", "--config"])
        .arg(&path)
        .args(["--prompt", "synthetic-open-failure", "--history-dir"])
        .arg(&blocked)
        .env_remove("ONEHARNESS_NO_CONFIG")
        .env_remove("ONEHARNESS_DOMAIN")
        .env("MOCK_ARGV_FILE", &spawned)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!spawned.exists());
    assert!(!scratch.join("later-spawned").exists());
    assert_eq!(
        std::fs::read_dir(scratch.join("domain/live"))
            .unwrap()
            .count(),
        0
    );
    let outward = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!outward.contains("synthetic-open-failure"));
    assert!(!outward.contains(blocked.to_str().unwrap()));
    let pointer = scratch.join("pointer-directory");
    std::fs::create_dir(&pointer).unwrap();
    let continued = verified(&mut sealed_cli(&path, ""), VEHICLE, "synthetic-key")
        .args(["run", "--config"])
        .arg(&path)
        .args(["--prompt", "synthetic-pointer", "--history-dir"])
        .arg(scratch.join("working-history"))
        .arg("--history-pointer-file")
        .arg(&pointer)
        .env_remove("ONEHARNESS_NO_CONFIG")
        .env("MOCK_STDOUT", reply(VEHICLE, "synthetic-reply"))
        .env_remove("ONEHARNESS_DOMAIN")
        .output()
        .unwrap();
    assert!(continued.status.success(), "{continued:?}");
    let warning = String::from_utf8(continued.stderr).unwrap();
    assert!(warning.contains("sealed history pointer write failed"));
    assert!(!warning.contains(pointer.to_str().unwrap()));
}

/// The history id of every sealed run the shared shape sessions under `shared` opened.
fn opened_history_ids(shared: &Path) -> Vec<String> {
    let mut ids = Vec::new();
    for entry in std::fs::read_dir(shared.join("domain-synthetic")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "jsonl") {
            for line in std::fs::read_to_string(&path).unwrap().lines() {
                let line: Value = serde_json::from_str(line).unwrap();
                if line["type"] == "run-started" {
                    ids.push(line["history_id"].as_str().unwrap().to_string());
                }
            }
        }
    }
    ids
}

/// One sealed archive, decrypted through the CLI.
fn sealed_archive(config: &Path, id: &str) -> String {
    let shown = Command::new(bin("oneharness"))
        .args(["history", "show", "--domain", "synthetic", id, "--config"])
        .arg(config)
        .env_remove("ONEHARNESS_NO_CONFIG")
        .env("ONEHARNESS_DOMAIN", "synthetic")
        .output()
        .unwrap();
    assert!(shown.status.success(), "{shown:?}");
    String::from_utf8(shown.stdout).unwrap()
}

#[test]
fn sealed_parallel_dispatch_gates_each_unit_and_seals_each_session() {
    // Every unit of a parallel run is gated on its own: the verified unit
    // runs and is sealed, and the unverified one beside it is refused without
    // spawning, in the same run.
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-par").unwrap();
    let path = config(&scratch, VEHICLE);
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace(
            &format!(r#"harnesses = ["{VEHICLE}:api-key", "{VEHICLE}:later"]"#),
            &format!(r#"harnesses = ["{VEHICLE}:api-key", "opencode:cleared"]"#),
        )
        .replace(
            "[env]",
            &format!(
                "[harness.opencode.variant.cleared]\nbin = '{}'\nbilling = \"api-key\"\ncleared_domains = [\"synthetic\"]\nenv = {{ MOCK_ARGV_FILE = '{}' }}\n[env]",
                bin("oneharness-mock-harness").display(),
                scratch.join("unverified-spawned").display()
            ),
        );
    assert!(text.contains("opencode:cleared") && text.contains("[harness.opencode"));
    std::fs::write(&path, text).unwrap();
    let shared = scratch.join("shared");
    let output = verified(&mut sealed_cli(&path, ""), VEHICLE, "synthetic-key")
        .args(["run", "--config"])
        .arg(&path)
        .args([
            "--run-mode",
            "parallel",
            "--prompt",
            "parallel-prompt-canary",
            "--format",
            "json",
            "--timeout",
            "10",
        ])
        .env_remove("ONEHARNESS_NO_CONFIG")
        .env_remove("ONEHARNESS_DOMAIN")
        .env("MOCK_STDOUT", reply(VEHICLE, "parallel-reply-canary"))
        .env("ONEHARNESS_HISTORY_DIR", &shared)
        .output()
        .unwrap();
    let outward = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!outward.contains("canary"), "{outward}");
    assert!(!output.status.success(), "{outward}");
    let report: Value = serde_json::from_slice(&output.stdout).expect(&outward);
    let results = report["results"].as_array().unwrap();
    assert_eq!(results.len(), 2, "{outward}");
    let by_id = |id: &str| {
        results
            .iter()
            .find(|result| result["harness_id"] == id)
            .unwrap_or_else(|| panic!("no result for {id}: {outward}"))
    };
    let ran = by_id(&format!("{VEHICLE}:api-key"));
    assert_eq!(ran["status"], "ok", "{outward}");
    assert_eq!(ran["domain"], "synthetic");
    assert_eq!(ran["text_chars"], "parallel-reply-canary".len());
    let refused = by_id("opencode:cleared");
    assert_eq!(refused["failure_kind"], "billing", "{outward}");
    assert!(!scratch.join("unverified-spawned").exists());
    assert_eq!(
        std::fs::read_dir(scratch.join("domain/live"))
            .unwrap()
            .count(),
        0
    );
    let archives: Vec<String> = opened_history_ids(&shared)
        .iter()
        .map(|id| sealed_archive(&path, id))
        .collect();
    assert!(
        archives.iter().any(|archive| {
            archive.contains("parallel-prompt-canary") && archive.contains("parallel-reply-canary")
        }),
        "{archives:?}"
    );
}

#[test]
fn sealed_batch_gates_and_seals_each_prompt_on_both_strategies() {
    // A batch fans one harness over its prompts, by a different driver than a
    // single run on each strategy: every prompt still waits on the handshake,
    // lands in its own sealed session, and leaves no live area.
    for strategy in ["speed", "min-tokens"] {
        let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-batch").unwrap();
        let path = config(&scratch, VEHICLE);
        // A batch fans exactly one harness.
        let text = std::fs::read_to_string(&path).unwrap().replace(
            &format!(r#"harnesses = ["{VEHICLE}:api-key", "{VEHICLE}:later"]"#),
            &format!(r#"harnesses = ["{VEHICLE}:api-key"]"#),
        );
        std::fs::write(&path, text).unwrap();
        let shared = scratch.join("shared");
        let output = verified(&mut sealed_cli(&path, ""), VEHICLE, "synthetic-key")
            .args(["run", "--config"])
            .arg(&path)
            .args([
                "--batch-strategy",
                strategy,
                "--prompt",
                "batch-one-canary",
                "--prompt",
                "batch-two-canary",
                "--format",
                "json",
                "--timeout",
                "10",
            ])
            .env_remove("ONEHARNESS_NO_CONFIG")
            .env_remove("ONEHARNESS_DOMAIN")
            .env("MOCK_STDOUT", reply(VEHICLE, "batch-reply-canary"))
            .env("ONEHARNESS_HISTORY_DIR", &shared)
            .output()
            .unwrap();
        let outward = format!(
            "{strategy}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!outward.contains("canary"), "{outward}");
        assert!(output.status.success(), "{outward}");
        let report: Value = serde_json::from_slice(&output.stdout).expect(&outward);
        let results = report["results"].as_array().unwrap();
        assert_eq!(results.len(), 2, "{outward}");
        for result in results {
            assert_eq!(result["status"], "ok", "{outward}");
            assert_eq!(result["domain"], "synthetic", "{outward}");
            assert_eq!(result["text_chars"], "batch-reply-canary".len());
        }
        assert!(!scratch.join("later-spawned").exists(), "{outward}");
        assert_eq!(
            std::fs::read_dir(scratch.join("domain/live"))
                .unwrap()
                .count(),
            0,
            "{outward}"
        );
        let ids = opened_history_ids(&shared);
        assert_eq!(ids.len(), 2, "{outward}");
        assert_ne!(ids[0], ids[1]);
        let archives: Vec<String> = ids.iter().map(|id| sealed_archive(&path, id)).collect();
        // Each archive opens with its own prompt and holds its reply; the
        // run's whole outcome, which every archive also carries, names both.
        let mut opened: Vec<String> = archives
            .iter()
            .map(|archive| {
                assert!(archive.contains("batch-reply-canary"), "{strategy}");
                let opening: Value = serde_json::from_str(archive.lines().next().unwrap()).unwrap();
                assert_eq!(opening["type"], "run-started", "{strategy}");
                opening["prompt"].as_str().unwrap().to_string()
            })
            .collect();
        opened.sort();
        assert_eq!(
            opened,
            ["batch-one-canary", "batch-two-canary"],
            "{strategy}"
        );
    }
}

#[test]
fn sealed_codex_off_api_key_billing_is_refused_and_leaves_nothing_behind() {
    // Codex's credential is verified only as an OpenAI API key, so a sealed
    // Codex run of a domain billing anything else is refused before the
    // per-run overlay is built or anything is spawned, and the live area the
    // run opened for itself is gone again.
    fn overlays(dir: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.to_string_lossy().contains("run-overlay") {
                found.push(path.clone());
            }
            if path.is_dir() && !path.is_symlink() {
                found.extend(overlays(&path));
            }
        }
        found
    }
    for billing in ["subscription", "none"] {
        let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-codex").unwrap();
        let path = config(&scratch, "codex");
        let text = std::fs::read_to_string(&path).unwrap();
        let text = match billing {
            "none" => text.replace("billing = \"api-key\"\n", ""),
            other => text.replace("\"api-key\"", &format!("\"{other}\"")),
        };
        // The grant that makes an unsealed Codex run build its overlay, given
        // on Linux and macOS. Elsewhere an unsealed run withholds it
        // (`grant::platform_withheld_reason_for`), so the run carries none, and
        // the billing refusal must still come first and leave no overlay behind.
        let text = if cfg!(any(target_os = "linux", target_os = "macos")) {
            format!(
                "allowed_tools = ['Bash({}:*)']\n{text}",
                bin("oneharness-mock-harness").display()
            )
        } else {
            text
        };
        std::fs::write(&path, &text).unwrap();
        let snapshot = scratch.join("snapshot.jsonl");
        let input = scratch.join("input");
        let spawned = scratch.join("spawned");
        let output = sealed_cli(&path, "")
            .args(["run", "--config"])
            .arg(&path)
            .args([
                "--mode",
                "read-only",
                "--prompt",
                "synthetic-overlay",
                "--format",
                "json",
                "--timeout",
                "5",
            ])
            .env_remove("ONEHARNESS_NO_CONFIG")
            .env_remove("ONEHARNESS_DOMAIN")
            .env("OPENAI_API_KEY", "synthetic-key")
            .env("MOCK_HOME_SNAPSHOT", &snapshot)
            .env("MOCK_INPUT_FILE", &input)
            .env("MOCK_ARGV_FILE", &spawned)
            .env("ONEHARNESS_HISTORY_DIR", scratch.join("shared"))
            .output()
            .unwrap();
        let label = format!("codex under {billing}: {output:?}");
        assert!(!output.status.success(), "{label}");
        let report: Value = serde_json::from_slice(&output.stdout).expect(&label);
        let results = report["results"].as_array().expect(&label);
        assert_eq!(results.len(), 1, "{label}");
        assert_eq!(results[0]["failure_kind"], "billing", "{label}");
        assert!(!snapshot.exists(), "{label}");
        assert!(!input.exists(), "{label}");
        assert!(!spawned.exists(), "{label}");
        assert!(!scratch.join("later-spawned").exists(), "{label}");
        assert_eq!(
            std::fs::read_dir(scratch.join("domain/live"))
                .unwrap()
                .count(),
            0,
            "{label}"
        );
        assert_eq!(overlays(&scratch), Vec::<PathBuf>::new(), "{label}");
    }
}

#[test]
fn interrupt_refuses_invalid_file_configuration_without_domain_environment() {
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-intpol").unwrap();
    std::fs::write(scratch.join("oneharness.toml"), "domain = 'hidden'\n[domains.hidden]\nroot = 'relative-root-canary'\nkey = {file = '/synthetic/key'}\n").unwrap();
    let output = Command::new(bin("oneharness"))
        .args(["interrupt", "--session", "synthetic-session", "--cwd"])
        .arg(&*scratch)
        .env_remove("ONEHARNESS_NO_CONFIG")
        .env_remove("ONEHARNESS_DOMAIN")
        .env_remove("ONEHARNESS_CONFIG")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&output.stderr).contains("relative-root-canary"));
}

#[test]
fn sealed_run_without_resolvable_history_refuses_before_spawn_and_recovers() {
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-nohome").unwrap();
    let path = config(&scratch, VEHICLE);
    let spawned = scratch.join("spawned");
    // The enclosing `domain exec` routes the home and state directories into
    // its area; the run itself is started with none of them.
    let unset = "unset HOME XDG_STATE_HOME LOCALAPPDATA APPDATA USERPROFILE &&";
    let command = |prelude: &str| {
        let mut command = sealed_cli(&path, prelude);
        verified(&mut command, VEHICLE, "synthetic-key")
            .args(["run", "--config"])
            .arg(&path)
            .args(["--prompt", "synthetic-no-history"])
            .env("MOCK_STDOUT", reply(VEHICLE, "synthetic-reply"))
            .env_remove("ONEHARNESS_HISTORY_DIR")
            .env("MOCK_ARGV_FILE", &spawned);
        command
    };
    let output = command(unset).output().unwrap();
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(!spawned.exists());
    assert_eq!(
        std::fs::read_dir(scratch.join("domain/live"))
            .unwrap()
            .count(),
        0
    );
    let state = scratch.join("state");
    let recovered = command(&format!(
        "{unset} export XDG_STATE_HOME='{state}' LOCALAPPDATA='{state}' &&",
        state = state.display()
    ))
    .output()
    .unwrap();
    assert!(recovered.status.success(), "{recovered:?}");
    // The turn itself, not only the release probe that precedes it.
    assert_ne!(std::fs::read_to_string(&spawned).unwrap(), "--version");
}

// Windows searches system directories before PATH; Unix can isolate lookup.
#[cfg(unix)]
#[test]
fn interactive_billing_refuses_missing_http_client_and_seals_its_spawn_error() {
    use oneharness_core::io::confidentiality::Domain;
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-noclient").unwrap();
    let config = config(&scratch, "claude-code");
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "interactive_billing_child"])
        .env("BILLING_TEST_CONFIG", &config)
        .env(
            "ONEHARNESS_ANTHROPIC_KEY_CHECK_URL",
            "http://127.0.0.1:1/v1/models",
        )
        .env("BILLING_VARIANT_KEY", "synthetic-key")
        .env_remove("BILLING_TEST_SUCCESS")
        .env("PATH", scratch.join("no-executables"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let parsed =
        oneharness_core::domain::config::parse(&std::fs::read_to_string(config).unwrap()).unwrap();
    let domain = Domain::from_config(&parsed).unwrap().unwrap();
    let files: Vec<_> = std::fs::read_dir(domain.root().join("history/billing"))
        .unwrap()
        .collect();
    assert_eq!(files.len(), 1);
    let name = files[0].as_ref().unwrap().file_name();
    let reference = format!("synthetic:billing/{}", name.to_str().unwrap())
        .parse()
        .unwrap();
    let full = domain
        .store()
        .unwrap()
        .get(&reference, "missing-client-test")
        .unwrap();
    let evidence: Value = serde_json::from_slice(&full).unwrap();
    let error = evidence["error"].as_str().unwrap();
    assert!(
        error.contains("failed to spawn") && error.contains("curl"),
        "{error}"
    );
}

/// A local stand-in for OpenAI's prompt-less key check, answering every
/// request 200 for as long as the test process lives; returns its URL.
fn codex_key_check() -> String {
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
                "HTTP/1.1 200 Reply\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            );
        }
    });
    url
}

/// Link `link` to the directory `target` (on Windows a directory symbolic
/// link, which an account makes only holding the privilege, as the
/// GitHub-hosted runners' administrator does).
fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target, link).unwrap();
}

/// Remove a link [`link_dir`] made: Windows removes a directory link as the
/// directory it stands for, Unix as a file.
fn unlink_dir(link: &Path) {
    #[cfg(unix)]
    std::fs::remove_file(link).unwrap();
    #[cfg(windows)]
    std::fs::remove_dir(link).unwrap();
}

/// Every sealed harness this platform runs: Codex everywhere, and Claude Code
/// where it has a sandbox to seal a turn in (not native Windows).
fn sealed_harnesses() -> &'static [&'static str] {
    if NATIVE_WINDOWS {
        &["codex"]
    } else {
        &["claude-code", "codex"]
    }
}

#[test]
fn inherited_live_rejects_existing_child_home_symlinks_and_recovers() {
    for harness in sealed_harnesses() {
        inherited_live_rejects_child_home_links(harness);
    }
}

fn inherited_live_rejects_child_home_links(harness: &str) {
    use oneharness_core::io::confidentiality::Domain;
    let scratch = ScratchDir::under(
        &oneharness_e2e::short_temp_root(),
        &format!("b-links-{harness}"),
    )
    .unwrap();
    let path = config(&scratch, harness);
    let parsed =
        oneharness_core::domain::config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let domain = Domain::from_config(&parsed).unwrap().unwrap();
    let live = domain.open_live("inherited").unwrap();
    let spawned = scratch.join("spawned");
    let key_check = codex_key_check();
    let run = || {
        Command::new(bin("oneharness"))
            .env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION)
            .env("OPENAI_API_KEY", "synthetic-key")
            .env("ONEHARNESS_CODEX_KEY_CHECK_URL", &key_check)
            .env_remove("CODEX_HOME")
            .args(["run", "--config"])
            .arg(&path)
            .args([
                "--prompt",
                "symlink-prompt-canary",
                "--format",
                "json",
                "--timeout",
                "5",
            ])
            .env_remove("ONEHARNESS_NO_CONFIG")
            .env("ANTHROPIC_API_KEY", "synthetic-key")
            .env("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT)
            .envs(live.child_env())
            // Inside the area it inherits, at the area itself, so a `work`
            // replaced by a link below is refused as a link, not as a
            // working directory that resolved elsewhere.
            .current_dir(live.path())
            .env("ONEHARNESS_HISTORY_DIR", scratch.join("shared"))
            .env("MOCK_ARGV_FILE", &spawned)
            .output()
            .unwrap()
    };
    // A sealed run probes its release (`--version`) before any turn, and a
    // sealed Codex run logs its key in (`login`); neither is a turn, so only
    // another argv is one spawned.
    let turn_spawned = || {
        std::fs::read_to_string(&spawned)
            .is_ok_and(|argv| argv != "--version" && !argv.starts_with("login"))
    };
    let outside = scratch.join("outside");
    std::fs::create_dir(&outside).unwrap();
    for name in [
        "home",
        "appdata",
        "localappdata",
        "xdg-cache",
        "xdg-config",
        "xdg-data",
        "xdg-state",
    ] {
        let path = live.path().join(name);
        if path.exists() {
            std::fs::remove_dir_all(&path).unwrap();
        }
        link_dir(&outside, &path);
        let failed = run();
        let report: Value = serde_json::from_slice(&failed.stdout).unwrap();
        assert_eq!(
            report["results"][0]["failure_kind"], "billing",
            "{harness} {name}: {failed:?}"
        );
        assert!(!turn_spawned(), "{name}");
        let outward = format!(
            "{}{}",
            String::from_utf8_lossy(&failed.stdout),
            String::from_utf8_lossy(&failed.stderr)
        );
        assert!(!outward.contains("canary") && !outward.contains(outside.to_str().unwrap()));
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        unlink_dir(&path);
        let recovered = run();
        assert!(
            recovered.status.success(),
            "{harness} {name}: {recovered:?}"
        );
        assert!(turn_spawned(), "{harness} {name}");
        std::fs::remove_file(&spawned).unwrap();
    }
    // Links in the area's writable directories are refused before planning:
    // prompt writes and sandbox grants must never follow them. Removing a
    // link lets the next turn recreate an owner-only directory and recover.
    for name in ["tmp", "work", "files"] {
        let path = live.path().join(name);
        std::fs::remove_dir_all(&path).unwrap();
        link_dir(&outside, &path);
        let failed = run();
        assert_eq!(
            failed.status.code(),
            Some(2),
            "{harness} {name}: {failed:?}"
        );
        assert!(failed.stdout.is_empty(), "{name}: {failed:?}");
        assert!(!spawned.exists());
        let stderr = String::from_utf8_lossy(&failed.stderr);
        assert!(!stderr.contains("canary") && !stderr.contains(outside.to_str().unwrap()));
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        assert!(Domain::from_config(&parsed)
            .unwrap()
            .unwrap()
            .live_at(live.path())
            .is_err());
        unlink_dir(&path);
        let recovered = run();
        assert!(
            recovered.status.success(),
            "{harness} {name}: {recovered:?}"
        );
        assert!(turn_spawned(), "{harness} {name}");
        for directory in [live.tmp(), live.work_dir(), live.files_dir()] {
            let metadata = std::fs::symlink_metadata(&directory).unwrap();
            assert!(metadata.is_dir() && !metadata.file_type().is_symlink());
        }
        std::fs::remove_file(&spawned).unwrap();
    }
    live.close().unwrap();
}

#[test]
fn native_transcript_billing_evidence_changes_the_runner_result() {
    if NATIVE_WINDOWS {
        // Claude Code's own transcript: no sealed turn of it starts here.
        let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-native").unwrap();
        let path = config(&scratch, "claude-code");
        let output = sealed_cli(&path, "")
            .args(["run", "--config"])
            .arg(&path)
            .args(["--prompt", "native-prompt-canary", "--format", "json"])
            .env("ANTHROPIC_API_KEY", "synthetic-key")
            .env("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT)
            .env("MOCK_ARGV_FILE", scratch.join("spawned"))
            .output()
            .unwrap();
        assert_claude_refused_natively(
            &output,
            &[&scratch.join("spawned"), &scratch.join("later-spawned")],
        );
        return;
    }
    for credential in ["key", "subscription"] {
        let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-native").unwrap();
        let path = config(&scratch, "claude-code");
        let output = sealed_cli(&path, "")
            .args(["run", "--config"]).arg(&path)
            .args(["--prompt", "native-prompt-canary", "--format", "json", "--timeout", "5"])
            .env_remove("ONEHARNESS_NO_CONFIG").env_remove("ONEHARNESS_DOMAIN")
            .env("ONEHARNESS_HISTORY_DIR", scratch.join("history"))
            .env("ANTHROPIC_API_KEY", "synthetic-key")
            .env("MOCK_BILLING_ACCOUNT", r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#)
            .env("MOCK_BILLING_TRANSCRIPT", serde_json::json!({"type":"api-request-route", "credential":credential}).to_string())
            .output().unwrap();
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        let result = &report["results"][0];
        assert_eq!(report["results"].as_array().unwrap().len(), 1);
        assert!(!scratch.join("later-spawned").exists());
        if credential == "key" {
            assert_eq!(result["status"], "ok");
        } else {
            assert_eq!(result["failure_kind"], "billing");
        }
        assert!(!String::from_utf8_lossy(&output.stdout).contains("native-prompt-canary"));
    }
}

#[test]
fn contradictory_native_evidence_stops_a_failure_the_chain_would_fall_through() {
    if NATIVE_WINDOWS {
        // Both twins are Claude Code, refused before either is tried.
        for stream in ["--no-stream", "--stream"] {
            let scratch =
                ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-natfall").unwrap();
            let path = config(&scratch, "claude-code");
            let output = sealed_cli(&path, "")
                .args(["run", "--config"])
                .arg(&path)
                .args([
                    stream,
                    "--prompt",
                    "native-prompt-canary",
                    "--format",
                    "json",
                ])
                .env("ANTHROPIC_API_KEY", "synthetic-key")
                .env("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT)
                .env("MOCK_ARGV_FILE", scratch.join("spawned"))
                .output()
                .unwrap();
            assert_claude_refused_natively(
                &output,
                &[&scratch.join("spawned"), &scratch.join("later-spawned")],
            );
        }
        return;
    }
    // The first twin fails the way a chain moves past (not logged in). With a
    // consistent transcript the later twin is tried; with one contradicting
    // the handshake the turn ends `billing` and the later twin never spawns,
    // on the buffered and the streaming driver alike.
    for stream in ["--no-stream", "--stream"] {
        for credential in ["key", "subscription"] {
            let scratch =
                ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-natfall").unwrap();
            let path = config(&scratch, "claude-code");
            let output = sealed_cli(&path, "")
                .args(["run", "--config"])
                .arg(&path)
                .args([
                    stream,
                    "--prompt",
                    "native-prompt-canary",
                    "--format",
                    "json",
                    "--timeout",
                    "5",
                ])
                .env_remove("ONEHARNESS_NO_CONFIG")
                .env_remove("ONEHARNESS_DOMAIN")
                .env("ONEHARNESS_HISTORY_DIR", scratch.join("history"))
                .env("ANTHROPIC_API_KEY", "synthetic-key")
                .env("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT)
                .env(
                    "MOCK_BILLING_TRANSCRIPT",
                    serde_json::json!({"type":"api-request-route", "credential":credential})
                        .to_string(),
                )
                .env(
                    "MOCK_STDOUT",
                    r#"{"type":"result","is_error":true,"result":"Not logged in · Please run /login"}"#,
                )
                .env("MOCK_EXIT", "7")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let label = format!("{stream} {credential}: {stdout}");
            assert!(!stdout.contains("native-prompt-canary"), "{label}");
            // The report is the whole of a buffered stdout and the last frame
            // of a streamed one.
            let last: Value = if stream == "--stream" {
                serde_json::from_str(stdout.lines().last().expect(&label)).expect(&label)
            } else {
                serde_json::from_str(&stdout).expect(&label)
            };
            let report = if last["report"].is_object() {
                &last["report"]
            } else {
                &last
            };
            let results = report["results"].as_array().expect(&label);
            if credential == "key" {
                assert!(scratch.join("later-spawned").exists(), "{label}");
                assert_eq!(results.len(), 2, "{label}");
            } else {
                assert!(!scratch.join("later-spawned").exists(), "{label}");
                assert_eq!(results.len(), 1, "{label}");
                assert_eq!(results[0]["failure_kind"], "billing", "{label}");
            }
        }
    }
}

#[test]
fn sealed_index_append_failure_fails_the_run_and_recovers() {
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "b-index").unwrap();
    let path = config(&scratch, VEHICLE);
    // A turn whose output carries a canary that must never leave the domain.
    let turn = if VEHICLE == "codex" {
        reply(VEHICLE, "index-output-canary")
    } else {
        concat!(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"index-tool","name":"Read","input":{}}]}}"#,
            "\n",
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"index-tool","content":"index-output-canary"}]}}"#
        )
        .to_string()
    };
    let shared = scratch.join("shared");
    std::fs::create_dir(&shared).unwrap();
    let blocked = shared.join(".index.d");
    std::fs::write(&blocked, "index-fault-canary").unwrap();
    let run = || {
        verified(&mut sealed_cli(&path, ""), VEHICLE, "synthetic-key")
            .args(["run", "--config"])
            .arg(&path)
            .args([
                "--stream",
                "--prompt",
                "index-prompt-canary",
                "--format",
                "json",
                "--timeout",
                "5",
            ])
            .env_remove("ONEHARNESS_NO_CONFIG")
            .env_remove("ONEHARNESS_DOMAIN")
            .env("MOCK_STDOUT", &turn)
            .env("ONEHARNESS_HISTORY_DIR", &shared)
            .output()
            .unwrap()
    };
    let failed = run();
    assert!(!failed.status.success(), "{failed:?}");
    let outward = format!(
        "{}{}",
        String::from_utf8_lossy(&failed.stdout),
        String::from_utf8_lossy(&failed.stderr)
    );
    assert!(!outward.contains("canary"));
    assert!(!outward.contains(scratch.join("domain").to_str().unwrap()));
    std::fs::remove_file(blocked).unwrap();
    let recovered = run();
    assert!(recovered.status.success(), "{recovered:?}");
}
