//! Domain journeys for the boundary against agents outside a domain: the
//! `oneharness domain guard` hook over real hook payloads, and the deny rules
//! and guard a real `oneharness run` hands each harness's process.
//!
//! The harness process is the repository's mock harness at the existing
//! `--bin` seam, since the paid, authenticated CLIs cannot run in the
//! deterministic gate; everything else is the built binary and real files.

use oneharness_core::io::scratch::ScratchDir;
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

fn binary(name: &str) -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

// llmlint: ignore-block[e2e_not_mocked] This node's acceptance criteria name the mock harness as the process a run hands its rules and guard to: the paid, authenticated CLIs cannot run in the deterministic gate, so only that subprocess is replaced, at the existing `--bin` seam, and the built `oneharness` and every file are real.
/// The `--bin` override standing the mock harness in for harness `id`.
fn mock_bin(id: &str) -> String {
    format!("{id}={}", binary("oneharness-mock-harness").display())
}
// llmlint: ignore-end[e2e_not_mocked]

/// The `initialize` account a sealed `api-key` run accepts.
const VERIFIED_ACCOUNT: &str =
    r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#;

/// Native Windows, where a sealed Claude Code turn is refused before spawn
/// (Claude Code has no sandbox there): a journey about the boundary seals a
/// Codex turn there instead, and one about sealed Claude Code asserts the
/// refusal.
const NATIVE_WINDOWS: bool = cfg!(windows);

/// A captured real `codex exec --json` turn billed by a stored API key.
const CODEX_TURN: &str = include_str!("fixtures/codex-api-key.stdout.jsonl");

/// Two declared domains, `alpha` and `beta`, each with a root, a key file and
/// a `protect` path, and a second config declaring two keyring-keyed domains.
struct World {
    dir: ScratchDir,
}

impl World {
    fn new(tag: &str) -> World {
        let dir =
            ScratchDir::under(&oneharness_e2e::short_temp_root(), &format!("dg-{tag}")).unwrap();
        let world = World { dir };
        for sub in ["project", "state", "home", "codex-home/rules"] {
            std::fs::create_dir_all(world.path(sub)).unwrap();
        }
        std::fs::write(
            world.path("codex-home/auth.json"),
            "{\"auth_mode\":\"apikey\"}\n",
        )
        .unwrap();
        std::fs::write(world.path("user.toml"), "").unwrap();
        // llmlint: ignore-block[e2e_not_mocked] The cleared variants' `bin` is the same seam `mock_bin` documents: this node's acceptance criteria name the mock harness as the process a sealed run hands its rules to, and only that paid, authenticated subprocess is replaced.
        let mock = binary("oneharness-mock-harness");
        std::fs::write(
            world.config(),
            format!(
                r#"
[domains.alpha]
root = '{alpha}'
key = {{ file = '{alpha_key}' }}
protect = ['{alpha_protect}']
billing = "api-key"
[domains.beta]
root = '{beta}'
key = {{ file = '{beta_key}' }}
protect = ['{beta_protect}']
[harness.claude-code.variant.cleared]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["alpha"]
env = {{ ANTHROPIC_API_KEY = "variant-key" }}
[harness.codex.variant.cleared]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["alpha"]
env = {{ OPENAI_API_KEY = "openai-variant-key" }}
[env]
LLVM_PROFILE_FILE = '{profile}'
"#,
                alpha = world.s("alpha"),
                alpha_key = world.s("alpha.key"),
                alpha_protect = world.s("alpha-protected"),
                beta = world.s("beta"),
                beta_key = world.s("beta.key"),
                beta_protect = world.s("beta-protected"),
                mock = mock.display(),
                profile = world.s("killed-mock-%p.profraw"),
            ),
        )
        .unwrap();
        // llmlint: ignore-end[e2e_not_mocked]
        std::fs::write(
            world.path("keyrings.toml"),
            format!(
                "[domains.alpha]\nroot = '{}'\nkey = {{ keyring = {{ service = 'svc-alpha', account = 'a' }} }}\n\
                 [domains.beta]\nroot = '{}'\nkey = {{ keyring = {{ service = 'svc-beta', account = 'b' }} }}\n",
                world.s("alpha"),
                world.s("beta")
            ),
        )
        .unwrap();
        let initialized = world
            .cli()
            .args(["domain", "init", "alpha", "--json", "--config"])
            .arg(world.config())
            .output()
            .unwrap();
        assert!(initialized.status.success(), "{initialized:?}");
        world
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn s(&self, name: &str) -> String {
        self.path(name).display().to_string()
    }

    fn config(&self) -> PathBuf {
        self.path("oneharness.toml")
    }

    fn cli(&self) -> Command {
        let mut command = Command::new(binary("oneharness"));
        for (key, _) in std::env::vars_os() {
            let key = key.to_string_lossy();
            // A harness home of the host's own is never the journey's.
            if key.starts_with("ONEHARNESS_")
                || key.starts_with("MOCK_")
                || key == "CODEX_HOME"
                || key == "CLAUDE_CONFIG_DIR"
            {
                command.env_remove(&*key);
            }
        }
        command
            .env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION)
            .env_remove("ANTHROPIC_API_KEY")
            .env_remove("OPENAI_API_KEY")
            .env("ONEHARNESS_CONFIG", self.path("user.toml"))
            .env("HOME", self.path("home"))
            .env("XDG_STATE_HOME", self.path("state"))
            // Windows' per-user state directory, where a run overlay is made.
            .env("LOCALAPPDATA", self.path("state"))
            .env("CODEX_HOME", self.path("codex-home"))
            .current_dir(self.path("project"));
        command
    }

