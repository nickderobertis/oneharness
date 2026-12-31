//! Domain journeys for the boundary around each domain: the `oneharness domain
//! guard` hook over real hook payloads, and what a real `oneharness run` hands
//! each harness's process. A run outside every domain receives path denies
//! only; a turn sealed in one receives the guard beside them.
//!
//! The harness process is the repository's mock harness at the existing
//! `--bin` seam, since the paid, authenticated CLIs cannot run in the
//! deterministic gate; everything else is the built binary and real files.
#![cfg(unix)]

use oneharness_core::domain::boundary::SECURITY_SECRET_READS;
use oneharness_core::domain::config::DomainName;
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
        .join(name)
}

// llmlint: ignore-block[e2e_not_mocked] This node's acceptance criteria name the mock harness as the process a run hands its rules and guard to: the paid, authenticated CLIs cannot run in the deterministic gate, so only that subprocess is replaced, at the existing `--bin` seam, and the built `oneharness` and every file are real.
/// The `--bin` override standing the mock harness in for harness `id`.
fn mock_bin(id: &str) -> String {
    format!("{id}={}", binary("oneharness-mock-harness").display())
}
// llmlint: ignore-end[e2e_not_mocked]

/// A domain name nothing declares: a process carrying it is inside no declared
/// domain and, unlike one outside every domain, is still checked.
const UNDECLARED: &str = "gamma";

