//! Domain selection through the shipped configuration and run boundaries.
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
fn call(path: &Path, domain: Option<&str>, verb: &str) -> Output {
    let mut command = Command::new(bin("oneharness"));
    command
        .args([verb, "--config"])
        .arg(path)
        .args(["--format", "json"])
        .env_remove("ONEHARNESS_NO_CONFIG")
        .env_remove("ONEHARNESS_DOMAIN")
        .env_remove("ONEHARNESS_HARNESSES")
        .env_remove("ONEHARNESS_ALL");
    if let Some(domain) = domain {
        command.env("ONEHARNESS_DOMAIN", domain);
    }
    if verb == "run" {
        command.args(["--prompt", "synthetic", "--print-command"]);
    }
    command.output().unwrap()
}
fn policy(dir: &Path) -> String {
    format!(
        r#"harnesses = ["claude-code:s1", "codex:s1", "claude-code:s2", "claude-code"]
[domains.synthetic]
root = '{}'
key = {{ file = '{}' }}
billing = "api-key"
[harness.claude-code]
model = "m1"
[harness.claude-code.variant.s1]
billing = "subscription"
[harness.claude-code.variant.s2]
billing = "subscription"
[harness.claude-code.variant.k]
billing = "api-key"
cleared_domains = ["synthetic"]
[harness.codex]
model = "m2"
[harness.codex.variant.s1]
billing = "subscription"
[harness.codex.variant.k]
billing = "api-key"
cleared_domains = ["synthetic"]
"#,
        dir.join("private").display(),
        dir.join("key").display()
    )
}
#[test]
fn domains_config_layers_env_twins_and_unsealed_selection() {
    let scratch = ScratchDir::new("domains-config").unwrap();
    std::fs::write(scratch.join("parent.toml"), policy(&scratch)).unwrap();
    let role = scratch.join("role.toml");
    std::fs::write(&role, "extends = 'parent.toml'\ndomain = 'synthetic'").unwrap();
    let output = call(&role, None, "config");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report["harnesses"]["value"],
        serde_json::json!(["claude-code:k", "codex:k"])
    );
    assert_eq!(report["domain_replacements"].as_array().unwrap().len(), 4);
    std::fs::write(&role, "extends = 'parent.toml'").unwrap();
    let output = call(&role, Some("synthetic"), "config");
    let sealed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(sealed["harnesses"], report["harnesses"]);
    let output = call(&role, None, "config");
    let unsealed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(unsealed["harnesses"]["value"].as_array().unwrap().len(), 4);
}
#[test]
fn domains_config_refuses_every_offending_entry_before_run() {
    let scratch = ScratchDir::new("domains-config-refusal").unwrap();
    let path = scratch.join("role.toml");
    let base = policy(&scratch);
    for (changed, names) in [
        (format!("domain = 'synthetic'\n{}", base.replace("claude-code:s1", "claude-code:k").replace("billing = \"api-key\"\ncleared_domains", "billing = \"subscription\"\ncleared_domains")), vec!["claude-code:k"]),
        (format!("domain = 'synthetic'\n{}", base.replace("[harness.codex.variant.k]", "[harness.codex.variant.k]\nmodel = 'other'")), vec!["codex:s1"]),

        (format!("domain = 'missing'\n{base}"), vec!["missing"]),
        (format!("domain = 'synthetic'\n{}", base.replace(&scratch.join("private").display().to_string(), "relative")), vec!["synthetic"]),
        (format!("domain = 'synthetic'\n{}", base.replace("cleared_domains = [\"synthetic\"]", "cleared_domains = []")), vec!["claude-code:s1", "codex:s1", "claude-code:s2", "claude-code"]),
        (format!("domain = 'synthetic'\n{base}\n[harness.claude-code.variant.other]\nbilling = 'api-key'\ncleared_domains = ['synthetic']"), vec!["claude-code:s1", "claude-code:s2"]),
    ] {
        std::fs::write(&path, changed).unwrap();
        for verb in ["config", "run"] {
            let output = call(&path, None, verb);
            assert_eq!(output.status.code(), Some(2));
            let message = String::from_utf8_lossy(&output.stderr);
            for name in &names { assert!(message.contains(name), "{message}"); }
            assert!(output.stdout.is_empty());
        }
    }
}

#[test]
fn domains_config_runs_the_cleared_twin_instead_of_the_subscription_entry() {
    let scratch = ScratchDir::new("domains-config-spawn").unwrap();
    let path = scratch.join("role.toml");
    let source = policy(&scratch)
        .replace(
            "\"codex:s1\", \"claude-code:s2\", \"claude-code\"",
            "\"claude-code:s1\"",
        )
        .replace(
            "[harness.claude-code.variant.s1]",
            "[harness.claude-code.variant.s1]\nbin = 'subscription-must-not-spawn'",
        )
        .replace(
            "[harness.claude-code.variant.k]",
            &format!(
                "[harness.claude-code.variant.k]\nbin = '{}'",
                bin("oneharness-mock-harness").display()
            ),
        );
    std::fs::write(&path, format!("domain = 'synthetic'\n{source}")).unwrap();
    std::fs::write(scratch.join("key"), [7u8; 32]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(scratch.join("key"), std::fs::Permissions::from_mode(0o600))
            .unwrap();
    }
    let output = Command::new(bin("oneharness"))
        .args(["run", "--config"]).arg(&path)
        .args(["--prompt", "synthetic", "--format", "json", "--timeout", "5"])
        .env_remove("ONEHARNESS_NO_CONFIG").env_remove("ONEHARNESS_DOMAIN")
        .env_remove("ONEHARNESS_HARNESSES").env_remove("ONEHARNESS_ALL")
        .env("ANTHROPIC_API_KEY", "synthetic-key")
        .env("MOCK_BILLING_ACCOUNT", r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#)
        .env("ONEHARNESS_HISTORY_DIR", scratch.join("shared"))
        .output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["results"][0]["harness_id"], "claude-code:k");
    assert_eq!(report["results"][0]["status"], "ok");
}