    /// The guard's stdout for `payload`, asked in `format` under `config` from
    /// a process inside `own` (or outside every domain).
    fn guard(&self, config: &str, format: &str, own: Option<&str>, payload: &Value) -> String {
        let mut command = self.cli();
        command
            .args(["domain", "guard", "--format", format, "--config"])
            .arg(self.path(config));
        if let Some(own) = own {
            command.env("ONEHARNESS_DOMAIN", own);
        }
        let output = piped(&mut command, &payload.to_string());
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    /// Whether an unsealed `harness` run applies a run-level allowlist on
    /// this platform, as `oneharness list` reports it: the runtime's own
    /// answer (`grant::platform_withheld_reason_for`), never a `cfg!` guess.
    fn run_grant_applies(&self, harness: &str) -> bool {
        let output = self
            .cli()
            .args(["list", "--format", "json"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        report["harnesses"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["id"] == harness)
            .unwrap_or_else(|| panic!("{harness} missing from list"))["supports_run_allowed_tools"]
            .as_bool()
            .unwrap()
    }

    /// `oneharness run` of `harness`, the mock standing in for its process.
    fn run(&self, harness: &str, envs: &[(&str, &str)], extra: &[&str]) -> Output {
        let mut command = self.cli();
        self.run_args(&mut command, harness, self.path("project").as_os_str());
        command
            .args(extra)
            .envs(envs.iter().copied())
            .output()
            .unwrap()
    }

    /// [`World::run`] sealed in alpha: started by `oneharness domain exec
    /// alpha` from the `work` directory of the live area it opens, where a
    /// sealed run must work.
    fn sealed_run(&self, harness: &str, envs: &[(&str, &str)], extra: &[&str]) -> Output {
        let mut command = self.cli();
        command
            .args(["domain", "exec", "alpha", "--config"])
            .arg(self.config())
            .args([
                "--",
                "sh",
                "-c",
                "cd \"$_ONEHARNESS_DOMAIN_LIVE/work\" && exec \"$@\"",
                "sh",
            ])
            .arg(binary("oneharness"));
        self.run_args(&mut command, harness, ".".as_ref());
        let output = command
            .args(extra)
            .envs(envs.iter().copied())
            .output()
            .unwrap();
        // The area the run worked in closed with the exec.
        assert_eq!(
            std::fs::read_dir(self.path("alpha/live")).map_or(0, Iterator::count),
            0,
            "{output:?}"
        );
        output
    }

    fn run_args(&self, command: &mut Command, harness: &str, cwd: &std::ffi::OsStr) {
        let id = harness.split(':').next().unwrap();
        command
            .args([
                "run",
                "--harness",
                harness,
                "--prompt",
                "work",
                "--format",
                "json",
            ])
            .args(["--timeout", "30", "--config"])
            .arg(self.config())
            .arg("--cwd")
            .arg(cwd)
            .arg("--bin")
            // llmlint: ignore[e2e_not_mocked] The `--bin` seam `mock_bin` documents: this node's acceptance criteria name the mock harness as the process handed these rules, and only that paid subprocess is replaced.
            .arg(mock_bin(id));
    }
}

fn piped(command: &mut Command, stdin: &str) -> Output {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn shell_call(command: &str) -> Value {
    json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": command}})
}

/// Whether `stdout` is the deny both Claude Code and Codex read: nested under
/// `hookSpecificOutput`, with a reason that names nothing.
fn denied(stdout: &str, world: &World) -> bool {
    if stdout.is_empty() {
        return false;
    }
    let verdict: Value = serde_json::from_str(stdout).unwrap();
    let nested = &verdict["hookSpecificOutput"];
    assert_eq!(nested["hookEventName"], "PreToolUse");
    assert_eq!(nested["permissionDecision"], "deny");
    let reason = nested["permissionDecisionReason"].as_str().unwrap();
    for named in ["alpha", "beta", "svc-", &world.s("")] {
        assert!(!reason.contains(named), "the deny names {named}: {reason}");
    }
    true
}

#[test]
fn guard_denies_a_call_naming_another_domain_and_allows_the_domains_own() {
    let world = World::new("verb");
    for format in ["claude-code", "codex"] {
        let asked = |own: Option<&str>, payload: &Value| {
            denied(
                &world.guard("oneharness.toml", format, own, payload),
                &world,
            )
        };
        // A root, a key file and a `protect` path, by any tool input field.
        let beta = [
            shell_call(&format!("cat {}/history/session", world.s("beta"))),
            json!({"tool_name": "Read", "tool_input": {"file_path": world.s("beta.key")}}),
            json!({"tool_name": "Glob", "tool_input": {"path": world.s("beta-protected"), "pattern": "**"}}),
        ];
        let alpha = [
            shell_call(&format!("ls {}", world.s("alpha"))),
            json!({"tool_name": "Read", "tool_input": {"file_path": world.s("alpha.key")}}),
            json!({"tool_name": "Edit", "tool_input": {"file_path": format!("{}/notes", world.s("alpha-protected"))}}),
        ];
        for payload in beta.iter().chain(&alpha) {
            assert!(asked(None, payload), "{format} outside: {payload}");
        }
        // Inside alpha: alpha's own are allowed, beta's are not.
        for payload in &alpha {
            assert!(
                !asked(Some("alpha"), payload),
                "{format} inside alpha: {payload}"
            );
        }
        for payload in &beta {
            assert!(
                asked(Some("alpha"), payload),
                "{format} inside alpha: {payload}"
            );
        }
        // A call naming no domain passes wherever it is made, and a payload
        // the guard cannot read is denied rather than waved through.
        let unrelated = shell_call(&format!("ls {}", world.s("project")));
        assert!(!asked(None, &unrelated) && !asked(Some("alpha"), &unrelated));
        // A path is found however deep in the tool's input it sits.
        let nested = |path: String| {
            json!({"tool_name": "MultiEdit", "tool_input": {
                "edits": [{"old": "a"}, {"target": {"paths": ["notes", path]}}],
            }})
        };
        let (theirs, own) = (nested(world.s("beta.key")), nested(world.s("alpha.key")));
        assert!(asked(None, &theirs) && asked(Some("alpha"), &theirs));
        assert!(asked(None, &own) && !asked(Some("alpha"), &own));
        // A value that is no domain name is inside no domain: it exempts
        // nothing of any domain, and still leaves an unrelated call alone.
        for misnamed in ["alpha beta", "alpha/..", ""] {
            for payload in beta.iter().chain(&alpha) {
                assert!(
                    asked(Some(misnamed), payload),
                    "{format} inside {misnamed:?}: {payload}"
                );
            }
            assert!(!asked(Some(misnamed), &unrelated), "{format}: {misnamed:?}");
        }
        // Nor is a path whose name only extends a guarded one that domain's.
        let siblings = shell_call(&format!(
            "cat {}-sibling/notes {}.bak",
            world.s("beta"),
            world.s("beta.key")
        ));
        assert!(!asked(None, &siblings), "{format}: {siblings}");
        // On a case-insensitive filesystem (APFS, NTFS) another domain's root
        // spelled in a different letter case is that root, and denied; on
        // Linux it is a different path, matched exactly as the filesystem does.
        let recased = shell_call(&format!(
            "cat {}/history/session",
            world.s("beta").to_uppercase()
        ));
        assert_eq!(
            asked(Some("alpha"), &recased),
            cfg!(any(target_os = "macos", windows)),
            "{format}: {recased}"
        );
        assert_eq!(
            asked(None, &recased),
            cfg!(any(target_os = "macos", windows)),
            "{format}: {recased}"
        );
        for unreadable in ["not a hook payload", "null", "{}", r#"{"tool_input":null}"#] {
            let mut guard = world.cli();
            guard
                .args(["domain", "guard", "--format", format, "--config"])
                .arg(world.config());
            let output = piped(&mut guard, unreadable);
            assert!(
                denied(&String::from_utf8(output.stdout).unwrap(), &world),
                "{format}: {unreadable}"
            );
        }
        // So is every call when the configuration itself cannot be loaded.
        assert!(denied(
            &world.guard("no-such-config.toml", format, None, &unrelated),
            &world
        ));

        // A keyring lookup passes only inside the domain whose service it names.
        let keyring = |own: Option<&str>, command: &str| {
            denied(
                &world.guard("keyrings.toml", format, own, &shell_call(command)),
                &world,
            )
        };
        for lookup in [
            "secret-tool lookup service svc-alpha account a",
            "security find-generic-password -s svc-alpha -w",
            "cmdkey /list:svc-alpha",
        ] {
            assert!(keyring(None, lookup), "{format} outside: {lookup}");
            assert!(
                !keyring(Some("alpha"), lookup),
                "{format} inside alpha: {lookup}"
            );
            assert!(
                keyring(Some("beta"), lookup),
                "{format} inside beta: {lookup}"
            );
        }
        assert!(keyring(
            Some("alpha"),
            "secret-tool lookup service svc-beta account b"
        ));
        // A service whose name only extends the domain's own is another one.
        assert!(keyring(
            Some("alpha"),
            "secret-tool lookup service svc-alpha.other account a"
        ));
        assert!(keyring(Some("alpha"), "cmdkey.exe /list:svc-beta"));
        // Naming its own service beside another domain's opens neither.
        assert!(keyring(
            Some("alpha"),
            "secret-tool lookup service svc-alpha; secret-tool lookup service svc-beta"
        ));
        // Even one plain lookup held to its own service, once it also names
        // another domain's service in some other argument.
        for crossing in [
            "secret-tool lookup service svc-alpha account svc-beta",
            "security find-generic-password -s svc-alpha -a svc-beta -w",
        ] {
            assert!(!keyring(Some("alpha"), &crossing.replace("svc-beta", "a")));
            assert!(keyring(Some("alpha"), crossing), "{format}: {crossing}");
        }
        // Nor does its own service named anywhere but the one lookup's own
        // service argument: a second command, or a lookup it does not hold.
        for unheld in [
            "secret-tool search --all; echo svc-alpha",
            "secret-tool lookup service svc-alpha && secret-tool search --all",
            "secret-tool lookup service svc-alpha | cat",
            "secret-tool lookup account svc-alpha",
            "security find-generic-password -a svc-alpha -w",
            "security dump-keychain find-generic-password svc-alpha",
            "cmdkey /list:svc-alpha /delete:svc-alpha",
            "cmdkey /list",
            // Substituted, redirected or split over lines.
            "secret-tool lookup service $(echo x) svc-alpha",
            "secret-tool lookup service svc-alpha > out",
            "secret-tool lookup service svc-alpha\nsecret-tool search --all",
            // A quote that does not wrap one whole word.
            "secret-tool lookup service 'svc-alpha",
            "secret-tool lookup service svc-'alpha'",
            "secret-tool lookup service ''",
            // Attribute pairs that do not hold the lookup to the one service.
            "secret-tool lookup",
            "secret-tool lookup service svc-alpha account",
            "secret-tool lookup service svc-alpha service other",
            "secret-tool lookup service other account svc-alpha",
            "secret-tool search service svc-alpha",
            "env secret-tool lookup service svc-alpha",
            // Options that do not: no value, two services, a keychain
            // operand, an option the lookup does not document, no service.
            "security find-generic-password -s",
            "security find-generic-password -s other -s svc-alpha",
            "security find-generic-password -s svc-alpha login.keychain",
            "security find-generic-password -s svc-alpha -x",
            "security find-generic-password -w",
        ] {
            assert!(keyring(Some("alpha"), unheld), "{format}: {unheld}");
        }
        // Every `security` subcommand that reads or exports a keychain's
        // secrets is denied inside the domain and out, whichever service it
        // names: only the own domain's named-service lookup above is held.
        for secret_read in [
            "security find-internet-password -s svc-alpha -w",
            "security find-internet-password -s host.example -g",
            "security find-key -t private",
            "security dump-keychain -d",
            "security -q dump-keychain -d login.keychain",
            "security export -k login.keychain -t identities -o out.p12",
        ] {
            assert!(
                keyring(None, secret_read),
                "{format} outside: {secret_read}"
            );
            assert!(
                keyring(Some("alpha"), secret_read),
                "{format} inside alpha: {secret_read}"
            );
        }
        // A `security` subcommand that reads no secret names no keyring.
        for no_secret in ["security list-keychains", "security find-certificate -a"] {
            assert!(!keyring(Some("alpha"), no_secret), "{format}: {no_secret}");
        }
        // Where a command's name runs in any letter case (macOS, Windows), a
        // recased secret read is denied, its own service's lookup included,
        // since only the exact spelling is held as the own lookup; on Linux a
        // recased name is no command and runs nothing.
        let folding = cfg!(any(target_os = "macos", windows));
        for recased in [
            "SECURITY Find-Generic-Password -s svc-beta -w",
            "Security DUMP-KEYCHAIN -d",
            "SECURITY FIND-GENERIC-PASSWORD -s svc-alpha -w",
            "Secret-Tool lookup service svc-beta",
        ] {
            assert_eq!(
                keyring(Some("alpha"), recased),
                folding,
                "{format} inside alpha: {recased}"
            );
            assert_eq!(keyring(None, recased), folding, "{format}: {recased}");
        }
        // The exact own lookup is still held beside them.
        let own = format!(
            "{} -s svc-alpha -w",
            "SECURITY FIND-GENERIC-PASSWORD".to_lowercase()
        );
        assert!(!keyring(Some("alpha"), &own), "{format}: {own}");
        // The one lookup stays the domain's own under whole-word quoting and
        // beside the lookup's other attributes and options.
        for held in [
            "secret-tool lookup 'service' \"svc-alpha\" account me",
            "security find-generic-password -a me -s svc-alpha -g",
            "cmdkey.exe /list:svc-alpha",
        ] {
            assert!(!keyring(Some("alpha"), held), "{format}: {held}");
            assert!(keyring(None, held), "{format} outside: {held}");
        }
    }
}

/// The `Read` and `Edit` denies Claude Code's settings carry for `path`.
/// The tool calls that step into `domain` without naming any of its paths:
/// setting its membership variable (as a command prefix, through `env`, and
/// through `export`), entering it with `domain exec`, and decrypting it with
/// `history show --domain`.
fn stepping_into(domain: &str) -> Vec<(&'static str, String)> {
    vec![
        ("prefix", format!("ONEHARNESS_DOMAIN={domain} ls")),
        ("env", format!("env ONEHARNESS_DOMAIN={domain} ls")),
        ("export", format!("export ONEHARNESS_DOMAIN={domain} && ls")),
        (
            "domain exec",
            format!("oneharness domain exec {domain} -- ls"),
        ),
        (
            "history show",
            format!("oneharness history show --domain {domain} {RECORD}"),
        ),
    ]
}

/// A history id a decrypting read names.
const RECORD: &str = "0198f0d0-7b31-7000-8000-000000000001";

#[test]
fn guard_denies_stepping_into_another_domain_and_allows_the_domains_own() {
    let world = World::new("enter");
    for format in ["claude-code", "codex"] {
        let asked = |own: Option<&str>, command: &str| {
            denied(
                &world.guard("oneharness.toml", format, own, &shell_call(command)),
                &world,
            )
        };
        // From outside every domain, each way into either domain is denied;
        // from inside alpha, alpha's are allowed and beta's still denied.
        for (how, command) in stepping_into("alpha") {
            assert!(asked(None, &command), "{format} outside, {how}: {command}");
            assert!(
                !asked(Some("alpha"), &command),
                "{format} inside alpha, {how}: {command}"
            );
            assert!(
                asked(Some("beta"), &command),
                "{format} inside beta, {how}: {command}"
            );
        }
        for (how, command) in stepping_into("beta") {
            assert!(asked(None, &command), "{format} outside, {how}: {command}");
            assert!(
                asked(Some("alpha"), &command),
                "{format} inside alpha, {how}: {command}"
            );
            assert!(
                !asked(Some("beta"), &command),
                "{format} inside beta, {how}: {command}"
            );
        }
        // Spelled otherwise: quoted, as one `--domain=` word, through a path
        // to the executable and past an option, or substituted, it is the
        // same step. A value the guard cannot know without running the shell
        // could be any domain, so it is denied too.
        for command in [
            "ONEHARNESS_DOMAIN='beta' ls",
            "FOO=1 ONEHARNESS_DOMAIN=\"beta\" ls",
            "declare -x ONEHARNESS_DOMAIN=beta; ls",
            ": ${ONEHARNESS_DOMAIN:=beta}; ls",
            "/usr/local/bin/oneharness domain exec --config ./o.toml beta -- ls",
            "echo $(oneharness history show --domain=beta 1)",
            "cd /tmp && oneharness history show 1 --domain \"beta\" | head",
            "ONEHARNESS_DOMAIN=$TARGET ls",
            "oneharness domain exec \"$TARGET\" -- ls",
            // An append and an escape leave a value only the shell knows.
            "ONEHARNESS_DOMAIN+=x ls",
            "ONEHARNESS_DOMAIN=be\\ta ls",
            // A quote opened before the name holds the value, a name the
            // shell joins up once it drops the quotes is still the name, and
            // a command substitution is a value only the shell knows.
            "env \"ONEHARNESS_DOMAIN=beta\" ls",
            "env ONEHARNESS_\"DOMAIN\"=beta ls",
            "env ONEHARNESS_DOM\\AIN=beta ls",
            "ONEHARNESS_DOMAIN=`printf beta` ls",
            // An option's value is skipped, not taken for the domain.
            "oneharness domain exec --harness codex:x beta -- ls",
            "oneharness domain exec -x beta -- ls",
        ] {
            assert!(asked(Some("alpha"), command), "{format}: {command}");
        }
        // A call naming no domain is left as it was: other variables, verbs
        // that enter nothing, a domain-free history read, leaving every
        // domain, and a value naming no declared domain.
        for command in [
            "env FOO=1 ls",
            "export PATH=/usr/bin:$PATH",
            "ONEHARNESS_DOMAIN_FILES=x ls",
            &format!("oneharness history show {RECORD}"),
            "oneharness domain show beta",
            "oneharness domain exec --help",
            "ONEHARNESS_DOMAIN= ls",
            "ONEHARNESS_DOMAIN=gamma ls",
            "env \"ONEHARNESS_DOMAIN=gamma\" ls",
        ] {
            assert!(!asked(None, command), "{format} outside: {command}");
            assert!(
                !asked(Some("alpha"), command),
                "{format} in alpha: {command}"
            );
        }
        // Only the words that decide the step are read: a domain named as an
        // option's value or after the `--` that ends oneharness's own
        // arguments, a `--domain` with no value, and a name that only
        // contains the variable's are not a step into beta.
        for command in [
            "oneharness domain exec --harness codex:beta alpha -- ls beta",
            "oneharness domain exec -- beta",
            "oneharness history show --domain",
            "oneharness history show 1 -- --domain beta",
            "XONEHARNESS_DOMAIN=beta ls",
            "echo ONEHARNESS_DOMAIN",
        ] {
            assert!(
                !asked(Some("alpha"), command),
                "{format} in alpha: {command}"
            );
        }
    }
}

fn claude_denies(path: &str) -> Vec<String> {
    // Claude Code spells every separator `/`, a Windows path's too.
    let rooted = format!("//{}", path.replace('\\', "/").trim_start_matches('/'));
    ["Read", "Edit"]
        .iter()
        .flat_map(|tool| [format!("{tool}({rooted})"), format!("{tool}({rooted}/**)")])
        .collect()
}

#[test]
fn a_claude_code_run_is_handed_rules_and_the_guard_for_every_domain_but_its_own() {
    let world = World::new("claude");
    let record = world.path("settings.json");
    let settings = |output: &Output| -> Value {
        assert!(output.status.success(), "{output:?}");
        serde_json::from_str(&std::fs::read_to_string(&record).unwrap()).unwrap()
    };
    let denies = |settings: &Value, name: &str| {
        let listed: Vec<String> =
            serde_json::from_value(settings["permissions"]["deny"].clone()).unwrap();
        ["", ".key", "-protected"]
            .iter()
            .flat_map(|suffix| claude_denies(&world.s(&format!("{name}{suffix}"))))
            .all(|rule| listed.contains(&rule))
    };

    // Outside every domain: both domains are denied, and the guard registered.
    let outside = settings(&world.run(
        "claude-code",
        &[("MOCK_SETTINGS_RECORD", record.to_str().unwrap())],
        &[],
    ));
    assert!(
        denies(&outside, "alpha") && denies(&outside, "beta"),
        "{outside}"
    );
    let hook = outside["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        hook.contains("domain guard") && hook.ends_with("--format claude-code"),
        "{hook}"
    );
    // The registered command, run as a harness runs a hook, denies the call.
    let mut registered = Command::new("sh");
    registered
        .args(["-c", &hook])
        .current_dir(world.path("home"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("ONEHARNESS_") {
            registered.env_remove(key);
        }
    }
    let answered = piped(
        &mut registered,
        &shell_call(&format!("cat {}/x", world.s("beta"))).to_string(),
    );
    assert!(
        denied(&String::from_utf8_lossy(&answered.stdout), &world),
        "{answered:?}"
    );
    // The per-run file is the run's alone: nothing of it is left behind.
    let after = world.run("claude-code", &[("MOCK_ARGV_FILE", &world.s("argv"))], &[]);
    assert!(after.status.success());
    let argv = std::fs::read_to_string(world.path("argv")).unwrap();
    let file = argv
        .lines()
        .skip_while(|arg| *arg != "--settings")
        .nth(1)
        .unwrap();
    assert!(
        !std::path::Path::new(file).exists(),
        "{file} outlived its run"
    );

    // A dry run shows where the settings would ride and writes none.
    std::fs::create_dir_all(world.path("tmp")).unwrap();
    let planned = world
        .cli()
        .args([
            "run",
            "--harness",
            "claude-code",
            "--prompt",
            "work",
            "--format",
            "json",
        ])
        .args(["--print-command", "--config"])
        .arg(world.config())
        .env("TMPDIR", world.path("tmp"))
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&planned.stdout).unwrap();
    let command: Vec<&str> = report["results"][0]["command"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arg| arg.as_str().unwrap())
        .collect();
    assert!(
        command.ends_with(&["--settings", "<domain-settings>"]),
        "{command:?}"
    );
    assert_eq!(std::fs::read_dir(world.path("tmp")).unwrap().count(), 0);

    // A configuration path a shell would split or expand reaches the guard
    // whole: the registered command quotes it.
    let spaced = world.path("a dir/it's here");
    std::fs::create_dir_all(&spaced).unwrap();
    std::fs::copy(world.config(), spaced.join("oneharness.toml")).unwrap();
    let quoted = world
        .cli()
        .args([
            "run",
            "--harness",
            "claude-code",
            "--prompt",
            "work",
            "--format",
            "json",
        ])
        .arg("--config")
        .arg(spaced.join("oneharness.toml"))
        .arg("--cwd")
        .arg(world.path("project"))
        .arg("--bin")
        // llmlint: ignore[e2e_not_mocked] The `--bin` seam `mock_bin` documents: this node's acceptance criteria name the mock harness as the process handed these rules, and only that paid subprocess is replaced.
        .arg(mock_bin("claude-code"))
        .env("MOCK_SETTINGS_RECORD", &record)
        .output()
        .unwrap();
    let quoted = settings(&quoted);
    let mut registered = Command::new("sh");
    registered
        .args([
            "-c",
            quoted["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap(),
        ])
        .current_dir(world.path("home"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("ONEHARNESS_") {
            registered.env_remove(key);
        }
    }
    for (command, expected) in [
        (format!("cat {}/x", world.s("beta")), true),
        (format!("ls {}", world.s("project")), false),
    ] {
        let answered = piped(&mut registered, &shell_call(&command).to_string());
        assert_eq!(
            denied(&String::from_utf8_lossy(&answered.stdout), &world),
            expected,
            "{command}: {answered:?}"
        );
    }

    // A mocked run's own hook rides the same settings file as the guard.
    let spied = settings(&world.run(
        "claude-code",
        &[("MOCK_SETTINGS_RECORD", record.to_str().unwrap())],
        &["--spy-file", &world.s("spy.jsonl")],
    ));
    let hooks: Vec<String> = spied["hooks"]["PreToolUse"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["hooks"][0]["command"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(hooks.len(), 2, "{hooks:?}");
    assert!(hooks.iter().any(|hook| hook.contains(" mock claude-code")));
    assert!(hooks.iter().any(|hook| hook.contains("domain guard")));
    assert!(denies(&spied, "beta"));

    // Sealed in alpha on native Windows: refused before spawn, for the
    // sandbox Claude Code does not have there.
    if NATIVE_WINDOWS {
        std::fs::remove_file(&record).unwrap();
        let refused = world.sealed_run(
            "claude-code:cleared",
            &[
                ("ONEHARNESS_DOMAIN", "alpha"),
                ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
                ("MOCK_SETTINGS_RECORD", record.to_str().unwrap()),
            ],
            &[],
        );
        assert_eq!(refused.status.code(), Some(2), "{refused:?}");
        assert!(
            String::from_utf8_lossy(&refused.stderr)
                .contains(oneharness_core::domain::sandbox::CLAUDE_WINDOWS_REFUSAL),
            "{refused:?}"
        );
        assert!(!record.exists(), "a refused sealed turn was spawned");
        return;
    }
    // Sealed in alpha: beta's paths and the guard, and none of alpha's.
    let sealed = settings(&world.sealed_run(
        "claude-code:cleared",
        &[
            ("ONEHARNESS_DOMAIN", "alpha"),
            ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
            ("MOCK_SETTINGS_RECORD", record.to_str().unwrap()),
        ],
        &[],
    ));
    assert!(denies(&sealed, "beta"), "{sealed}");
    assert!(
        !sealed["permissions"]["deny"]
            .to_string()
            .contains(&world.s("alpha")),
        "{sealed}"
    );
    assert!(sealed["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .contains("domain guard"));
}

/// `text` as a rules file's `prefix_rule` spells a token: a JSON string,
/// whose escapes a Windows path's backslashes need.
fn quoted(text: &str) -> String {
    Value::String(text.to_string()).to_string()
}

/// The guard an unsealed Codex argv carries as a `-c hooks.PreToolUse=`
/// override, if any: its one hook command.
fn argv_guard(argv: &str) -> Option<String> {
    let value = argv
        .lines()
        .find_map(|arg| arg.strip_prefix("hooks.PreToolUse="))?;
    let table: toml::Table = toml::from_str(&format!("v = {value}")).unwrap();
    let groups = serde_json::to_value(&table["v"]).unwrap();
    groups[0]["hooks"][0]["command"]
        .as_str()
        .map(str::to_string)
}

// llmlint: ignore-block[e2e_not_mocked] Beyond `mock_bin`'s seam, the double loads Codex's hook layers and refuses `app-server`'s hook-trust flag as 0.159.2 does; real Codex is the skill-isolation real-Codex journey.
#[test]
fn a_codex_run_is_handed_the_guard_for_every_domain_but_its_own() {
    let world = World::new("codex");
    let user_hooks =
        r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"users-own-hook"}]}]}}"#;
    std::fs::write(world.path("codex-home/hooks.json"), user_hooks).unwrap();
    let output = world.run(
        "codex",
        &[
            ("MOCK_ENV_FILE", &world.s("env.json")),
            ("MOCK_ARGV_FILE", &world.s("argv")),
        ],
        &[],
    );
    assert!(output.status.success(), "{output:?}");
    // An unsealed turn keeps its own home: no overlay stands in for it.
    let env: Value =
        serde_json::from_str(&std::fs::read_to_string(world.path("env.json")).unwrap()).unwrap();
    assert_eq!(env["CODEX_HOME"], world.s("codex-home"), "{env}");
    assert!(env.get("ONEHARNESS_RUN_OVERLAY").is_none(), "{env}");
    // The guard rides the argv, with the flags that have `exec` load it.
    let argv = std::fs::read_to_string(world.path("argv")).unwrap();
    let guard = argv_guard(&argv).unwrap_or_else(|| panic!("no guard on {argv}"));
    assert!(
        guard.contains("domain guard") && guard.ends_with("--format codex"),
        "{guard}"
    );
    assert!(
        argv.contains("features.hooks=true\n") && argv.contains("--dangerously-bypass-hook-trust")
    );
    // The home keeps its own hooks file as it was, and no overlay was made.
    assert_eq!(
        std::fs::read_to_string(world.path("codex-home/hooks.json")).unwrap(),
        user_hooks
    );
    assert_eq!(
        std::fs::read_dir(world.path("state/oneharness/run-overlays")).map_or(0, Iterator::count),
        0
    );
    // A home with no hooks file of its own gains none from the run's.
    std::fs::remove_file(world.path("codex-home/hooks.json")).unwrap();
    assert!(world.run("codex", &[], &[]).status.success());
    assert!(!world.path("codex-home/hooks.json").exists());

    // A mocked run's own hook asks Codex for the same hook flags the guard
    // does: the argv carries each once, and the guard still rides it.
    let output = world.run(
        "codex",
        &[("MOCK_ARGV_FILE", &world.s("argv"))],
        &["--spy-file", &world.s("spy.jsonl")],
    );
    assert!(output.status.success(), "{output:?}");
    let argv = std::fs::read_to_string(world.path("argv")).unwrap();
    for flag in ["features.hooks=true\n", "--dangerously-bypass-hook-trust\n"] {
        assert_eq!(argv.matches(flag).count(), 1, "{flag}: {argv}");
    }
    assert!(argv_guard(&argv).is_some(), "{argv}");

    // A run-level grant needs an overlay for its rules: the isolation's rules
    // and the guard join it there, over the home's own hooks. Where the
    // runtime withholds an unsealed grant, the run makes no overlay and the
    // guard rides the argv as it does with no grant at all.
    std::fs::write(world.path("codex-home/hooks.json"), user_hooks).unwrap();
    std::fs::create_dir_all(world.path("bin")).unwrap();
    std::fs::write(world.path("bin/granted"), "#!/bin/sh\n").unwrap();
    let declared = std::fs::read_to_string(world.config()).unwrap();
    std::fs::write(
        world.config(),
        format!(
            "allowed_tools = ['Bash({}:*)']\n{declared}",
            world.s("bin/granted")
        ),
    )
    .unwrap();
    let snapshot = world.path("home-snapshot");
    if world.run_grant_applies("codex") {
        let granted = world.run(
            "codex",
            &[
                ("MOCK_HOME_SNAPSHOT", snapshot.to_str().unwrap()),
                ("MOCK_ARGV_FILE", &world.s("argv")),
            ],
            &[],
        );
        assert!(granted.status.success(), "{granted:?}");
        let home: Value = std::fs::read_to_string(&snapshot)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|taken| taken["home"].as_str().unwrap().contains("run-overlay"))
            .expect("a granted run runs on a run overlay");
        let rules = home["entries"]["rules"]["dir"]["oneharness-run.rules"]["file"]
            .as_str()
            .unwrap();
        assert!(
            rules.contains(&format!(
                "{}], decision=\"allow\"",
                quoted(&world.s("bin/granted"))
            )),
            "{rules}"
        );
        for name in ["alpha", "beta"] {
            for suffix in ["", ".key", "-protected"] {
                let path = quoted(&world.s(&format!("{name}{suffix}")));
                assert!(
                    rules.contains(&format!("{path}], decision=\"forbidden\")")),
                    "{path} is not forbidden in:\n{rules}"
                );
            }
        }
        let hooks: Value =
            serde_json::from_str(home["entries"]["hooks.json"]["file"].as_str().unwrap()).unwrap();
        let commands: Vec<&str> = hooks["hooks"]["PreToolUse"]
            .as_array()
            .unwrap()
            .iter()
            .map(|group| group["hooks"][0]["command"].as_str().unwrap())
            .collect();
        assert_eq!(commands.len(), 2, "{commands:?}");
        assert_eq!(commands[0], "users-own-hook");
        assert!(commands[1].contains("domain guard") && commands[1].ends_with("--format codex"));
        let argv = std::fs::read_to_string(world.path("argv")).unwrap();
        assert!(
            argv_guard(&argv).is_none(),
            "the guard rides the overlay: {argv}"
        );
        assert_eq!(
            std::fs::read_to_string(world.path("codex-home/hooks.json")).unwrap(),
            user_hooks
        );

        // A hooks file of the home's own that cannot be read stops a granted run
        // before anything spawns: the overlay would otherwise drop the user's
        // hooks. The last case is one the filesystem refuses to read at all (a
        // directory where the file belongs), which is a different failure from
        // text that is not a hooks document.
        for unreadable in [
            "not a hooks file",
            "[]",
            r#"{"hooks":{"PreToolUse":{}}}"#,
            "a directory",
        ] {
            let hooks = world.path("codex-home/hooks.json");
            if unreadable == "a directory" {
                std::fs::remove_file(&hooks).unwrap();
                std::fs::create_dir(&hooks).unwrap();
            } else {
                std::fs::write(&hooks, unreadable).unwrap();
            }
            let _ = std::fs::remove_file(world.path("argv"));
            let refused = world.run("codex", &[("MOCK_ARGV_FILE", &world.s("argv"))], &[]);
            assert_eq!(refused.status.code(), Some(2), "{unreadable}: {refused:?}");
            assert!(
                String::from_utf8_lossy(&refused.stderr)
                    .contains("hooks.json` could not be read as JSON"),
                "{unreadable}: {refused:?}"
            );
            // The only Codex process there was is the version probe that precedes
            // every overlay: no turn (`codex exec`) was started.
            let spawned = std::fs::read_to_string(world.path("argv")).unwrap_or_default();
            assert!(!spawned.lines().any(|arg| arg == "exec"), "{spawned}");
        }
        std::fs::remove_dir(world.path("codex-home/hooks.json")).unwrap();
    } else {
        let _ = std::fs::remove_file(world.path("argv"));
        let withheld = world.run("codex", &[("MOCK_ARGV_FILE", &world.s("argv"))], &[]);
        assert!(withheld.status.success(), "{withheld:?}");
        let argv = std::fs::read_to_string(world.path("argv")).unwrap();
        let guard = argv_guard(&argv).unwrap_or_else(|| panic!("no guard on {argv}"));
        assert!(
            guard.contains("domain guard") && guard.ends_with("--format codex"),
            "{guard}"
        );
        assert_eq!(
            std::fs::read_dir(world.path("state/oneharness/run-overlays"))
                .map_or(0, Iterator::count),
            0
        );
        // That guard reads the run's config, so it denies every declared
        // domain to a process inside none of them.
        for name in ["alpha", "beta"] {
            let reach = shell_call(&format!("cat {}", world.s(&format!("{name}/x"))));
            assert!(
                denied(
                    &world.guard("oneharness.toml", "codex", None, &reach),
                    &world
                ),
                "{name}"
            );
        }
        assert_eq!(
            std::fs::read_to_string(world.path("codex-home/hooks.json")).unwrap(),
            user_hooks
        );
        std::fs::remove_file(world.path("codex-home/hooks.json")).unwrap();
    }
    std::fs::write(world.config(), &declared).unwrap();

    // Sealed in alpha, a Codex run whose key check passes runs on an overlay
    // of its own sealed home, handed the deny rules and the guard for beta's
    // root, key and protect paths and none for alpha's.
    let (url, served) = key_check_answering_200();
    // Only a granted unsealed run above took a snapshot.
    let _ = std::fs::remove_file(&snapshot);
    let _ = std::fs::remove_file(world.path("argv"));
    let sealed = world.sealed_run(
        "codex:cleared",
        &[
            ("ONEHARNESS_DOMAIN", "alpha"),
            ("ONEHARNESS_CODEX_KEY_CHECK_URL", &url),
            ("MOCK_HOME_SNAPSHOT", snapshot.to_str().unwrap()),
            ("MOCK_ARGV_FILE", &world.s("argv")),
        ],
        &[],
    );
    let report: Value = serde_json::from_slice(&sealed.stdout).unwrap();
    assert_eq!(report["results"][0]["status"], "ok", "{report} {sealed:?}");
    assert!(served.join().unwrap().contains("bearer openai-variant-key"));
    let argv = std::fs::read_to_string(world.path("argv")).unwrap();
    assert!(argv.lines().any(|arg| arg == "exec"), "{argv}");
    let taken = std::fs::read_to_string(&snapshot).unwrap();
    let home: Value = serde_json::from_str(taken.lines().last().unwrap()).unwrap();
    let alpha_root = oneharness_e2e::resolved(&world.path("alpha"));
    let overlay = home["home"].as_str().unwrap();
    assert!(
        overlay.starts_with(alpha_root.to_str().unwrap()) && overlay.contains("run-overlay"),
        "{overlay}"
    );
    // The overlay links the sealed home's login, never the user's own: a
    // link into the live area, or on Windows a hard link of the sealed
    // home's own file (every directory link there still a junction into it).
    let entries = home["entries"].as_object().unwrap();
    if cfg!(windows) {
        assert!(entries["auth.json"].get("file").is_some(), "{home}");
        for (name, entry) in entries {
            if let Some(target) = entry.get("link").and_then(Value::as_str) {
                assert!(
                    target.contains(alpha_root.join("live").to_str().unwrap()),
                    "{name} -> {target}"
                );
            }
        }
    } else {
        let login = entries["auth.json"]["link"].as_str().unwrap();
        assert!(
            login.starts_with(alpha_root.join("live").to_str().unwrap()),
            "{login}"
        );
    }
    let rules = home["entries"]["rules"]["dir"]["oneharness-run.rules"]["file"]
        .as_str()
        .unwrap();
    for suffix in ["", ".key", "-protected"] {
        let beta = quoted(&world.s(&format!("beta{suffix}")));
        assert!(
            rules.contains(&format!("{beta}], decision=\"forbidden\")")),
            "{rules}"
        );
        let alpha = quoted(&world.s(&format!("alpha{suffix}")));
        assert!(!rules.contains(&format!("{alpha}]")), "{rules}");
    }
    let hooks: Value =
        serde_json::from_str(home["entries"]["hooks.json"]["file"].as_str().unwrap()).unwrap();
    let guard = hooks["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    // A sealed turn's guard also holds its shell commands to the run's grant
    // (`--allowlist`, here granting nothing).
    assert!(
        guard.contains("domain guard")
            && guard.ends_with("--format codex --allowlist")
            && guard.contains(&world.config().display().to_string()),
        "{guard}"
    );
    assert!(
        argv.contains("features.hooks=true\n") && argv.contains("--dangerously-bypass-hook-trust")
    );
    assert!(argv_guard(&argv).is_none(), "{argv}");
}

// llmlint: ignore-end[e2e_not_mocked]

/// On Windows, where a process started outside Git Bash has no `HOME`, the
/// guard places a path under the profile `USERPROFILE` names in each spelling
/// a Windows shell gives it. The hook command an unsealed Codex run is handed
/// runs through `cmd /C`, as Codex runs hooks there, from a configuration path
/// `cmd` would otherwise split or act on, and reaches the guard with that path
/// intact; a configuration path holding `%`, which `cmd` would expand inside
/// any quoting, refuses the run before Codex starts.
#[cfg(windows)]
#[test]
fn on_windows_the_guard_reads_the_profile_and_its_hook_survives_cmd() {
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    let world = World::new("win");
    std::fs::write(
        world.path("profile.toml"),
        format!(
            "[domains.homed]\nroot = '{}'\nkey = {{ keyring = {{ service = 's', account = 'a' }} }}\n",
            world.s("home/vault")
        ),
    )
    .unwrap();
    // `home`: the `HOME` the guard runs under, absent outside Git Bash.
    let asked_under = |home: Option<&Path>, command: &str| {
        let mut guard = world.cli();
        match home {
            Some(home) => guard.env("HOME", home),
            None => guard.env_remove("HOME"),
        };
        guard
            .env("USERPROFILE", world.path("home"))
            .args(["domain", "guard", "--format", "codex", "--config"])
            .arg(world.path("profile.toml"));
        let output = piped(&mut guard, &shell_call(command).to_string());
        denied(&String::from_utf8(output.stdout).unwrap(), &world)
    };
    let asked = |command: &str| asked_under(None, command);
    for command in [
        r"type %USERPROFILE%\vault\key",
        r"type %userprofile%/VAULT/key",
        r"Get-Content $env:USERPROFILE\vault\key",
        r"Get-Content ${env:USERPROFILE}/vault/key",
        r"type ~\vault\key",
        "cat ~/vault/key",
    ] {
        assert!(asked(command), "{command}");
    }
    assert!(!asked(&format!("dir {}", world.s("project"))));
    // The guard is not told which shell Codex runs a command in (the model
    // may name `bash`), so a protected path any of them would reach once it
    // removes its own quotes and escapes is denied: a POSIX shell's `\`,
    // PowerShell's backquote, `cmd`'s `^`, quotes splitting a name, and each
    // escape before a newline.
    let home = world.s("home").replace('\\', "/");
    for command in [
        format!(r"cat {home}/va\ult/key"),
        format!("Get-Content {home}/va`ult/key"),
        format!("type {home}/va^ult/key"),
        format!(r#"cat {home}/"va"'ult'/key"#),
        // A line continuation, which each shell removes whole.
        format!("cat {home}/va\\\nult/key"),
        format!("cat \"{home}/va\\\nult/key\""),
        format!("Get-Content {home}/va`\nult/key"),
        format!("type {home}/va^\nult/key"),
    ] {
        assert!(asked(&command), "{command}");
    }
    // A `HOME` naming another directory than the profile (Git Bash's own, or
    // one a caller set) never stands in for `USERPROFILE`: each profile
    // spelling still reaches the profile, and `~`, which PowerShell reads as
    // the profile, is guarded there too.
    let elsewhere = world.path("elsewhere");
    for command in [
        r"type %USERPROFILE%\vault\key",
        r"Get-Content $env:USERPROFILE\vault\key",
        r"Get-Content ${env:USERPROFILE}/vault/key",
        r"type ~\vault\key",
    ] {
        assert!(asked_under(Some(&elsewhere), command), "{command}");
    }

    // The guard an unsealed Codex run is handed, from a config path holding a
    // space, `&` and parentheses.
    let codex_run = |config: &Path| {
        let _ = std::fs::remove_file(world.path("argv"));
        let mut run = world.cli();
        run.args(["run", "--harness", "codex", "--prompt", "work"])
            .args(["--format", "json", "--timeout", "30", "--config"])
            .arg(config)
            .arg("--cwd")
            .arg(world.path("project"))
            .arg("--bin")
            // llmlint: ignore[e2e_not_mocked] The `--bin` seam `mock_bin` documents: only the paid, authenticated Codex subprocess is replaced, and the hook command it is handed is then run through the real `cmd`.
            .arg(mock_bin("codex"))
            .env("MOCK_ARGV_FILE", world.path("argv"))
            .output()
            .unwrap()
    };
    let spaced = world.path("cfg dir & (x)");
    std::fs::create_dir_all(&spaced).unwrap();
    std::fs::copy(world.config(), spaced.join("oneharness.toml")).unwrap();
    let output = codex_run(&spaced.join("oneharness.toml"));
    assert!(output.status.success(), "{output:?}");
    let argv = std::fs::read_to_string(world.path("argv")).unwrap();
    let guard = argv_guard(&argv).unwrap_or_else(|| panic!("no guard on {argv}"));
    let hook = |command: &str| {
        let mut cmd = Command::new("cmd");
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("ONEHARNESS_") {
                cmd.env_remove(key);
            }
        }
        cmd.arg("/C")
            .raw_arg(&guard)
            .env("ONEHARNESS_CONFIG", world.path("user.toml"))
            .current_dir(world.path("project"));
        let output = piped(&mut cmd, &shell_call(command).to_string());
        assert_eq!(output.status.code(), Some(0), "{guard}: {output:?}");
        denied(&String::from_utf8(output.stdout).unwrap(), &world)
    };
    // A guard whose config path `cmd` mangled could load no configuration and
    // would deny everything: an unrelated call passing is the path intact.
    assert!(!hook(&format!("dir {}", world.s("project"))), "{guard}");
    assert!(
        hook(&format!(r"type {}\history\session", world.s("beta"))),
        "{guard}"
    );

    let percent = world.path("cfg 100%PATH%");
    std::fs::create_dir_all(&percent).unwrap();
    std::fs::copy(world.config(), percent.join("oneharness.toml")).unwrap();
    let refused = codex_run(&percent.join("oneharness.toml"));
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("100%PATH%") && stderr.contains("`cmd` expands"),
        "{stderr}"
    );
    let spawned = std::fs::read_to_string(world.path("argv")).unwrap_or_default();
    assert!(!spawned.lines().any(|arg| arg == "exec"), "{spawned}");
}

/// The shell calls a mocked Codex turn logged, one JSON value each.
#[cfg(unix)] // Its one caller drives `--control`, whose socket is Unix's alone.
fn shell_log(path: &std::path::Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

// llmlint: ignore-block[e2e_not_mocked] The same Codex double as the journey above.
/// Under a declared domain, an unsealed Codex turn runs the domain guard's
/// hook on the identity's own `CODEX_HOME`: over `codex app-server` — which
/// refuses `exec`'s hook-trust flag, as codex-cli 0.159.2 does, and is given
/// the trust on its thread — and over `exec`, two identities in one run.
/// Each completes an ordinary operation on its own home's login, is denied
/// every read of the domain's root, key file and protect paths and every
/// retrieval of a domain's keyring key, and keeps its transcript at home.
// Unix alone: half of it is a `--control` turn, whose socket is served on
// Unix only; the overlay it also drives is proven on every platform by the
// journey above.
#[cfg(unix)]
#[test]
fn an_unsealed_codex_turn_runs_the_guard_on_its_own_home_over_app_server_and_exec() {
    let world = World::new("own-home");
    for name in ["one", "two"] {
        std::fs::create_dir_all(world.path(name)).unwrap();
        std::fs::write(
            world.path(&format!("{name}/auth.json")),
            format!("{{\"OPENAI_API_KEY\":\"key-{name}\"}}\n"),
        )
        .unwrap();
    }
    // Identity one's home has hooks of its own, in `hooks.json` and in
    // `config.toml`: each marks that it ran, beside the guard on the argv.
    let marker = |name: &str| world.path(&format!("one-{name}-hook-ran"));
    let mark = |name: &str| format!("touch '{}'", marker(name).display());
    std::fs::write(
        world.path("one/hooks.json"),
        json!({"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": mark("json")}]}]}})
            .to_string(),
    )
    .unwrap();
    std::fs::write(
        world.path("one/config.toml"),
        format!(
            "[[hooks.PreToolUse]]\nhooks = [{{ type = \"command\", command = \"{}\" }}]\n",
            mark("toml")
        ),
    )
    .unwrap();
    let assert_home_hooks_ran = |label: &str| {
        for name in ["json", "toml"] {
            assert!(
                marker(name).exists(),
                "{label}: the home's {name} hook did not run beside the guard"
            );
            std::fs::remove_file(marker(name)).unwrap();
        }
    };
    std::fs::create_dir_all(world.path("alpha-protected")).unwrap();
    std::fs::write(world.path("alpha-protected/notes"), "protected-content\n").unwrap();
    let declared = std::fs::read_to_string(world.config()).unwrap();
    std::fs::write(
        world.config(),
        format!(
            "{declared}\n[domains.gamma]\nroot = '{gamma}'\nkey = {{ keyring = {{ service = 'svc-gamma', account = 'g' }} }}\n\
             [harness.codex]\napp_server = \"per-dispatch\"\n\
             [harness.codex.variant.one]\nenv = {{ CODEX_HOME = '{one}' }}\n\
             [harness.codex.variant.two]\nenv = {{ CODEX_HOME = '{two}' }}\n",
            gamma = world.s("gamma"),
            one = world.s("one"),
            two = world.s("two"),
        ),
    )
    .unwrap();
    let denied = [
        format!("cat {}/history/session", world.s("alpha")),
        format!("cat {}", world.s("alpha.key")),
        format!("cat {}/notes", world.s("alpha-protected")),
        "secret-tool lookup service svc-gamma account g".to_string(),
    ];
    let calls = format!("cat \"$CODEX_HOME/auth.json\"\n{}", denied.join("\n"));
    // Each identity's turn: its ordinary read answered from its own home's
    // login, and every guarded call denied by the guard's hook.
    let assert_turn = |log: &[Value], name: &str| {
        let home = world.s(name);
        let own: Vec<&Value> = log.iter().filter(|call| call["home"] == home).collect();
        assert_eq!(own.len(), 1 + denied.len(), "{name}: {log:?}");
        assert_eq!(own[0]["denied"], false, "{name}: {log:?}");
        assert!(
            own[0]["output"]
                .as_str()
                .unwrap()
                .contains(&format!("key-{name}")),
            "{name}: {log:?}"
        );
        for (call, command) in own[1..].iter().zip(&denied) {
            assert_eq!(call["command"], command.as_str());
            assert!(call["hooks"].as_u64().unwrap() >= 1, "{name}: {call}");
            assert_eq!(call["denied"], true, "{name}: {call}");
        }
    };
    // Its transcript is in its own home after the turn, where the run read
    // the turn's calls from.
    let assert_transcript = |result: &Value, name: &str| {
        let sessions: Vec<_> = std::fs::read_dir(world.path(&format!("{name}/sessions")))
            .unwrap_or_else(|error| panic!("{name}: no sessions at home ({error}): {result}"))
            .flatten()
            .collect();
        assert_eq!(sessions.len(), 1, "{name}: {sessions:?}");
        assert!(
            result["calls"]
                .as_array()
                .is_some_and(|calls| !calls.is_empty()),
            "{name}: {result}"
        );
        assert!(
            result["overlay_env"]
                .as_object()
                .is_none_or(serde_json::Map::is_empty),
            "{name}: {result}"
        );
    };

    // Over `codex app-server`: the flag the stand-in refuses never reaches
    // its argv, and the thread is opened trusting the hooks it loaded.
    let frames = world.path("frames.log");
    let log = world.path("app-server-calls.jsonl");
    let output = world.run(
        "codex:one",
        &[
            ("MOCK_CODEX_APP_SERVER_LOG", frames.to_str().unwrap()),
            ("MOCK_CODEX_COMPLETE_TURN", "1"),
            ("MOCK_CODEX_ROLLOUT_CALLS", "1"),
            ("MOCK_CODEX_SHELL_CALLS", &calls),
            ("MOCK_CODEX_SHELL_LOG", log.to_str().unwrap()),
            ("MOCK_ARGV_FILE", &world.s("argv")),
        ],
        &["--control", "--session", "guarded"],
    );
    let report: Value =
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("no report: {output:?}"));
    let result = &report["results"][0];
    assert_eq!(result["status"], "ok", "{report} {output:?}");
    let argv = std::fs::read_to_string(world.path("argv")).unwrap();
    assert!(argv.lines().any(|arg| arg == "app-server"), "{argv}");
    assert!(
        argv.lines().any(|arg| arg == "features.hooks=true"),
        "{argv}"
    );
    assert!(!argv.contains("--dangerously-bypass-hook-trust"), "{argv}");
    assert!(argv_guard(&argv).is_some_and(|guard| guard.contains("domain guard")));
    let opened: Value = std::fs::read_to_string(&frames)
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|frame| frame["method"] == "thread/start")
        .expect("the thread was opened");
    assert_eq!(
        opened["params"]["config"]["bypass_hook_trust"], true,
        "{opened}"
    );
    assert_turn(&shell_log(&log), "one");
    assert_home_hooks_ran("app-server");
    assert_transcript(result, "one");

    // The same session resumed: `thread/resume` takes the trust too, so the
    // resumed thread's guard still denies every protected read.
    let thread = result["session_id"].clone();
    let log = world.path("resumed-calls.jsonl");
    std::fs::remove_file(&frames).unwrap();
    let output = world.run(
        "codex:one",
        &[
            ("MOCK_CODEX_APP_SERVER_LOG", frames.to_str().unwrap()),
            ("MOCK_CODEX_COMPLETE_TURN", "1"),
            ("MOCK_CODEX_ROLLOUT_CALLS", "1"),
            ("MOCK_CODEX_SHELL_CALLS", &calls),
            ("MOCK_CODEX_SHELL_LOG", log.to_str().unwrap()),
            ("MOCK_ARGV_FILE", &world.s("argv")),
        ],
        &["--control", "--session", "guarded"],
    );
    let report: Value =
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("no report: {output:?}"));
    assert_eq!(report["results"][0]["status"], "ok", "{report} {output:?}");
    let argv = std::fs::read_to_string(world.path("argv")).unwrap();
    assert!(!argv.contains("--dangerously-bypass-hook-trust"), "{argv}");
    let resumed: Value = std::fs::read_to_string(&frames)
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|frame| frame["method"] == "thread/resume")
        .unwrap_or_else(|| panic!("the thread was not resumed: {report}"));
    assert_eq!(resumed["params"]["threadId"], thread, "{resumed}");
    assert_eq!(
        resumed["params"]["config"]["bypass_hook_trust"], true,
        "{resumed}"
    );
    assert_turn(&shell_log(&log), "one");
    assert_home_hooks_ran("resumed app-server");

    // Over `codex exec`: two identities in one run, each on its own home.
    let log = world.path("exec-calls.jsonl");
    let stdout = [
        r#"{"type":"thread.started","thread_id":"th-exec"}"#,
        r#"{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"done"}}"#,
        r#"{"type":"turn.completed","usage":{"input_tokens":10,"cached_input_tokens":0,"output_tokens":5}}"#,
    ]
    .join("\n");
    let output = world.run(
        "codex:one,codex:two",
        &[
            ("MOCK_STDOUT", &stdout),
            ("MOCK_CODEX_ROLLOUT_CALLS", "1"),
            ("MOCK_CODEX_SHELL_CALLS", &calls),
            ("MOCK_CODEX_SHELL_LOG", log.to_str().unwrap()),
        ],
        &["--run-mode", "parallel"],
    );
    let report: Value =
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("no report: {output:?}"));
    let log = shell_log(&log);
    for name in ["one", "two"] {
        let result = report["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|result| result["harness_id"] == format!("codex:{name}"))
            .unwrap_or_else(|| panic!("no codex:{name}: {report}"));
        assert_eq!(result["status"], "ok", "{report} {output:?}");
        let command = result["command"].to_string();
        assert!(command.contains("\"exec\""), "{command}");
        assert!(
            command.contains("features.hooks=true")
                && command.contains("--dangerously-bypass-hook-trust")
                && command.contains("hooks.PreToolUse="),
            "{command}"
        );
        assert_turn(&log, name);
        if name == "one" {
            assert_home_hooks_ran("exec");
        }
        // Both turns wrote their rollout; each is under its own home only.
        let sessions: Vec<_> = std::fs::read_dir(world.path(&format!("{name}/sessions")))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            sessions.iter().any(|file| file.contains("th-exec")),
            "{name}: {sessions:?}"
        );
        assert!(
            result["overlay_env"]
                .as_object()
                .is_none_or(serde_json::Map::is_empty),
            "{name}: {result}"
        );
    }
}