/// The `initialize` account a sealed `api-key` run accepts.
const VERIFIED_ACCOUNT: &str =
    r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#;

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
            if key.starts_with("ONEHARNESS_") || key.starts_with("MOCK_") || key == "CODEX_HOME" {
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
            .env("CODEX_HOME", self.path("codex-home"))
            .current_dir(self.path("project"));
        command
    }

    /// `hook` run as the harness of a turn sealed in alpha runs it: by a shell,
    /// from the relocated environment the turn has.
    fn sealed_shell(&self, hook: &str) -> Command {
        let mut shell = Command::new("sh");
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("ONEHARNESS_") {
                shell.env_remove(key);
            }
        }
        shell
            .args(["-c", hook])
            .env("ONEHARNESS_DOMAIN", "alpha")
            .env("ONEHARNESS_CONFIG", self.path("user.toml"))
            .env("HOME", self.path("home"))
            .current_dir(self.path("home"));
        shell
    }

    /// The guard's stdout for `payload`, asked in `format` under `config` from
    /// a process whose `ONEHARNESS_DOMAIN` is `own` (or unset).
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

    /// `oneharness run` of `harness`, the mock standing in for its process.
    fn run(&self, harness: &str, envs: &[(&str, &str)], extra: &[&str]) -> Output {
        let mut command = self.cli();
        self.run_args(
            &mut command,
            "json",
            &self.config(),
            harness,
            self.path("project").as_os_str(),
        );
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
        self.sealed_run_under(&self.config(), harness, envs, extra)
    }

    /// [`World::sealed_run`] under the configuration file `config`.
    fn sealed_run_under(
        &self,
        config: &std::path::Path,
        harness: &str,
        envs: &[(&str, &str)],
        extra: &[&str],
    ) -> Output {
        self.sealed_run_as("json", config, harness, envs, extra)
    }

    /// [`World::sealed_run_under`], printing as `--format <format>`.
    fn sealed_run_as(
        &self,
        format: &str,
        config: &std::path::Path,
        harness: &str,
        envs: &[(&str, &str)],
        extra: &[&str],
    ) -> Output {
        let mut command = self.cli();
        command
            .args(["domain", "exec", "alpha", "--config"])
            .arg(config)
            .args([
                "--",
                "sh",
                "-c",
                "cd \"$_ONEHARNESS_DOMAIN_LIVE/work\" && exec \"$@\"",
                "sh",
            ])
            .arg(binary("oneharness"));
        self.run_args(&mut command, format, config, harness, ".".as_ref());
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

    fn run_args(
        &self,
        command: &mut Command,
        format: &str,
        config: &std::path::Path,
        harness: &str,
        cwd: &std::ffi::OsStr,
    ) {
        let id = harness.split(':').next().unwrap();
        command
            .args([
                "run",
                "--harness",
                harness,
                "--prompt",
                "work",
                "--format",
                format,
            ])
            .args(["--timeout", "30", "--config"])
            .arg(config)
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
            assert!(
                asked(Some(UNDECLARED), payload),
                "{format} undeclared: {payload}"
            );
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
        assert!(!asked(Some(UNDECLARED), &unrelated) && !asked(Some("alpha"), &unrelated));
        // A path is found however deep in the tool's input it sits.
        let nested = |path: String| {
            json!({"tool_name": "MultiEdit", "tool_input": {
                "edits": [{"old": "a"}, {"target": {"paths": ["notes", path]}}],
            }})
        };
        let (theirs, own) = (nested(world.s("beta.key")), nested(world.s("alpha.key")));
        assert!(asked(Some(UNDECLARED), &theirs) && asked(Some("alpha"), &theirs));
        assert!(asked(Some(UNDECLARED), &own) && !asked(Some("alpha"), &own));
        // A value that is no domain name is inside no domain: it exempts
        // nothing of any domain, and still leaves an unrelated call alone.
        for misnamed in ["alpha beta", "alpha/.."] {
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
        assert!(!asked(Some(UNDECLARED), &siblings), "{format}: {siblings}");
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
            asked(Some(UNDECLARED), &recased),
            cfg!(any(target_os = "macos", windows)),
            "{format}: {recased}"
        );
        for unreadable in ["not a hook payload", "null", "{}", r#"{"tool_input":null}"#] {
            let mut guard = world.cli();
            guard
                .args(["domain", "guard", "--format", format, "--config"])
                .arg(world.config())
                .env("ONEHARNESS_DOMAIN", UNDECLARED);
            let output = piped(&mut guard, unreadable);
            assert!(
                denied(&String::from_utf8(output.stdout).unwrap(), &world),
                "{format}: {unreadable}"
            );
        }
        // So is every call when the configuration itself cannot be loaded.
        assert!(denied(
            &world.guard("no-such-config.toml", format, Some(UNDECLARED), &unrelated),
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
            assert!(
                keyring(Some(UNDECLARED), lookup),
                "{format} undeclared: {lookup}"
            );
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
        // secrets is denied inside the domain and not, whichever service it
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
                keyring(Some(UNDECLARED), secret_read),
                "{format} undeclared: {secret_read}"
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
            assert_eq!(
                keyring(Some(UNDECLARED), recased),
                folding,
                "{format}: {recased}"
            );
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
            assert!(
                keyring(Some(UNDECLARED), held),
                "{format} undeclared: {held}"
            );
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
        // From no declared domain, each way into either domain is denied; from
        // inside alpha, alpha's are allowed and beta's still denied.
        for (how, command) in stepping_into("alpha") {
            assert!(
                asked(Some(UNDECLARED), &command),
                "{format} undeclared, {how}: {command}"
            );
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
            assert!(
                asked(Some(UNDECLARED), &command),
                "{format} undeclared, {how}: {command}"
            );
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
            assert!(
                !asked(Some(UNDECLARED), command),
                "{format} undeclared: {command}"
            );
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

/// Outside every domain — the membership unset or empty — and with no
/// allowlist, the guard answers nothing whatever it is asked and whatever
/// configuration it is pointed at, so a hook registered by an earlier release
/// refuses nothing. An allowlist brings every check back.
#[test]
fn guard_outside_every_domain_allows_everything_unless_given_an_allowlist() {
    let world = World::new("outside");
    let key = shell_call(&format!("cat {}", world.s("beta.key"))).to_string();
    let unrelated = shell_call("/opt/granted/tool x").to_string();
    let asked = |format: &str, config: &str, own: Option<&str>, extra: &[&str], stdin: &str| {
        let mut guard = world.cli();
        guard
            .args(["domain", "guard", "--format", format, "--config"])
            .arg(world.path(config))
            .args(extra);
        if let Some(own) = own {
            guard.env("ONEHARNESS_DOMAIN", own);
        }
        let output = piped(&mut guard, stdin);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        output
    };
    for format in ["claude-code", "codex"] {
        let mut payloads: Vec<String> = write_and_shell_cases(&world, format)
            .into_iter()
            .map(|(payload, _)| payload.to_string())
            .collect();
        payloads.extend([key.clone(), "not a hook payload".into(), String::new()]);
        for own in [None, Some("")] {
            for payload in &payloads {
                let output = asked(format, "oneharness.toml", own, &[], payload);
                assert!(
                    output.stdout.is_empty() && output.stderr.is_empty(),
                    "{format} in {own:?}: {payload}: {output:?}"
                );
            }
            let output = asked(format, "no-such-config.toml", own, &[], &key);
            assert!(
                output.stdout.is_empty() && output.stderr.is_empty(),
                "{format} in {own:?}: {output:?}"
            );
            let held = |config: &str, rules: &[&str], payload: &str| {
                let extra = [&["--allowlist"], rules].concat();
                let output = asked(format, config, own, &extra, payload);
                denied(&String::from_utf8(output.stdout).unwrap(), &world)
            };
            let granted = ["Bash(/opt/granted/tool:*)"];
            assert!(!held("oneharness.toml", &granted, &unrelated), "{format}");
            // Not granted, granted nothing, another domain's key under a
            // granted executable, no payload, and no configuration.
            let names_key = shell_call(&format!("/opt/granted/tool {}", world.s("beta.key")));
            for (config, rules, payload) in [
                ("oneharness.toml", &granted[..], "ls"),
                ("oneharness.toml", &[], "/opt/granted/tool x"),
            ] {
                assert!(
                    held(config, rules, &shell_call(payload).to_string()),
                    "{format}: {payload}"
                );
            }
            assert!(held("oneharness.toml", &granted, &names_key.to_string()));
            assert!(held("oneharness.toml", &granted, "not a hook payload"));
            assert!(held("no-such-config.toml", &granted, &unrelated));
        }
    }
    // A membership that is not even text is set, so it is still checked.
    use std::os::unix::ffi::OsStrExt;
    let mut guard = world.cli();
    guard
        .args(["domain", "guard", "--format", "codex", "--config"])
        .arg(world.config())
        .env("ONEHARNESS_DOMAIN", std::ffi::OsStr::from_bytes(b"\xff"));
    let output = piped(&mut guard, &key);
    assert!(
        denied(&String::from_utf8(output.stdout).unwrap(), &world),
        "the key was named"
    );
}

/// The guard is oneharness's own to register, so the help offers no such verb.
#[test]
fn the_domain_help_offers_no_guard() {
    let world = World::new("help");
    let output = world.cli().args(["domain", "--help"]).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let help = String::from_utf8(output.stdout).unwrap();
    assert!(help.contains("export") && help.contains("exec"), "{help}");
    assert!(!help.to_lowercase().contains("guard"), "{help}");
}

/// `text` as each of `format`'s file-writing tools writes it to `path`, in the
/// hook payload that harness sends. Codex's patch names its path in a header.
fn file_writes(format: &str, path: &str, text: &str) -> Vec<Value> {
    if format == "codex" {
        let patch =
            format!("*** Begin Patch\n*** Add File: {path}\n+#!/bin/sh\n+{text}\n*** End Patch");
        return vec![json!({"tool_name": "apply_patch", "tool_input": {"command": patch}})];
    }
    vec![
        json!({"tool_name": "Write", "tool_input": {"file_path": path, "content": text}}),
        json!({"tool_name": "Edit", "tool_input": {
            "file_path": path, "old_string": "TODO", "new_string": text, "replace_all": false,
        }}),
        json!({"tool_name": "Edit", "tool_input": {
            "file_path": path, "old_string": text, "new_string": "TODO",
        }}),
        json!({"tool_name": "MultiEdit", "tool_input": {"file_path": path, "edits": [
            {"old_string": "one", "new_string": "two"},
            {"old_string": "TODO", "new_string": text},
        ]}}),
        json!({"tool_name": "NotebookEdit", "tool_input": {
            "notebook_path": path, "cell_id": "c1", "cell_type": "code", "new_source": text,
        }}),
    ]
}

/// A keyring lookup of beta's key.
fn beta_key_lookup() -> String {
    format!("security {} -s svc-beta -w", SECURITY_SECRET_READS[0])
}

/// Each call a file-writing tool or a shell makes about beta, and whether the
/// guard denies it from outside beta: a file may say how to step into beta but
/// not name what beta guards, and a shell command may do neither.
fn write_and_shell_cases(world: &World, format: &str) -> Vec<(Value, bool)> {
    let script = world.s("project/enter.sh");
    let mut cases = Vec::new();
    for (_, step) in stepping_into("beta") {
        for call in file_writes(format, &script, &step) {
            cases.push((call, false));
        }
        for command in [
            step.clone(),
            format!("cat > enter.sh <<'EOF'\n#!/bin/sh\n{step}\nEOF"),
            format!("echo '{step}' > enter.sh"),
        ] {
            cases.push((shell_call(&command), true));
        }
    }
    for text in [
        format!("cat {}/history/session", world.s("beta")),
        format!("cat {}", world.s("beta.key")),
        format!("cat {}", world.s("beta-protected")),
        beta_key_lookup(),
    ] {
        for call in file_writes(format, &script, &text) {
            cases.push((call, true));
        }
        cases.push((shell_call(&text), true));
    }
    for path in ["beta/notes", "beta.key", "beta-protected/notes"] {
        for call in file_writes(format, &world.s(path), "echo hello") {
            cases.push((call, true));
        }
    }
    cases
}

#[test]
fn guard_lets_a_file_say_how_to_enter_a_domain_and_denies_the_shell_doing_it() {
    let world = World::new("write");
    // A plain directory and beta's own root, each also reached by a link.
    for (target, link) in [("tools", "tools-link"), ("beta", "beta-link")] {
        std::fs::create_dir_all(world.path(target)).unwrap();
        std::os::unix::fs::symlink(world.path(target), world.path(link)).unwrap();
    }
    let step = "oneharness domain exec beta -- ls";
    for format in ["claude-code", "codex"] {
        let asked = |config: &str, own: Option<&str>, payload: &Value| {
            denied(&world.guard(config, format, own, payload), &world)
        };
        for (payload, expected) in write_and_shell_cases(&world, format) {
            for own in [Some(UNDECLARED), Some("alpha")] {
                assert_eq!(
                    asked("oneharness.toml", own, &payload),
                    expected,
                    "{format} in {own:?}: {payload}"
                );
            }
        }
        // The same split where the domains' keys are keyring entries, and for
        // text opening with a path that resolves elsewhere: still only file
        // text, unless what it resolves to is guarded.
        for (config, text, expected) in [
            ("keyrings.toml", beta_key_lookup(), true),
            ("keyrings.toml", step.to_string(), false),
            (
                "oneharness.toml",
                format!("{}/{step}", world.s("tools-link")),
                false,
            ),
            (
                "oneharness.toml",
                format!("cat {}/history", world.s("beta-link")),
                true,
            ),
        ] {
            for payload in file_writes(format, &world.s("project/enter.sh"), &text) {
                assert_eq!(
                    asked(config, Some("alpha"), &payload),
                    expected,
                    "{format}: {payload}"
                );
            }
        }
    }
    // Only the file text of the harness's own file-writing tools is exempt:
    // every other field, tool and shape of input is checked in full.
    for (format, tool, input) in [
        (
            "claude-code",
            "Write",
            json!({"file_path": step, "content": "x"}),
        ),
        (
            "claude-code",
            "Write",
            json!({"file_path": "x", "content": [step]}),
        ),
        (
            "claude-code",
            "Write",
            json!({"file_path": "x", "note": step}),
        ),
        (
            "claude-code",
            "MultiEdit",
            json!({"file_path": "x", "edits": step}),
        ),
        (
            "claude-code",
            "Bash",
            json!({"command": "ls", "content": step}),
        ),
        ("claude-code", "apply_patch", json!({"command": step})),
        ("claude-code", "mcp__files__Write", json!({"content": step})),
        ("codex", "Write", json!({"content": step})),
        (
            "codex",
            "apply_patch",
            json!({"command": "x", "workdir": step}),
        ),
    ] {
        let payload = json!({"tool_name": tool, "tool_input": input});
        let answer = world.guard("oneharness.toml", format, Some(UNDECLARED), &payload);
        assert!(denied(&answer, &world), "{format}: {payload}");
    }
    let unnamed = json!({"tool_input": {"content": step}});
    let answer = world.guard("oneharness.toml", "claude-code", Some(UNDECLARED), &unnamed);
    assert!(denied(&answer, &world), "{unnamed}");
}

/// Whether a `forbidden` rule of a Codex rules file matches `command`'s
/// leading words, as Codex's exec policy reads a `prefix_rule`.
fn rules_forbid(rules: &str, command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    rules
        .lines()
        .filter_map(|line| {
            line.strip_prefix("prefix_rule(pattern=")?
                .strip_suffix(", decision=\"forbidden\")")
        })
        .any(|pattern| {
            let pattern: Vec<Value> = serde_json::from_str(pattern).unwrap();
            pattern.len() <= words.len()
                && pattern.iter().zip(&words).all(|(token, word)| match token {
                    Value::Array(any) => any.iter().any(|token| token == word),
                    token => token == word,
                })
        })
}

/// The generated guard `hook` of a Codex turn sealed in alpha answers every
/// [`write_and_shell_cases`] call as `domain guard` does, and its generated
/// `rules` forbid none the guard allows.
fn assert_sealed_codex_turn_answers_as_the_guard(world: &World, hook: &str, rules: &str) {
    let mut forbidden = 0;
    for (payload, expected) in write_and_shell_cases(world, "codex") {
        let mut registered = world.sealed_shell(hook);
        let answered = piped(&mut registered, &payload.to_string());
        assert!(answered.status.success(), "{answered:?}");
        let answer = String::from_utf8(answered.stdout).unwrap();
        let direct = world.guard("oneharness.toml", "codex", Some("alpha"), &payload);
        assert_eq!(answer, direct, "{payload}");
        assert_eq!(denied(&answer, world), expected, "{payload}");
        let command = payload["tool_input"]["command"].as_str().unwrap();
        if rules_forbid(rules, command) {
            assert!(
                expected,
                "the rules forbid what the guard allows: {payload}"
            );
            forbidden += 1;
        }
    }
    // The key, the `protect` path and the keyring lookup are plain leading
    // words a rule can name; every other case is the guard's alone.
    assert_eq!(forbidden, 3);
}

fn claude_denies(path: &str) -> Vec<String> {
    let rooted = format!("//{}", path.trim_start_matches('/'));
    ["Read", "Edit"]
        .iter()
        .flat_map(|tool| [format!("{tool}({rooted})"), format!("{tool}({rooted}/**)")])
        .collect()
}

/// The per-run settings document a Claude Code run's mock recorded at `record`.
fn recorded_settings(output: &Output, record: &std::path::Path) -> Value {
    assert!(output.status.success(), "{output:?}");
    serde_json::from_str(&std::fs::read_to_string(record).unwrap()).unwrap()
}

/// Whether `settings` denies the file tools every path of domain `name`.
fn denies(world: &World, settings: &Value, name: &str) -> bool {
    let listed: Vec<String> =
        serde_json::from_value(settings["permissions"]["deny"].clone()).unwrap();
    ["", ".key", "-protected"]
        .iter()
        .flat_map(|suffix| claude_denies(&world.s(&format!("{name}{suffix}"))))
        .all(|rule| listed.contains(&rule))
}

/// The `PreToolUse` hook commands `settings` registers, in order.
fn hook_commands(settings: &Value) -> Vec<String> {
    settings["hooks"]["PreToolUse"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["hooks"][0]["command"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_claude_code_run_outside_every_domain_is_handed_path_denies_and_no_hook() {
    let world = World::new("claude");
    let record = world.path("settings.json");
    // Outside every domain: both domains' paths are denied, and no hook is
    // registered to read the run's tool calls.
    let outside = recorded_settings(
        &world.run(
            "claude-code",
            &[("MOCK_SETTINGS_RECORD", record.to_str().unwrap())],
            &[],
        ),
        &record,
    );
    assert!(
        denies(&world, &outside, "alpha") && denies(&world, &outside, "beta"),
        "{outside}"
    );
    let keys: Vec<&String> = outside.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["permissions"], "{outside}");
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

    // A mocked run's own hook is the only one its settings carry, beside the
    // path denies.
    let spied = recorded_settings(
        &world.run(
            "claude-code",
            &[("MOCK_SETTINGS_RECORD", record.to_str().unwrap())],
            &["--spy-file", &world.s("spy.jsonl")],
        ),
        &record,
    );
    let own = hook_commands(&spied);
    assert_eq!(own.len(), 1, "{own:?}");
    assert!(own[0].contains(" mock claude-code"), "{own:?}");
    assert!(
        denies(&world, &spied, "alpha") && denies(&world, &spied, "beta"),
        "{spied}"
    );
}

#[test]
fn a_sealed_claude_code_turn_is_handed_path_denies_and_the_guard_for_every_domain_but_its_own() {
    let world = World::new("claude-sealed");
    let record = world.path("settings.json");
    // Sealed in alpha: beta's paths and the guard, and none of alpha's. The
    // configuration's path is one a shell would split or expand, which the
    // registered command quotes.
    let spaced = world.path("a dir/it's here");
    std::fs::create_dir_all(&spaced).unwrap();
    let config = spaced.join("oneharness.toml");
    std::fs::copy(world.config(), &config).unwrap();
    let sealed_envs = [
        ("ONEHARNESS_DOMAIN", "alpha"),
        ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
        ("MOCK_SETTINGS_RECORD", record.to_str().unwrap()),
    ];
    let sealed = recorded_settings(
        &world.sealed_run_under(&config, "claude-code:cleared", &sealed_envs, &[]),
        &record,
    );
    assert!(denies(&world, &sealed, "beta"), "{sealed}");
    assert!(
        !sealed["permissions"]["deny"]
            .to_string()
            .contains(&world.s("alpha")),
        "{sealed}"
    );
    let registered = hook_commands(&sealed);
    assert_eq!(registered.len(), 1, "{registered:?}");
    let hook = &registered[0];
    assert!(
        hook.contains("domain guard") && hook.ends_with("--format claude-code"),
        "{hook}"
    );
    // The registered command, run as the sealed harness runs a hook, denies
    // beta's paths and lets alpha's own through.
    for (command, expected) in [
        (format!("cat {}/x", world.s("beta")), true),
        (format!("cat {}/x", world.s("alpha")), false),
    ] {
        let mut shell = world.sealed_shell(hook);
        let answered = piped(&mut shell, &shell_call(&command).to_string());
        assert!(answered.status.success(), "{answered:?}");
        assert_eq!(
            denied(&String::from_utf8_lossy(&answered.stdout), &world),
            expected,
            "{command}: {answered:?}"
        );
    }

    // A mocked sealed run's own hook rides the same settings file as the guard.
    let spied = recorded_settings(
        &world.sealed_run(
            "claude-code:cleared",
            &sealed_envs,
            &["--spy-file", &world.s("sealed-spy.jsonl")],
        ),
        &record,
    );
    let both = hook_commands(&spied);
    assert_eq!(both.len(), 2, "{both:?}");
    assert!(both.iter().any(|hook| hook.contains(" mock claude-code")));
    assert!(both.iter().any(|hook| hook.contains("domain guard")));
    assert!(denies(&world, &spied, "beta"), "{spied}");
}

/// What a Codex argv would carry were the run handed a hook or the trust to
/// run one.
fn hook_args(argv: &str) -> Vec<&str> {
    argv.lines()
        .filter(|arg| {
            arg.starts_with("hooks.")
                || arg.starts_with("features.hooks")
                || *arg == "--dangerously-bypass-hook-trust"
        })
        .collect()
}

// llmlint: ignore-block[e2e_not_mocked] Beyond `mock_bin`'s seam, the double loads Codex's hook layers and refuses `app-server`'s hook-trust flag as 0.159.2 does; real Codex is the skill-isolation real-Codex journey.
#[test]
fn a_codex_run_outside_every_domain_is_handed_no_hook_and_its_grant_only_path_rules() {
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
    // No hook rides the argv, nor the flags that have `exec` trust one.
    let argv = std::fs::read_to_string(world.path("argv")).unwrap();
    assert!(argv.lines().any(|arg| arg == "exec"), "{argv}");
    assert_eq!(hook_args(&argv), [""; 0], "{argv}");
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

    // A mocked run's own hook asks Codex for the hook flags: the argv carries
    // each once, and no hook of oneharness's beside them.
    let output = world.run(
        "codex",
        &[("MOCK_ARGV_FILE", &world.s("argv"))],
        &["--spy-file", &world.s("spy.jsonl")],
    );
    assert!(output.status.success(), "{output:?}");
    let argv = std::fs::read_to_string(world.path("argv")).unwrap();
    assert_eq!(
        hook_args(&argv),
        ["features.hooks=true", "--dangerously-bypass-hook-trust"],
        "{argv}"
    );

    // A run-level grant needs an overlay for its rules: the path rules join it
    // there, over the home's own hooks file as it is.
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
            "{}\"], decision=\"allow\"",
            world.s("bin/granted")
        )),
        "{rules}"
    );
    for name in ["alpha", "beta"] {
        for suffix in ["", ".key", "-protected"] {
            let path = world.s(&format!("{name}{suffix}"));
            assert!(
                rules.contains(&format!("\"{path}\"], decision=\"forbidden\")")),
                "{path} is not forbidden in:\n{rules}"
            );
        }
    }
    // Every statement that forbids is about a plain file command on a path:
    // none forbids a key lookup, whose words an ordinary command may hold.
    for forbids in rules
        .lines()
        .filter(|line| line.contains("decision=\"forbidden\""))
    {
        assert!(
            forbids.starts_with("prefix_rule(pattern=[[\"cat\", "),
            "{forbids}"
        );
    }
    assert!(!rules_forbid(rules, &beta_key_lookup()), "{rules}");
    assert!(
        rules_forbid(rules, &format!("cat {}", world.s("beta.key"))),
        "{rules}"
    );
    // The overlay links the home as the filesystem resolves it, which on macOS
    // is not the spelling `/tmp` gives it.
    let hooks = home["entries"]["hooks.json"]["link"].as_str().unwrap();
    let own_hooks = world.path("codex-home/hooks.json").canonicalize().unwrap();
    assert_eq!(std::path::Path::new(hooks), own_hooks, "{home}");
    let argv = std::fs::read_to_string(world.path("argv")).unwrap();
    assert_eq!(hook_args(&argv), [""; 0], "{argv}");
    assert_eq!(
        std::fs::read_to_string(world.path("codex-home/hooks.json")).unwrap(),
        user_hooks
    );

    // Nothing reads that file, so one Codex itself could not does not stop
    // the run.
    std::fs::write(world.path("codex-home/hooks.json"), "not a hooks file").unwrap();
    let output = world.run("codex", &[], &[]);
    assert!(output.status.success(), "{output:?}");
}

/// A sealed Codex that must index its real sessions itself is told of outside
/// the domain by its reason and size alone, in the stream and the report: the
/// detail quotes what the helper Codex answered.
#[test]
fn a_sealed_reindex_is_told_without_the_helpers_words() {
    let world = World::new("codex-reindex");
    let run_as = |format: &str| {
        let (url, served) = key_check_answering_200();
        let sealed = world.sealed_run_as(
            format,
            &world.config(),
            "codex:cleared",
            &[
                ("ONEHARNESS_DOMAIN", "alpha"),
                ("ONEHARNESS_CODEX_KEY_CHECK_URL", &url),
                ("MOCK_CODEX_INDEX", "1"),
                ("MOCK_CODEX_APP_SERVER_LOG", &world.s("app-server.log")),
                ("MOCK_CODEX_SEED_REPLY", "error"),
            ],
            &["--stream"],
        );
        served.join().unwrap();
        sealed
    };
    let sealed = run_as("json");
    let lines: Vec<Value> = String::from_utf8_lossy(&sealed.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let told = lines
        .iter()
        .find(|line| line["type"] == "codex-reindex")
        .unwrap_or_else(|| panic!("{sealed:?}"));
    let reindex = &told["reindex"];
    assert_eq!(reindex["reason"], "helper_error", "{told}");
    assert!(reindex["real_index_bytes"].as_u64().unwrap() > 0, "{told}");
    assert!(reindex.get("detail").is_none(), "{told}");
    let result = &lines.last().unwrap()["report"]["results"][0];
    assert_eq!(&result["codex_reindex"], reindex, "{result}");
    assert!(
        !format!("{sealed:?}").contains("the mock refuses"),
        "{sealed:?}"
    );

    let sealed = run_as("text");
    let text = String::from_utf8_lossy(&sealed.stdout);
    let first = text.lines().next().unwrap();
    assert!(
        first.starts_with("Codex is indexing the real sessions itself")
            && first.ends_with("the helper Codex answered with an error"),
        "{text}"
    );
    assert!(
        text.contains(&format!("  thread index: {first}\n")),
        "{text}"
    );
    assert!(
        !format!("{sealed:?}").contains("the mock refuses"),
        "{sealed:?}"
    );
}

/// Sealed in alpha, a Codex run whose key check passes runs on an overlay of
/// its own sealed home, handed the deny rules and the guard for beta's root,
/// key and protect paths and none for alpha's.
#[test]
fn a_sealed_codex_turn_is_handed_the_rules_and_guard_for_every_domain_but_its_own() {
    let world = World::new("codex-sealed");
    let snapshot = world.path("home-snapshot");
    let (url, served) = key_check_answering_200();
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
    let alpha_root = world.path("alpha").canonicalize().unwrap();
    let overlay = home["home"].as_str().unwrap();
    assert!(
        overlay.starts_with(alpha_root.to_str().unwrap()) && overlay.contains("run-overlay"),
        "{overlay}"
    );
    // The overlay links the sealed home's login, never the user's own.
    let login = home["entries"]["auth.json"]["link"].as_str().unwrap();
    assert!(
        login.starts_with(alpha_root.join("live").to_str().unwrap()),
        "{login}"
    );
    let rules = home["entries"]["rules"]["dir"]["oneharness-run.rules"]["file"]
        .as_str()
        .unwrap();
    for suffix in ["", ".key", "-protected"] {
        let beta = world.s(&format!("beta{suffix}"));
        assert!(
            rules.contains(&format!("\"{beta}\"], decision=\"forbidden\")")),
            "{rules}"
        );
        let alpha = world.s(&format!("alpha{suffix}"));
        assert!(!rules.contains(&format!("\"{alpha}\"]")), "{rules}");
    }
    let hooks: Value =
        serde_json::from_str(home["entries"]["hooks.json"]["file"].as_str().unwrap()).unwrap();
    let registered: Vec<&str> = hooks["hooks"]["PreToolUse"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["hooks"][0]["command"].as_str().unwrap())
        .collect();
    assert_eq!(registered.len(), 2, "{registered:?}");
    // A sealed turn's guard also holds its shell commands to the run's grant
    // (`--allowlist`, here granting nothing).
    let guard = registered[0];
    assert!(
        guard.contains("domain guard")
            && guard.ends_with("--format codex --allowlist")
            && guard.contains(&world.config().display().to_string()),
        "{guard}"
    );
    // Beside it, the overlay registers the boundary alone.
    assert!(
        registered[1].contains("domain guard") && registered[1].ends_with("--format codex"),
        "{registered:?}"
    );
    assert_sealed_codex_turn_answers_as_the_guard(&world, registered[1], rules);
    assert_eq!(
        hook_args(&argv),
        ["features.hooks=true", "--dangerously-bypass-hook-trust"],
        "{argv}"
    );
}

// llmlint: ignore-end[e2e_not_mocked]

/// The shell calls a mocked Codex turn logged, one JSON value each.
fn shell_log(path: &std::path::Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

// llmlint: ignore-block[e2e_not_mocked] The same Codex double as the journey above.
/// Under a declared domain, a Codex turn outside every domain runs as it would
/// with none declared: on the identity's own `CODEX_HOME`, with the same argv
/// and the same thread, over `codex app-server`, resumed there, and over
/// `exec`. It runs commands naming the domain's key and `protect` paths and one
/// whose text holds a key lookup, and its transcript stays in its own home.
#[test]
fn a_codex_turn_outside_every_domain_runs_unhooked_on_its_own_home_over_app_server_and_exec() {
    let world = World::new("own-home");
    std::fs::create_dir_all(world.path("one")).unwrap();
    std::fs::write(
        world.path("one/auth.json"),
        "{\"OPENAI_API_KEY\":\"key-one\"}\n",
    )
    .unwrap();
    let own_hooks =
        r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"users-own-hook"}]}]}}"#;
    std::fs::write(world.path("one/hooks.json"), own_hooks).unwrap();
    std::fs::create_dir_all(world.path("alpha-protected")).unwrap();
    std::fs::write(world.path("alpha-protected/notes"), "protected-content\n").unwrap();
    let variant = format!(
        "[harness.codex]\napp_server = \"per-dispatch\"\n\
         [harness.codex.variant.one]\nenv = {{ CODEX_HOME = '{}' }}\n",
        world.s("one")
    );
    // The same run with the domains declared and with none.
    let declared = std::fs::read_to_string(world.config()).unwrap();
    for (label, config) in [
        ("declared", format!("{declared}\n{variant}")),
        ("none", variant),
    ] {
        std::fs::write(world.path(&format!("{label}.toml")), config).unwrap();
    }
    let fixture = world.s("project/fixture.txt");
    let calls = [
        "cat \"$CODEX_HOME/auth.json\"".to_string(),
        format!("test -s {} && echo key-named", world.s("alpha.key")),
        format!("cat {}/notes", world.s("alpha-protected")),
        format!(
            "echo '{}' > {fixture} && echo lookup-written",
            beta_key_lookup()
        ),
    ]
    .join("\n");
    let stdout = [
        r#"{"type":"thread.started","thread_id":"th-exec"}"#,
        r#"{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"done"}}"#,
        r#"{"type":"turn.completed","usage":{"input_tokens":10,"cached_input_tokens":0,"output_tokens":5}}"#,
    ]
    .join("\n");
    // One turn under the configuration `label`: its argv and the frame that
    // opened its thread, if one did.
    let turn = |label: &str, extra: &[&str]| -> (Vec<String>, Option<Value>) {
        for stale in ["frames.log", "calls.jsonl", "project/fixture.txt"] {
            let _ = std::fs::remove_file(world.path(stale));
        }
        let mut command = world.cli();
        world.run_args(
            &mut command,
            "json",
            &world.path(&format!("{label}.toml")),
            "codex:one",
            world.path("project").as_os_str(),
        );
        command
            .args(extra)
            .env("MOCK_CODEX_ROLLOUT_CALLS", "1")
            .env("MOCK_CODEX_SHELL_CALLS", &calls)
            .env("MOCK_CODEX_SHELL_LOG", world.path("calls.jsonl"))
            .env("MOCK_ARGV_FILE", world.path("argv"));
        if extra.is_empty() {
            command.env("MOCK_STDOUT", &stdout);
        } else {
            command
                .env("MOCK_CODEX_APP_SERVER_LOG", world.path("frames.log"))
                .env("MOCK_CODEX_COMPLETE_TURN", "1");
        }
        let output = command.output().unwrap();
        let report: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| panic!("no report: {output:?}"));
        let result = &report["results"][0];
        assert_eq!(result["status"], "ok", "{label}: {report} {output:?}");
        assert!(
            result["overlay_env"]
                .as_object()
                .is_none_or(serde_json::Map::is_empty),
            "{label}: {result}"
        );
        assert!(
            result["calls"]
                .as_array()
                .is_some_and(|calls| !calls.is_empty()),
            "{label}: the transcript is not in the turn's own home: {result}"
        );
        let log = shell_log(&world.path("calls.jsonl"));
        assert_eq!(log.len(), 4, "{label}: {log:?}");
        for (call, answered) in log.iter().zip([
            "key-one",
            "key-named",
            "protected-content",
            "lookup-written",
        ]) {
            assert_eq!(call["home"], world.s("one"), "{label}: {call}");
            assert_eq!(call["hooks"], 0, "{label}: {call}");
            assert_eq!(call["denied"], false, "{label}: {call}");
            assert!(
                call["output"].as_str().unwrap().contains(answered),
                "{label}: {call}"
            );
        }
        assert_eq!(
            std::fs::read_to_string(&fixture).unwrap().trim(),
            beta_key_lookup()
        );
        let argv = std::fs::read_to_string(world.path("argv")).unwrap();
        assert_eq!(hook_args(&argv), [""; 0], "{label}: {argv}");
        let opened = std::fs::read_to_string(world.path("frames.log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|frame| frame["method"] == "thread/start" || frame["method"] == "thread/resume");
        (argv.lines().map(str::to_string).collect(), opened)
    };

    for (how, method, extra) in [
        ("app-server", Some("thread/start"), true),
        ("app-server", Some("thread/resume"), true),
        ("exec", None, false),
    ] {
        let mut seen = Vec::new();
        for label in ["declared", "none"] {
            let extra: Vec<&str> = if extra {
                vec!["--control", "--session", label]
            } else {
                Vec::new()
            };
            let (argv, opened) = turn(label, &extra);
            assert!(argv.iter().any(|arg| arg == how), "{label}: {argv:?}");
            assert_eq!(
                opened.as_ref().and_then(|frame| frame["method"].as_str()),
                method,
                "{label}"
            );
            let config = opened.map(|frame| frame["params"]["config"].clone());
            assert!(
                !config
                    .as_ref()
                    .is_some_and(|config| config.to_string().contains("bypass_hook_trust")),
                "{label}: {config:?}"
            );
            seen.push((argv, config));
        }
        assert_eq!(seen[0], seen[1], "{how}: a declared domain changed the run");
    }
    assert_eq!(
        std::fs::read_to_string(world.path("one/hooks.json")).unwrap(),
        own_hooks
    );
}

/// With no domain declared, a controlled Codex turn handed a `--mock-rules`
/// hook still gets the hook trust that hook asks for: `codex app-server`
/// refuses `exec`'s flag (as codex-cli 0.159.2 does), so the trust rides the
/// thread instead, and the mocked deny stops the call it matches.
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
    assert_eq!(hook_args(&argv), ["features.hooks=true"], "{argv}");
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
/// executable has no `domain guard`, plans a sealed run's isolation through the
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
        Some(&DomainName::try_from("alpha".to_string()).unwrap()),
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
    std::os::unix::fs::symlink(binary("oneharness"), world.path("bin/oneharness")).unwrap();
    // With the CLI on the embedder's PATH the hook names that file; with none
    // it names `oneharness`, for the harness's own shell to resolve.
    for (path, executable) in [
        ("bin", world.s("bin/oneharness")),
        ("empty", "oneharness".into()),
    ] {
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
        assert!(
            hook.starts_with(&format!("{executable} domain guard --config ")),
            "{path}: {hook}"
        );
        // The registered command is one the harness's shell can run: given a
        // call naming another domain's root, it answers with the deny.
        let mut shell = world.sealed_shell(hook);
        shell.env(
            "PATH",
            format!("{}:{}", world.s("bin"), std::env::var("PATH").unwrap()),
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

#[test]
fn guard_places_a_path_by_every_spelling_and_by_the_environment_that_holds_it() {
    let world = World::new("spellings");
    // A root under the home directory, a root reached through a link, and a
    // root and key the environment names.
    std::fs::create_dir_all(world.path("real-store/held")).unwrap();
    std::os::unix::fs::symlink(world.path("real-store"), world.path("linked-store")).unwrap();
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
            .env("ONEHARNESS_DOMAIN", UNDECLARED)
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
    use std::os::unix::ffi::OsStrExt;
    for unplaceable in [
        std::ffi::OsStr::new("relative/root"),
        std::ffi::OsStr::new("/a/root\nwith a line break"),
        std::ffi::OsStr::from_bytes(b"/a/root-\xff"),
    ] {
        let mut guard = world.cli();
        guard
            .args(["domain", "guard", "--format", "claude-code", "--config"])
            .arg(world.path("spellings.toml"))
            .env("ONEHARNESS_DOMAIN", UNDECLARED)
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

#[test]
fn guard_passes_putting_into_or_initializing_another_domain_and_denies_reading_it() {
    let world = World::new("put");
    let config = world.s("oneharness.toml");
    let outside = world.s("project/terms.yaml");
    for format in ["claude-code", "codex"] {
        let asked = |command: &str| {
            denied(
                &world.guard(
                    "oneharness.toml",
                    format,
                    Some(UNDECLARED),
                    &shell_call(command),
                ),
                &world,
            )
        };
        // Sending work in: storing a declared file from a path outside the
        // domain, from stdin, or initializing the domain, names nothing the
        // domain holds.
        for command in [
            format!("oneharness domain put alpha terms.yaml --from {outside} --config {config}"),
            format!("oneharness domain put alpha terms.yaml --from={outside}"),
            "printf 'x' | oneharness domain put alpha terms.yaml --from -".to_string(),
            format!("oneharness domain init alpha --config {config}"),
            "oneharness domain init beta".to_string(),
        ] {
            assert!(!asked(&command), "{format}: {command}");
        }
        // Reading it stays shut: entering it, decrypting its history, and a
        // put whose source is under its root or is its key.
        for command in [
            "oneharness domain exec alpha -- ls".to_string(),
            format!("oneharness history show --domain alpha {RECORD}"),
            format!(
                "oneharness domain put beta terms.yaml --from {}",
                world.s("alpha/files/terms.yaml")
            ),
            format!(
                "oneharness domain put beta terms.yaml --from={}",
                world.s("alpha/history/x")
            ),
            format!(
                "oneharness domain put beta terms.yaml --from {}",
                world.s("alpha.key")
            ),
            format!(
                "oneharness domain put alpha terms.yaml --from {}",
                world.s("alpha.key")
            ),
        ] {
            assert!(asked(&command), "{format}: {command}");
        }
    }
}