#[test]
fn domain_declarations_replace_whole_and_clearance_can_be_revoked() {
    let scratch = ScratchDir::new("domain-replacement").unwrap();
    std::fs::write(scratch.join("parent.toml"), policy(&scratch)).unwrap();
    let role = scratch.join("role.toml");
    let inherited = "extends = 'parent.toml'\ndomain = 'synthetic'\n[harness.claude-code.variant.k]\nmodel = 'm1'\n";
    std::fs::write(&role, inherited).unwrap();
    let output = call(&role, None, "config");
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report["harnesses"]["value"],
        serde_json::json!(["claude-code:k", "codex:k"])
    );
    assert_eq!(
        report["harness"]["claude-code"]["variant"]["k"]["cleared_domains"]["value"],
        serde_json::json!(["synthetic"])
    );

    std::fs::write(&role, format!("{inherited}cleared_domains = []\n")).unwrap();
    for verb in ["config", "run"] {
        let output = call(&role, None, verb);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        let error = String::from_utf8_lossy(&output.stderr);
        for entry in ["claude-code:s1", "claude-code:s2", "claude-code"] {
            assert!(error.contains(entry), "{error}");
        }
    }

    let replacement = format!("extends = 'parent.toml'\ndomain = 'synthetic'\n[domains.synthetic]\nroot = '{}'\nkey = {{ file = '{}' }}\n", scratch.join("replacement").display(), scratch.join("replacement-key").display());
    std::fs::write(&role, &replacement).unwrap();
    let output = call(&role, None, "config");
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        report["domains"]["synthetic"]["billing"].is_null(),
        "{report}"
    );
    assert_eq!(
        report["domains"]["synthetic"]["root"],
        scratch.join("replacement").to_string_lossy().as_ref()
    );
    for partial in ["billing = 'subscription'", "root = '/absolute'"] {
        std::fs::write(
            &role,
            format!(
                "extends = 'parent.toml'\ndomain = 'synthetic'\n[domains.synthetic]\n{partial}\n"
            ),
        )
        .unwrap();
        let output = call(&role, None, "config");
        assert_eq!(output.status.code(), Some(2), "{output:?}");
    }
}

#[test]
fn domain_environment_sources_cache_paths_and_protect_are_validated_by_loader() {
    let scratch = ScratchDir::new("domain-environment-paths").unwrap();
    let parent_dir = scratch.join("parent");
    std::fs::create_dir(&parent_dir).unwrap();
    let parent = parent_dir.join("policy.toml");
    let child = scratch.join("role.toml");
    std::fs::write(
        &parent,
        r#"
[domains.synthetic]
root_from = "DOMAIN_TEST_ROOT"
key = {file_from = "DOMAIN_TEST_KEY"}
[[domains.synthetic.export.review]]
name = "check"
command = ["checker"]
cache_inputs = ["rules", {path_from = "DOMAIN_TEST_RULES"}]
"#,
    )
    .unwrap();
    std::fs::write(&child, "extends = 'parent/policy.toml'").unwrap();
    let run = |root: Option<&Path>, protect: Option<&str>| {
        if let Some(protect) = protect {
            let text = std::fs::read_to_string(&parent).unwrap();
            std::fs::write(
                &parent,
                text.replace(
                    "root_from =",
                    &format!("protect = ['{protect}']\nroot_from ="),
                ),
            )
            .unwrap();
        }
        let mut command = Command::new(bin("oneharness"));
        command
            .args(["config", "--format", "json", "--config"])
            .arg(&child)
            .env_remove("ONEHARNESS_NO_CONFIG")
            .env_remove("ONEHARNESS_DOMAIN")
            .env_remove("DOMAIN_TEST_ROOT");
        if let Some(root) = root {
            command.env("DOMAIN_TEST_ROOT", root);
        }
        command.output().unwrap()
    };
    assert_eq!(run(None, None).status.code(), Some(2));
    assert_eq!(
        run(Some(Path::new("relative")), None).status.code(),
        Some(2)
    );
    let output = run(Some(&scratch.join("private")), None);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report["domains"]["synthetic"]["export"]["review"][0]["cache_inputs"][0],
        parent_dir.join("rules").to_string_lossy().as_ref()
    );
    assert_eq!(
        report["domains"]["synthetic"]["export"]["review"][0]["cache_inputs"][1]["path_from"],
        "DOMAIN_TEST_RULES"
    );
    assert_eq!(
        run(Some(&scratch.join("private")), Some("relative"))
            .status
            .code(),
        Some(2)
    );
}