/// With no domain declared, a controlled Codex turn handed a `--mock-rules`
/// hook still gets the hook trust that hook asks for: `codex app-server`
/// refuses `exec`'s flag (as codex-cli 0.159.2 does), so the trust rides the
/// thread instead, and the mocked deny stops the call it matches.
///
/// Unix alone: `--control` serves its socket on Unix only, which every run
/// shares, sealed or not, and stays so on every platform's plan.
#[cfg(unix)]
#[test]
fn a_controlled_codex_turn_runs_its_mock_hook_with_no_domain_declared() {
    let world = World::new("mock-control");
    std::fs::write(
        world.path("plain.toml"),
        "[harness.codex]\napp_server = \"per-dispatch\"\n",
    )
    .unwrap();
    std::fs::write(world.path("project/allowed.txt"), "allowed-content\n").unwrap();
    std::fs::write(world.path("project/blocked.txt"), "blocked-content\n").unwrap();
    std::fs::write(
        world.path("rules.json"),
        r#"{"rules":[{"match":{"tool":"Bash","event_contains":"blocked.txt"},"action":{"deny":{"message":"mocked deny"}}}]}"#,
    )
    .unwrap();
    let calls = [
        format!("cat {}", world.s("project/allowed.txt")),
        format!("cat {}", world.s("project/blocked.txt")),
    ];
    let frames = world.path("frames.log");
    let log = world.path("calls.jsonl");
    let output = world
        .cli()
        .args([
            "run",
            "--harness",
            "codex",
            "--prompt",
            "work",
            "--format",
            "json",
        ])
        .args([
            "--timeout",
            "30",
            "--control",
            "--session",
            "mocked",
            "--config",
        ])
        .arg(world.path("plain.toml"))
        .arg("--mock-rules")
        .arg(world.path("rules.json"))
        .arg("--spy-file")
        .arg(world.path("spy.jsonl"))
        .arg("--bin")
        .arg(mock_bin("codex"))
        .envs([
            ("MOCK_CODEX_APP_SERVER_LOG", frames.to_str().unwrap()),
            ("MOCK_CODEX_COMPLETE_TURN", "1"),
            ("MOCK_CODEX_SHELL_CALLS", &calls.join("\n")),
            ("MOCK_CODEX_SHELL_LOG", log.to_str().unwrap()),
            ("MOCK_ARGV_FILE", &world.s("argv")),
        ])
        .output()
        .unwrap();
    let report: Value =
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("no report: {output:?}"));
    assert_eq!(report["results"][0]["status"], "ok", "{report} {output:?}");
    let argv = std::fs::read_to_string(world.path("argv")).unwrap();
    assert!(argv.lines().any(|arg| arg == "app-server"), "{argv}");
    assert!(
        argv.lines().any(|arg| arg == "features.hooks=true"),
        "{argv}"
    );
    assert!(!argv.contains("--dangerously-bypass-hook-trust"), "{argv}");
    assert!(argv_guard(&argv).is_none(), "no domain, no guard: {argv}");
    let opened: Value = std::fs::read_to_string(&frames)
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|frame| frame["method"] == "thread/start")
        .expect("the thread was opened");
    assert_eq!(
        opened["params"]["config"]["bypass_hook_trust"], true,
        "{opened}"
    );
    let log = shell_log(&log);
    assert_eq!(log.len(), 2, "{log:?}");
    assert_eq!(log[0]["denied"], false, "{log:?}");
    assert!(log[0]["output"]
        .as_str()
        .unwrap()
        .contains("allowed-content"));
    assert_eq!(log[1]["denied"], true, "{log:?}");
    assert_eq!(log[1]["output"], "", "{log:?}");
    let spy = std::fs::read_to_string(world.path("spy.jsonl")).unwrap();
    assert!(
        spy.contains("allowed.txt") && spy.contains("blocked.txt"),
        "{spy}"
    );
    assert!(!world.path("project/.codex/hooks.json").exists());
}

