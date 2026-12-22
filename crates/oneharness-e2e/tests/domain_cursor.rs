//! Cursor in a confidentiality domain, driven through the real binary and the
//! subprocess responder: a chain passes over a Cursor the domain does not
//! switch on, and one `harness_billing` switches on is gated by its login and
//! then passed over naming the sealed guarantee it cannot meet — each before
//! any Cursor process starts or the prompt leaves.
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

/// The `initialize` account a sealed `api-key` Claude Code run accepts.
const VERIFIED_ACCOUNT: &str =
    r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#;

/// The prompt every journey sends; no Cursor process may ever receive it.
const PROMPT: &str = "cursor-domain-prompt-canary";

// llmlint: ignore-block[e2e_not_mocked] These journeys drive the real built `oneharness` over a real domain and live area; the deterministic gate cannot run the paid, authenticated CLIs, so only the harness subprocess is the repository's mock harness, at each variant's `bin` seam; the built `oneharness`, its config, domain, key and every file are real. Every Cursor outcome here is settled before any Cursor process starts, which the untouched `MOCK_ARGV_FILE` shows; `skill_isolation/cursor.rs` drives the real `cursor-agent` against a local scripted service.
/// A domain config whose chain is `chain` and whose declaration carries
/// `declaration` (extra TOML lines), with a Cursor variant `cursor:sub`
/// cleared for it billing `subscription`, a plain Cursor (`[harness.cursor]`
/// pointed at the responder) and a verified Claude Code twin
/// `claude-code:later` behind it.
fn config(dir: &Path, chain: &str, declaration: &str, cursor_bin: &Path) -> PathBuf {
    config_billing(dir, chain, declaration, cursor_bin, "subscription")
}

