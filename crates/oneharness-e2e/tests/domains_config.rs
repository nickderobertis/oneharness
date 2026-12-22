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
/// `oneharness domain exec synthetic --config <path> -- <wrapper>
/// [env <envs>] <oneharness>`: what the caller appends runs from the `work`
/// directory of the live area exec opens, as a sealed run must, with `envs`
/// set past exec's own sealed environment.
fn sealed(path: &Path, envs: &[(&str, &Path)]) -> Command {
    let mut command = Command::new(bin("oneharness"));
    command
        .args(["domain", "exec", "synthetic", "--config"])
        .arg(path)
        .args([
            "--",
            "sh",
            "-c",
            r#"cd "$_ONEHARNESS_DOMAIN_LIVE/work" && exec "$@""#,
            "sh",
            "env",
        ])
        .env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION)
        .args(envs.iter().map(|(key, value)| {
            let mut assignment = std::ffi::OsString::from(format!("{key}="));
            assignment.push(value);
            assignment
        }))
        .arg(bin("oneharness"));
    command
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
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dcf").unwrap();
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
    let text = Command::new(bin("oneharness"))
        .args(["config", "--config"])
        .arg(&role)
        .args(["--format", "text"])
        .env_remove("ONEHARNESS_NO_CONFIG")
        .env_remove("ONEHARNESS_DOMAIN")
        .output()
        .unwrap();
    assert!(text.status.success(), "{text:?}");
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("domains.synthetic.root:"), "{text}");
    assert!(text.contains("domain_replacements:"), "{text}");
    assert!(text.contains("claude-code:k"), "{text}");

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
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dcf-refuse").unwrap();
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
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dcf-spawn").unwrap();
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
    let shared = scratch.join("shared");
    let output = sealed(&path, &[("ONEHARNESS_HISTORY_DIR", &shared)])
        .args(["run", "--config"]).arg(&path)
        .args(["--prompt", "synthetic", "--format", "json", "--timeout", "5"])
        .env_remove("ONEHARNESS_NO_CONFIG").env_remove("ONEHARNESS_DOMAIN")
        .env_remove("ONEHARNESS_HARNESSES").env_remove("ONEHARNESS_ALL")
        .env("ANTHROPIC_API_KEY", "synthetic-key")
        .env("MOCK_BILLING_ACCOUNT", r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#)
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
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dcf-repl").unwrap();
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
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dcf-env").unwrap();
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

#[test]
fn domain_policy_rejects_invalid_export_sources_and_clearance_names() {
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dcf-invalid").unwrap();
    let path = scratch.join("oneharness.toml");
    let base = format!(
        "[domains.synthetic]\nroot = {:?}\nkey = {{file = {:?}}}\n",
        scratch.join("private").to_string_lossy(),
        scratch.join("key").to_string_lossy()
    );
    let export = "\n[[domains.synthetic.export.review]]\nname = 'check'\ncommand = ['checker']\n";
    let invalid = [
        base.replace("root =", "root_from ="),
        base.replace("key = {file =", "key = {file_from ="),
        base.replace(
            &format!(
                "key = {{file = {:?}}}",
                scratch.join("key").to_string_lossy()
            ),
            "key = {keyring = {service = '', account = 'a'}}",
        ),
        base.replace(
            &format!(
                "key = {{file = {:?}}}",
                scratch.join("key").to_string_lossy()
            ),
            "key = {keyring = {service = 's', account = ''}}",
        ),
        format!("{base}{export}cache_inputs = ['']"),
        format!("{base}{export}cache_inputs = [\"\\u0000\"]"),
        format!("{base}{export}cache_inputs = [{{path_from = 'bad-var'}}]"),
        format!("{base}{}", export.replace("name = 'check'", "name = ''")),
        format!(
            "{base}{}",
            export.replace("command = ['checker']", "command = ['']")
        ),
        format!("{base}{export}timeout_secs = 0"),
        format!("{base}\n[harness.claude-code.variant.k]\ncleared_domains = ['Bad_domain']"),
    ];
    for (index, invalid) in invalid.iter().enumerate() {
        std::fs::write(&path, invalid).unwrap();
        let output = call(&path, None, "config");
        assert_eq!(output.status.code(), Some(2), "case {index}: {output:?}");
    }
    std::fs::write(&path, format!("{base}{export}cache_inputs = ['rules']")).unwrap();
    assert!(call(&path, None, "config").status.success());
}

// llmlint: ignore-block[e2e_not_mocked] Only Claude Code's process is the mock harness, at its variant's `bin`, scripted to present a subscription or API-key credential at its handshake and to route its transcript on one or the other: the gate cannot run the paid, authenticated CLI, nor make it switch credentials on demand. The built `oneharness`, its config, domain and billing checks are real.
#[test]
fn a_harness_billing_entry_overrides_the_domains_billing_for_that_harness_alone() {
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dcf-hb").unwrap();
    let path = scratch.join("role.toml");
    let mock = bin("oneharness-mock-harness");
    // The domain bills an API key, but names Claude Code a subscription: its
    // entries resolve to the cleared subscription twin, Codex's to the key.
    let source = policy(&scratch)
        .replace(
            "billing = \"api-key\"\n[harness.claude-code]",
            "billing = \"api-key\"\n[domains.synthetic.harness_billing]\nclaude-code = \"subscription\"\n[harness.claude-code]",
        )
        .replace(
            "[harness.claude-code.variant.s2]\nbilling = \"subscription\"",
            &format!(
                "[harness.claude-code.variant.s2]\nbilling = \"subscription\"\ncleared_domains = [\"synthetic\"]\nbin = '{}'",
                mock.display()
            ),
        )
        .replace(
            "[harness.claude-code.variant.k]",
            "[harness.claude-code.variant.k]\nbin = 'api-key-twin-must-not-spawn'",
        );
    assert!(
        source.contains("claude-code = \"subscription\""),
        "{source}"
    );
    std::fs::write(&path, format!("domain = 'synthetic'\n{source}")).unwrap();
    let output = call(&path, None, "config");
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report["harnesses"]["value"],
        serde_json::json!(["claude-code:s2", "codex:k"]),
        "{report}"
    );
    assert_eq!(
        report["domains"]["synthetic"]["harness_billing"]["claude-code"], "subscription",
        "{report}"
    );

    // A run of it is held to a subscription, before and after its turn: an
    // API-key credential at its handshake, or a request its transcript routed
    // on the key (which the domain's own `api-key` would accept), ends it
    // `billing`; a subscription's runs.
    std::fs::write(scratch.join("key"), [7u8; 32]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(scratch.join("key"), std::fs::Permissions::from_mode(0o600))
            .unwrap();
    }
    let shared = scratch.join("shared");
    let key_route = r#"{"type":"api-request-route","credential":"key"}"#;
    let subscription_route = r#"{"type":"api-request-route","credential":"subscription"}"#;
    for (account, transcript, ends) in [
        (
            r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#,
            subscription_route,
            "billing",
        ),
        (r#"{"apiProvider":"firstParty"}"#, key_route, "billing"),
        (r#"{"apiProvider":"firstParty"}"#, subscription_route, "ok"),
    ] {
        let output = sealed(&path, &[("ONEHARNESS_HISTORY_DIR", &shared)])
            .args(["run", "--config"])
            .arg(&path)
            .args(["--harness", "claude-code:s1"])
            .args([
                "--prompt",
                "synthetic",
                "--format",
                "json",
                "--timeout",
                "5",
            ])
            .env_remove("ONEHARNESS_NO_CONFIG")
            .env_remove("ONEHARNESS_DOMAIN")
            .env_remove("ONEHARNESS_HARNESSES")
            .env_remove("ONEHARNESS_ALL")
            .env("ANTHROPIC_API_KEY", "synthetic-key")
            .env("MOCK_BILLING_ACCOUNT", account)
            .env("MOCK_BILLING_TRANSCRIPT", transcript)
            .env(
                "MOCK_STDOUT",
                r#"{"type":"result","result":"synthetic-reply"}"#,
            )
            .output()
            .unwrap();
        let report: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| panic!("{transcript}: {output:?}"));
        let result = &report["results"][0];
        assert_eq!(
            result["harness_id"], "claude-code:s2",
            "{transcript}: {report}"
        );
        if ends == "ok" {
            assert_eq!(result["status"], "ok", "{report}");
        } else {
            assert_eq!(result["failure_kind"], "billing", "{report}");
        }
    }
}
// llmlint: ignore-end[e2e_not_mocked]

#[test]
fn a_domain_network_or_harness_billing_entry_it_cannot_read_is_refused_naming_it() {
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dcf-net").unwrap();
    let path = scratch.join("oneharness.toml");
    let base = format!(
        "[domains.synthetic]\nroot = {:?}\nkey = {{file = {:?}}}\n",
        scratch.join("private").to_string_lossy(),
        scratch.join("key").to_string_lossy()
    );
    for (invalid, named) in [
        (format!("{base}network = \"wide\""), "network"),
        (format!("{base}network = true"), "network"),
        (
            format!("{base}[domains.synthetic.harness_billing]\nnot-a-harness = \"api-key\""),
            "not-a-harness",
        ),
        (
            format!("{base}[domains.synthetic.harness_billing]\ncursor = \"free\""),
            "cursor = \"free\"",
        ),
    ] {
        std::fs::write(&path, &invalid).unwrap();
        let output = call(&path, None, "config");
        assert_eq!(output.status.code(), Some(2), "{invalid}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(named), "{invalid}: {stderr}");
    }
    for valid in [
        "network = \"none\"",
        "network = \"open\"",
        "[domains.synthetic.harness_billing]\ncursor = \"subscription\"",
    ] {
        std::fs::write(&path, format!("{base}{valid}")).unwrap();
        let output = call(&path, None, "config");
        assert!(output.status.success(), "{valid}: {output:?}");
    }
}

#[test]
fn domain_skills_and_files_are_refused_unless_each_names_one_plain_entry() {
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dcf-skills").unwrap();
    let path = scratch.join("oneharness.toml");
    let base = format!(
        "[domains.synthetic]\nroot = {:?}\nkey = {{file = {:?}}}\n",
        scratch.join("private").to_string_lossy(),
        scratch.join("key").to_string_lossy()
    );
    let skill = |name: &str| scratch.join(name).to_string_lossy().into_owned();
    let skills = "skills must be absolute directory paths";
    let files = "has invalid or repeated file";
    let invalid = [
        // A relative skill, one with no directory name, one with a control
        // character, and two skills that would land in one directory.
        (format!("{base}skills = ['skills/one']"), skills),
        (format!("{base}skills = ['/']"), skills),
        (
            // A TOML basic string: a Windows path's backslashes escaped.
            format!(
                "{base}skills = [\"{}\\u0007\"]",
                skill("bell").replace('\\', "\\\\")
            ),
            skills,
        ),
        (
            format!(
                "{base}skills = [{:?}, {:?}]",
                skill("a/same"),
                skill("b/same")
            ),
            "declares two skills with one directory name",
        ),
        // A path, a traversal, a hidden name, a repeat, and the suffix a
        // conflicting copy is stored under.
        (format!("{base}files = ['dir/terms.yaml']"), files),
        (format!("{base}files = ['..']"), files),
        (format!("{base}files = ['.hidden']"), files),
        (format!("{base}files = ['terms.yaml', 'terms.yaml']"), files),
        (format!("{base}files = ['terms.yaml.conflict-0a']"), files),
    ];
    for (index, (invalid, named)) in invalid.iter().enumerate() {
        std::fs::write(&path, invalid).unwrap();
        let output = call(&path, None, "config");
        assert_eq!(output.status.code(), Some(2), "case {index}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(named), "case {index}: {stderr}");
    }
    std::fs::write(
        &path,
        format!(
            "{base}skills = [{:?}, {:?}]\nfiles = ['terms.yaml', 'b_2-x.json']",
            skill("a/one"),
            skill("b/two")
        ),
    )
    .unwrap();
    let accepted = call(&path, None, "config");
    assert!(accepted.status.success(), "{accepted:?}");
}

#[test]
fn sealed_all_resolves_every_registry_entry_and_refuses_missing_clearance() {
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dcf-all").unwrap();
    let path = scratch.join("oneharness.toml");
    let mut text = format!("domain = 'synthetic'\n[domains.synthetic]\nroot = {:?}\nkey = {{file = {:?}}}\nbilling = 'subscription'\n",
                           scratch.join("private").to_string_lossy(),scratch.join("key").to_string_lossy());
    for harness in oneharness_core::domain::harness::all() {
        text.push_str(&format!("[harness.{}.variant.cleared]\nbilling = 'subscription'\ncleared_domains = ['synthetic']\n",harness.id));
    }
    std::fs::write(&path, &text).unwrap();
    let parsed = oneharness_core::domain::config::parse(&text).unwrap();
    oneharness_core::io::confidentiality::Domain::from_config(&parsed)
        .unwrap()
        .unwrap()
        .init()
        .unwrap();
    // A print-command selection still resolves the real CLI override before any spawn.
    let invoke = || {
        sealed(&path, &[])
            .args(["run", "--config"])
            .arg(&path)
            .args([
                "--all",
                "--print-command",
                "--prompt",
                "synthetic-all",
                "--format",
                "json",
            ])
            .env_remove("ONEHARNESS_NO_CONFIG")
            .env_remove("ONEHARNESS_DOMAIN")
            .output()
            .unwrap()
    };
    let output = invoke();
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report["results"].as_array().unwrap().len(),
        oneharness_core::domain::harness::all().len()
    );
    for result in report["results"].as_array().unwrap() {
        assert!(result["harness_id"].as_str().unwrap().ends_with(":cleared"));
    }
    std::fs::write(
        &path,
        text.replacen("cleared_domains = ['synthetic']", "cleared_domains = []", 1),
    )
    .unwrap();
    assert_eq!(invoke().status.code(), Some(2));
}