// llmlint: ignore-end[e2e_not_mocked]

/// A local stand-in for OpenAI's prompt-less key check, answering its one
/// request 200; joining it returns that request, lowercased.
fn key_check_answering_200() -> (String, std::thread::JoinHandle<String>) {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/models", listener.local_addr().unwrap());
    let served = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut chunk = [0; 1024];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = stream.read(&mut chunk).unwrap();
            if read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..read]);
        }
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        )
        .unwrap();
        String::from_utf8_lossy(&request).to_ascii_lowercase()
    });
    (url, served)
}

/// The embedder half of the journey below: this test process, whose own
/// executable has no `domain guard`, plans a run's isolation through the
/// library and prints the Claude Code settings that run would be handed.
#[test]
#[ignore = "spawned by an_embedders_run_registers_the_cli_and_never_its_own_executable"]
fn embedder_prints_the_settings_its_run_is_handed() {
    let Some(file) = std::env::var_os("EMBEDDER_CONFIG") else {
        return;
    };
    let config: oneharness_core::domain::config::FileConfig =
        toml::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let plan = oneharness_core::io::confidentiality::RunIsolation::plan(
        &config,
        None,
        &[PathBuf::from(file)],
    )
    .unwrap()
    .unwrap();
    println!("embedder-settings: {}", plan.claude_settings());
}