/// [`config`] with the Cursor variant billing `cursor_billing`.
fn config_billing(
    dir: &Path,
    chain: &str,
    declaration: &str,
    cursor_bin: &Path,
    cursor_billing: &str,
) -> PathBuf {
    let path = dir.join("oneharness.toml");
    let mock = bin("oneharness-mock-harness");
    std::fs::write(
        &path,
        format!(
            r#"
domain = "synthetic"
harnesses = [{chain}]
[domains.synthetic]
root = '{root}'
billing = "api-key"
key = {{ file = '{key}' }}
{declaration}
[harness.cursor]
bin = '{cursor}'
env = {{ MOCK_ARGV_FILE = '{cursor_spawned}' }}
[harness.cursor.variant.sub]
bin = '{cursor}'
billing = "{cursor_billing}"
cleared_domains = ["synthetic"]
env = {{ MOCK_ARGV_FILE = '{cursor_spawned}' }}
[harness.claude-code.variant.later]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["synthetic"]
env = {{ MOCK_ARGV_FILE = '{later}' }}
[env]
LLVM_PROFILE_FILE = '{profile}'
"#,
            root = dir.join("domain").display(),
            key = dir.join("key").display(),
            cursor = cursor_bin.display(),
            cursor_spawned = dir.join("cursor-spawned").display(),
            mock = mock.display(),
            later = dir.join("later-spawned").display(),
            profile = dir.join("cursor-mock-%p.profraw").display(),
        ),
    )
    .unwrap();
    std::fs::write(dir.join("key"), [7u8; 32]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join("key"), std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    path
}

const SWITCHED_ON: &str = "[domains.synthetic.harness_billing]\ncursor = \"subscription\"";

/// Cursor switched on billing an API key.
const SWITCHED_ON_API_KEY: &str = "[domains.synthetic.harness_billing]\ncursor = \"api-key\"";

/// A person's own Cursor login, invented for the journey, under the `HOME`
/// and `XDG_CONFIG_HOME` the run inherits: it must stay byte-identical.
const PERSON_LOGIN: &str =
    r#"{"accessToken":"person-synthetic","refreshToken":"person-synthetic"}"#;

/// `oneharness run` sealed in a live area of `synthetic`, `prelude` run in
/// its `work` directory first.
fn sealed_run(dir: &Path, config: &Path, prelude: &str, envs: &[(&str, &str)]) -> Output {
    let home = dir.join("home");
    let person = home.join(".config/cursor/auth.json");
    std::fs::create_dir_all(person.parent().unwrap()).unwrap();
    std::fs::write(&person, PERSON_LOGIN).unwrap();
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
        .args(["run", "--config"])
        .arg(config)
        .args(["--prompt", PROMPT, "--format", "json", "--timeout", "5"])
        .env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION)
        .env_remove("ONEHARNESS_NO_CONFIG")
        .env_remove("ONEHARNESS_DOMAIN")
        .env_remove("CURSOR_API_KEY")
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("ONEHARNESS_HISTORY_DIR", dir.join("history"))
        .env("ANTHROPIC_API_KEY", "synthetic-key")
        .env("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT)
        .env("MOCK_STDOUT", r#"{"type":"result","result":"later-reply"}"#);
    for (name, value) in envs {
        command.env(name, value);
    }
    let output = command.output().unwrap();
    assert_eq!(
        std::fs::read_to_string(&person).unwrap(),
        PERSON_LOGIN,
        "the person's own Cursor login changed"
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains(PROMPT),
        "{output:?}"
    );
    assert!(
        !dir.join("cursor-spawned").exists(),
        "a Cursor process started"
    );
    output
}

fn report_of(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"))
}

/// Plant a stored login in the sealed Cursor variant's own configuration.
fn stored_login(login: &str) -> String {
    format!(
        "mkdir -p \"$_ONEHARNESS_DOMAIN_LIVE/harness/cursor-sub/cursor\" && printf '%s' '{login}' > \"$_ONEHARNESS_DOMAIN_LIVE/harness/cursor-sub/cursor/auth.json\" &&"
    )
}

/// A declared stored login, then the directory `name` under `parent` (a path
/// below the live area) moved aside and replaced by a link to where it went,
/// so the login is still reachable through the link. `MSYS` makes Git Bash
/// link rather than copy, and `-L` refuses the case unless a real link stands.
fn linked_component(parent: &str, name: &str) -> String {
    format!(
        "{} cd \"$_ONEHARNESS_DOMAIN_LIVE{parent}\" && mv {name} {name}.real && MSYS=winsymlinks:nativestrict ln -s {name}.real {name} && {{ [ -L {name} ] || {{ echo '{name} is not a link' >&2; exit 97; }}; }} && cd - >/dev/null &&",
        stored_login(r#"{"accessToken":"t","refreshToken":"r"}"#)
    )
}

/// The Cursor result passed over, the chain going on to the Claude Code twin.
fn assert_passed_over(output: &Output, source: &str, label: &str) {
    let report = report_of(output);
    let label = format!(
        "{label}: {report} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{label}");
    let results = report["results"].as_array().expect(&label);
    assert_eq!(results.len(), 2, "{label}");
    assert_eq!(results[0]["harness"], "cursor", "{label}");
    assert_eq!(results[0]["status"], "skipped", "{label}");
    assert_eq!(results[0]["failure_kind"], "unsupported_input", "{label}");
    assert_eq!(results[0]["failure_kind_source"], source, "{label}");
    assert_eq!(results[1]["harness"], "claude-code", "{label}");
    assert_eq!(results[1]["status"], "ok", "{label}");
    assert_eq!(report["fallback"]["ran"], "claude-code:later", "{label}");
}

#[test]
fn a_domain_that_does_not_switch_cursor_on_passes_it_over_and_says_so() {
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "cur-off").unwrap();
    let mock = bin("oneharness-mock-harness");
    let path = config(&scratch, r#""cursor", "claude-code:later""#, "", &mock);
    let output = sealed_run(&scratch, &path, "", &[]);
    assert_passed_over(&output, "domain:not-switched-on", "not switched on");
    assert!(scratch.join("later-spawned").exists());

    // Cleared for the domain, it is passed over all the same.
    let cleared = ScratchDir::under(&oneharness_e2e::short_temp_root(), "cur-clr").unwrap();
    let path = config(&cleared, r#""cursor:sub", "claude-code:later""#, "", &mock);
    let output = sealed_run(&cleared, &path, "", &[]);
    assert_passed_over(
        &output,
        "domain:not-switched-on",
        "cleared, not switched on",
    );

    // Alone in the chain it is refused, as before, naming the entry.
    let alone = ScratchDir::under(&oneharness_e2e::short_temp_root(), "cur-alone").unwrap();
    let path = config(&alone, r#""cursor""#, "", &mock);
    let output = sealed_run(&alone, &path, "", &[]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("no unique cleared billing twin for: cursor"),
        "{stderr}"
    );
}

#[test]
fn a_switched_on_cursor_falls_through_when_absent_or_logged_out_and_stops_on_another_login() {
    let mock = bin("oneharness-mock-harness");
    let chain = r#""cursor:sub", "claude-code:later""#;

    // Not installed: skipped, and the chain goes on.
    let absent = ScratchDir::under(&oneharness_e2e::short_temp_root(), "cur-abs").unwrap();
    let path = config(&absent, chain, SWITCHED_ON, &absent.join("no-such-cursor"));
    let output = sealed_run(&absent, &path, "", &[]);
    let report = report_of(&output);
    assert!(output.status.success(), "{report}");
    assert_eq!(report["results"][0]["status"], "skipped", "{report}");
    assert_eq!(report["results"][0]["available"], false, "{report}");
    assert_eq!(report["fallback"]["ran"], "claude-code:later", "{report}");

    // No login in its own configuration (the person's own does not count),
    // or a stored one whose every credential is empty or null: `auth`, and
    // the chain goes on.
    for (label, prelude) in [
        ("none stored", String::new()),
        (
            "empty",
            stored_login(r#"{"accessToken":"","refreshToken":null,"apiKey":""}"#),
        ),
    ] {
        let out = ScratchDir::under(&oneharness_e2e::short_temp_root(), "cur-out").unwrap();
        let path = config(&out, chain, SWITCHED_ON, &mock);
        let output = sealed_run(&out, &path, &prelude, &[]);
        let report = report_of(&output);
        assert!(output.status.success(), "{label}: {report}");
        assert_eq!(
            report["results"][0]["failure_kind"], "auth",
            "{label}: {report}"
        );
        assert_eq!(
            report["results"][0]["failure_kind_source"], "domain:cursor-login",
            "{label}: {report}"
        );
        assert_eq!(
            report["fallback"]["ran"], "claude-code:later",
            "{label}: {report}"
        );
    }

    // A login that is present but not the declared subscription — a stored
    // key's, a key the run would pass, or both kinds at once — ends `billing`
    // before any prompt, and the twin behind it is never reached.
    for (label, prelude, envs, billing) in [
        (
            "stored key",
            stored_login(r#"{"accessToken":"t","apiKey":"synthetic-cursor-key"}"#),
            vec![],
        ),
        (
            "passed key",
            String::new(),
            vec![("CURSOR_API_KEY", "synthetic-cursor-key")],
        ),
        (
            "both",
            stored_login(r#"{"accessToken":"t","refreshToken":"r"}"#),
            vec![("CURSOR_API_KEY", "synthetic-cursor-key")],
        ),
        // A login whose kind cannot be proven is never read as no login.
        ("not json", stored_login("not-json"), vec![]),
        ("not an object", stored_login(r#""a-token""#), vec![]),
        ("mistyped field", stored_login(r#"{"apiKey":7}"#), vec![]),
        (
            "mistyped token",
            stored_login(r#"{"accessToken":"t","refreshToken":["r"]}"#),
            vec![],
        ),
        // A login holding only fields this version does not know — as if
        // Cursor renamed its own — is never read as no login.
        (
            "unknown fields",
            stored_login(r#"{"sessionToken":"synthetic-session"}"#),
            vec![],
        ),
        // Git Bash's `ln -s` copies unless `MSYS` asks for a native link, and
        // a copy is an ordinary valid login; `nativestrict` fails rather than
        // copy (Windows runners hold the symbolic-link privilege), and `-L`
        // refuses the case unless a real link stands there.
        (
            "a link",
            format!(
                "{} cd \"$_ONEHARNESS_DOMAIN_LIVE/harness/cursor-sub/cursor\" && mv auth.json target.json && MSYS=winsymlinks:nativestrict ln -s target.json auth.json && {{ [ -L auth.json ] || {{ echo 'auth.json is not a link' >&2; exit 97; }}; }} && cd - >/dev/null &&",
                stored_login(r#"{"accessToken":"t","refreshToken":"r"}"#)
            ),
            vec![],
        ),
        (
            "a directory",
            "mkdir -p \"$_ONEHARNESS_DOMAIN_LIVE/harness/cursor-sub/cursor/auth.json\" &&"
                .to_string(),
            vec![],
        ),
        // A link, or a file, at any directory between the live area and the
        // login is refused before anything is read, even where the login it
        // leads to is the declared one.
        ("a linked harness directory", linked_component("", "harness"), vec![]),
        (
            "a linked variant directory",
            linked_component("/harness", "cursor-sub"),
            vec![],
        ),
        (
            "a linked configuration directory",
            linked_component("/harness/cursor-sub", "cursor"),
            vec![],
        ),
        (
            "a file at the configuration directory",
            "mkdir -p \"$_ONEHARNESS_DOMAIN_LIVE/harness/cursor-sub\" && : > \"$_ONEHARNESS_DOMAIN_LIVE/harness/cursor-sub/cursor\" &&"
                .to_string(),
            vec![],
        ),
        // An empty key is a key source that cannot be used, never no key.
        ("empty key", String::new(), vec![("CURSOR_API_KEY", "")]),
        (
            "key spanning lines",
            String::new(),
            vec![("CURSOR_API_KEY", "synthetic\ncursor-key")],
        ),
    ]
    .into_iter()
    .map(|(label, prelude, envs)| (label, prelude, envs, "subscription"))
    // A domain billing Cursor an API key, whose own configuration holds a
    // subscription's tokens alone.
    .chain([(
        "tokens where a key is declared",
        stored_login(r#"{"accessToken":"t","refreshToken":"r"}"#),
        vec![],
        "api-key",
    )]) {
        let other = ScratchDir::under(&oneharness_e2e::short_temp_root(), "cur-oth").unwrap();
        let path = match billing {
            "api-key" => config_billing(&other, chain, SWITCHED_ON_API_KEY, &mock, "api-key"),
            _ => config(&other, chain, SWITCHED_ON, &mock),
        };
        let output = sealed_run(&other, &path, &prelude, &envs);
        let report = report_of(&output);
        let label = format!("{label}: {report}");
        assert!(!output.status.success(), "{label}");
        assert_eq!(report["results"].as_array().unwrap().len(), 1, "{label}");
        assert_eq!(report["results"][0]["failure_kind"], "billing", "{label}");
        assert!(!other.join("later-spawned").exists(), "{label}");
    }
}

#[test]
fn a_switched_on_cursor_on_its_declared_login_is_passed_over_naming_the_unmet_guarantee() {
    let mock = bin("oneharness-mock-harness");
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "cur-on").unwrap();
    let path = config(
        &scratch,
        r#""cursor:sub", "claude-code:later""#,
        SWITCHED_ON,
        &mock,
    );
    let login = r#"{"accessToken":"t","refreshToken":"r"}"#;
    let output = sealed_run(&scratch, &path, &stored_login(login), &[]);
    assert_passed_over(&output, "domain:unmet:web-tools-off", "declared login");
    assert!(scratch.join("later-spawned").exists());

    // A domain billing Cursor an API key: the key the run would pass, or one
    // stored in its own configuration, is the declared login.
    for (label, prelude, envs) in [
        (
            "passed key",
            String::new(),
            vec![("CURSOR_API_KEY", "synthetic-cursor-key")],
        ),
        (
            "stored key",
            stored_login(r#"{"apiKey":"synthetic-cursor-key"}"#),
            vec![],
        ),
    ] {
        let keyed = ScratchDir::under(&oneharness_e2e::short_temp_root(), "cur-key").unwrap();
        let path = config_billing(
            &keyed,
            r#""cursor:sub", "claude-code:later""#,
            SWITCHED_ON_API_KEY,
            &mock,
            "api-key",
        );
        let output = sealed_run(&keyed, &path, &prelude, &envs);
        assert_passed_over(&output, "domain:unmet:web-tools-off", label);
        assert!(keyed.join("later-spawned").exists(), "{label}");
    }
}
// llmlint: ignore-end[e2e_not_mocked]