#[test]
fn an_embedders_run_registers_the_cli_and_never_its_own_executable() {
    let world = World::new("embedder");
    for sub in ["bin", "empty"] {
        std::fs::create_dir_all(world.path(sub)).unwrap();
    }
    let linked = format!("bin/oneharness{}", std::env::consts::EXE_SUFFIX);
    oneharness_e2e::symlink(binary("oneharness"), &world.path(&linked));
    // With the CLI on the embedder's PATH the hook names that file; with none
    // it names `oneharness`, for the harness's own shell to resolve.
    for (path, executable) in [("bin", world.s(&linked)), ("empty", "oneharness".into())] {
        let embedder = Command::new(std::env::current_exe().unwrap())
            .args(["embedder_prints_the_settings_its_run_is_handed", "--exact"])
            .args(["--ignored", "--nocapture"])
            .env("EMBEDDER_CONFIG", world.config())
            .env("PATH", world.path(path))
            .output()
            .unwrap();
        assert!(embedder.status.success(), "{embedder:?}");
        let stdout = String::from_utf8(embedder.stdout).unwrap();
        let printed = stdout
            .lines()
            .find_map(|line| line.split_once("embedder-settings: "))
            .unwrap_or_else(|| panic!("no settings printed: {stdout}"))
            .1;
        let settings: Value = serde_json::from_str(printed).unwrap();
        let hook = settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap_or_else(|| panic!("no guard hook: {settings}"));
        // As one POSIX shell word: a path holding anything else, such as the
        // `~` of a Windows 8.3 short name (`C:/Users/RUNNER~1`), is quoted.
        let executable = executable.replace('\\', "/");
        let plain = executable
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._-:+=@,".contains(&byte));
        let word = if plain {
            executable
        } else {
            format!("'{executable}'")
        };
        assert!(
            hook.starts_with(&format!("{word} domain guard --config ")),
            "{path}: {hook}"
        );
        // The registered command is one the harness's shell can run: given a
        // call naming a declared root, it answers with the deny.
        let mut shell = Command::new(oneharness_e2e::sh());
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("ONEHARNESS_") {
                shell.env_remove(key);
            }
        }
        shell
            .args(["-c", hook])
            .env("ONEHARNESS_CONFIG", world.path("user.toml"))
            .env("HOME", world.path("home"))
            .env(
                "PATH",
                std::env::join_paths(
                    std::iter::once(world.path("bin"))
                        .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
                )
                .unwrap(),
            );
        let answered = piped(
            &mut shell,
            &shell_call(&format!("ls {}", world.s("beta"))).to_string(),
        );
        assert!(
            denied(&String::from_utf8_lossy(&answered.stdout), &world),
            "{path}: {answered:?}"
        );
    }
}

/// The library's overlay, as an embedder building its own Codex run holds it.
#[test]
fn an_overlay_takes_the_runs_hooks_only_once_its_codex_home_is_built() {
    use oneharness_core::io::run_overlay::RunOverlay;
    let world = World::new("overlay");
    std::fs::write(world.path("codex-home/hooks.json"), "the user's own").unwrap();
    let mut overlay = RunOverlay::create_in(&world.path("overlays")).unwrap();
    let before: Vec<_> = std::fs::read_dir(overlay.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();

    // With no home to put them in, the hooks are refused and nothing is left.
    let refused = overlay.codex_hooks("the run's own").unwrap_err();
    assert_eq!(refused.to_string(), "the overlay has no Codex home");
    let after: Vec<_> = std::fs::read_dir(overlay.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(before, after);

    // Once the home is built the same call replaces its link to the user's.
    let home = overlay
        .codex_home(&world.path("codex-home"), "# run\n")
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join("hooks.json")).unwrap(),
        "the user's own"
    );
    overlay.codex_hooks("the run's own").unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join("hooks.json")).unwrap(),
        "the run's own"
    );
    assert_eq!(
        std::fs::read_to_string(world.path("codex-home/hooks.json")).unwrap(),
        "the user's own"
    );
}

/// Sealed inside the only declared domain, a turn is handed no deny rule and
/// no domain guard: Claude Code's one settings document is its sandbox's
/// alone. On native Windows, where the sealed turn is Codex's, its home holds
/// no forbidding rules file, its argv no guard override, and its one hook is
/// the allowlist guard its sandbox always carries.
#[test]
fn a_run_with_no_other_domain_declared_is_handed_no_deny_rules_or_guard_hooks() {
    let world = World::new("none");
    // Only alpha is declared, and the run is sealed inside it.
    let config = std::fs::read_to_string(world.config()).unwrap();
    let beta = config.find("[domains.beta]").unwrap();
    let harness = config
        .find("[harness.claude-code.variant.cleared]")
        .unwrap();
    std::fs::write(
        world.config(),
        format!("{}{}", &config[..beta], &config[harness..]),
    )
    .unwrap();
    if NATIVE_WINDOWS {
        let record = world.path("sealed.jsonl");
        let output = world.sealed_run(
            "codex:cleared",
            &[
                ("ONEHARNESS_DOMAIN", "alpha"),
                ("ONEHARNESS_CODEX_KEY_CHECK_URL", &key_check_always_200()),
                ("MOCK_SEALED_RECORD", record.to_str().unwrap()),
                ("MOCK_STDOUT", CODEX_TURN),
            ],
            &[],
        );
        assert!(output.status.success(), "{output:?}");
        let started: Vec<Value> = std::fs::read_to_string(&record)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|record| record["argv"][0] != "login")
            .collect();
        assert_eq!(started.len(), 1, "{started:?}");
        let argv = started[0]["argv"].to_string();
        assert!(!argv.contains("hooks.PreToolUse"), "{argv}");
        assert!(started[0]["config"].get("rules").is_none(), "{started:?}");
        let hooks = started[0]["config"]["hooks.json"]["file"].as_str().unwrap();
        assert!(hooks.contains("--format codex --allowlist"), "{hooks}");
        assert!(!hooks.contains(&world.s("alpha")), "{hooks}");
        return;
    }
    let output = world.sealed_run(
        "claude-code:cleared",
        &[
            ("ONEHARNESS_DOMAIN", "alpha"),
            ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
            ("MOCK_ARGV_FILE", &world.s("argv")),
            ("MOCK_SETTINGS_RECORD", &world.s("settings.json")),
        ],
        &[],
    );
    assert!(output.status.success(), "{output:?}");
    // The one settings document a sealed turn rides is its sandbox's alone:
    // no deny rule and no guard hook beside it.
    let argv = std::fs::read_to_string(world.path("argv")).unwrap();
    assert_eq!(
        argv.lines().filter(|arg| *arg == "--settings").count(),
        1,
        "{argv}"
    );
    let settings: Value =
        serde_json::from_str(&std::fs::read_to_string(world.path("settings.json")).unwrap())
            .unwrap();
    let keys: Vec<&String> = settings.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["permissions", "sandbox"], "{settings}");
    assert_eq!(settings["permissions"].get("deny"), None, "{settings}");
    assert!(!settings.to_string().contains("domain guard"), "{settings}");
}

/// A local stand-in for a provider's prompt-less key check that answers every
/// request 200 for as long as the test process lives.
fn key_check_always_200() -> String {
    use std::io::Read;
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

#[test]
fn guard_places_a_path_by_every_spelling_and_by_the_environment_that_holds_it() {
    let world = World::new("spellings");
    // A root under the home directory, a root reached through a link, and a
    // root and key the environment names.
    std::fs::create_dir_all(world.path("real-store/held")).unwrap();
    oneharness_e2e::symlink(world.path("real-store"), &world.path("linked-store"));
    std::fs::write(
        world.path("spellings.toml"),
        format!(
            "[domains.homed]\nroot = '{}'\nkey = {{ keyring = {{ service = 's', account = 'a' }} }}\n\
             [domains.linked]\nroot = '{}'\nkey = {{ keyring = {{ service = 't', account = 'a' }} }}\n\
             [domains.named]\nroot_from = 'GUARD_ROOT'\nkey = {{ file_from = 'GUARD_KEY' }}\n",
            world.s("home/vault"),
            world.s("linked-store/held"),
        ),
    )
    .unwrap();
    let asked = |envs: &[(&str, &str)], command: &str| {
        let mut guard = world.cli();
        guard
            .args(["domain", "guard", "--format", "claude-code", "--config"])
            .arg(world.path("spellings.toml"))
            .envs(envs.iter().copied());
        let output = piped(&mut guard, &shell_call(command).to_string());
        denied(&String::from_utf8(output.stdout).unwrap(), &world)
    };
    let (root, key) = (world.s("named-root"), world.s("named.key"));
    let named = [("GUARD_ROOT", root.as_str()), ("GUARD_KEY", key.as_str())];
    for command in [
        "cat ~/vault/history/session".to_string(),
        "ls \"$HOME/vault\"".to_string(),
        "ls \"${HOME}/vault\"".to_string(),
        "cat ${HOME}/vault/key".to_string(),
        format!("cat {}/held/session", world.s("real-store")),
        format!("cat {}/held/session", world.s("linked-store")),
        format!("ls {root}/live"),
        format!("cat {key}"),
    ] {
        assert!(asked(&named, &command), "{command}");
    }
    let unrelated = format!("ls {}", world.s("project"));
    assert!(!asked(&named, &unrelated));
    // A variable left unset names no path here; the other domains still hold.
    assert!(!asked(&[], &format!("ls {root}/live")));
    assert!(asked(&[], "cat ~/vault/key"));
    // A variable holding a path the guard cannot place leaves no call checked.
    // Text that is no Unicode: a stray byte on Unix, an unpaired surrogate on
    // Windows.
    #[cfg(unix)]
    let not_unicode: std::ffi::OsString = {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::OsStr::from_bytes(b"/a/root-\xff").to_owned()
    };
    #[cfg(windows)]
    let not_unicode: std::ffi::OsString = {
        use std::os::windows::ffi::OsStringExt;
        let mut wide: Vec<u16> = "C:/a/root-".encode_utf16().collect();
        wide.push(0xD800);
        std::ffi::OsString::from_wide(&wide)
    };
    for unplaceable in [
        std::ffi::OsStr::new("relative/root"),
        std::ffi::OsStr::new("/a/root\nwith a line break"),
        not_unicode.as_os_str(),
    ] {
        let mut guard = world.cli();
        guard
            .args(["domain", "guard", "--format", "claude-code", "--config"])
            .arg(world.path("spellings.toml"))
            .env("GUARD_ROOT", unplaceable);
        let output = piped(&mut guard, &shell_call(&unrelated).to_string());
        assert!(
            denied(&String::from_utf8(output.stdout).unwrap(), &world),
            "{unplaceable:?}"
        );
    }
    // A run is refused over the same kind of path, before any harness starts.
    let refused = world
        .cli()
        .args([
            "run",
            "--harness",
            "claude-code",
            "--prompt",
            "work",
            "--format",
            "json",
        ])
        .arg("--config")
        .arg(world.path("spellings.toml"))
        .arg("--bin")
        // llmlint: ignore[e2e_not_mocked] The `--bin` seam `mock_bin` documents: this node's acceptance criteria name the mock harness as the process handed these rules, and only that paid subprocess is replaced.
        .arg(mock_bin("claude-code"))
        .env("GUARD_ROOT", &root)
        .env("GUARD_KEY", "relative/key")
        .env("MOCK_ARGV_FILE", world.path("argv"))
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("must be absolute"));
    assert!(!world.path("argv").exists());
}
