//! Domain journeys for a sealed Codex run billed by an OpenAI API key: the
//! built `oneharness` logs the key into the run's own Codex home, checks it at
//! a real local HTTP stub, and only then starts `codex exec`.
//!
//! The Codex process is the repository's mock harness at the variant's `bin`
//! seam (its `login --with-api-key` and its turn), since the paid,
//! authenticated CLI cannot run in the deterministic gate; the key check is
//! the real `curl` against a real socket, and every file is real.
#![cfg(unix)]

use oneharness_core::io::scratch::ScratchDir;
use serde_json::Value;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

fn binary(name: &str) -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(name)
}

/// The key every cleared variant here bills.
const KEY: &str = "openai-synthetic-key";

/// A captured real `codex exec --json` turn billed by a stored
/// API key: the turn every passing run here replays.
const TURN: &str = include_str!("fixtures/codex-api-key.stdout.jsonl");

/// A local stand-in for OpenAI's prompt-less key check, answering every
/// request with `status` and `body`. It lives as long as the test process;
/// `requests` is what each request it served carried, lowercased.
struct KeyCheck {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl KeyCheck {
    /// `{n}` in `body` is replaced by the request's ordinal, from 1.
    fn answering(status: u16, body: &'static str) -> KeyCheck {
        KeyCheck::serving(status, body, 0)
    }

    /// Answers `status`, then closes after promising more body than it sent:
    /// an answer whose transfer fails.
    fn cut_short(status: u16) -> KeyCheck {
        KeyCheck::serving(status, "{}", 64)
    }

    fn serving(status: u16, body: &'static str, unsent: usize) -> KeyCheck {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1/models", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&requests);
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
                let served = {
                    let mut seen = seen.lock().unwrap();
                    seen.push(String::from_utf8_lossy(&request).to_ascii_lowercase());
                    seen.len()
                };
                let body = body.replace("{n}", &served.to_string());
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} Reply\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len() + unsent
                );
            }
        });
        KeyCheck { url, requests }
    }

    /// A URL nothing listens at.
    fn unreachable() -> KeyCheck {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1/models", listener.local_addr().unwrap());
        drop(listener);
        KeyCheck {
            url,
            requests: Arc::default(),
        }
    }

    fn served(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

struct World {
    dir: ScratchDir,
}

impl World {
    /// One `api-key` domain whose chain is a cleared Codex variant and a
    /// second cleared twin a `billing` end must never fall through to.
    fn new(tag: &str) -> World {
        let dir = ScratchDir::new(&format!("domain-codex-{tag}")).unwrap();
        let world = World { dir };
        for sub in ["shared", "tmp", "project"] {
            std::fs::create_dir_all(world.path(sub)).unwrap();
        }
        // llmlint: ignore-block[e2e_not_mocked] The mock harness stands in for the Codex a sealed run logs in and starts because the paid, authenticated CLI cannot run in the deterministic gate, so only that subprocess is replaced, through the variant's `bin`, and the built `oneharness`, the key check's `curl` and every file are real.
        let mock = binary("oneharness-mock-harness");
        std::fs::write(
            world.config(),
            format!(
                r#"
domain = "sealed"
harnesses = ["codex:api-key", "codex:later"]
history_dir = '{shared}'
history_pointer_file = '{pointer}'
[domains.sealed]
root = '{root}'
key = {{ file = '{key}' }}
billing = "api-key"
[harness.codex.variant.api-key]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["sealed"]
env = {{ OPENAI_API_KEY = "{KEY}" }}
[harness.codex.variant.later]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["sealed"]
env = {{ OPENAI_API_KEY = "{KEY}", MOCK_ARGV_FILE = '{later}' }}
[harness.codex.variant.plugins]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["sealed"]
env = {{ OPENAI_API_KEY = "{KEY}" }}
plugins = true
[env]
LLVM_PROFILE_FILE = '{profile}'
"#,
                shared = world.path("shared").display(),
                pointer = world.path("shared/pointer").display(),
                root = world.root().display(),
                key = world.path("key").display(),
                mock = mock.display(),
                later = world.path("later-spawned").display(),
                // A stopped mock never flushes its coverage profile; keep it
                // out of the target directory's merge.
                profile = world.path("killed-mock-%p.profraw").display(),
            ),
        )
        .unwrap();
        // llmlint: ignore-end[e2e_not_mocked]
        std::fs::write(world.path("key"), [5u8; 32]).unwrap();
        std::fs::set_permissions(world.path("key"), std::fs::Permissions::from_mode(0o600))
            .unwrap();
        world
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn config(&self) -> PathBuf {
        self.path("oneharness.toml")
    }

    fn root(&self) -> PathBuf {
        self.path("root")
    }

    /// The built CLI with no ambient oneharness, mock, OpenAI key or Codex
    /// home: every key a journey bills is one it names.
    fn cli(&self) -> Command {
        let mut command = Command::new(binary("oneharness"));
        for (key, _) in std::env::vars_os() {
            let key = key.to_string_lossy();
            if key.starts_with("ONEHARNESS_") || key.starts_with("MOCK_") {
                command.env_remove(&*key);
            }
        }
        for name in ["OPENAI_API_KEY", "CODEX_HOME", "CODEX_API_KEY"] {
            command.env_remove(name);
        }
        command
            .env("TMPDIR", self.path("tmp"))
            .current_dir(self.path("project"));
        command
    }

    /// One sealed `oneharness run` of the chain, its key checked at `check`.
    ///
    /// A sealed run works only from inside a live area of its domain, so it
    /// runs in the `work` directory of the area `domain exec` opens (and
    /// removes once the run exits). Its own environment is set after exec's,
    /// through `env`, so what exec scrubs or relocates (`OPENAI_BASE_URL`,
    /// `TMPDIR`, ...) still reaches the run exactly as the journey names it.
    fn run(&self, check: &KeyCheck, envs: &[(&str, &str)], extra: &[&str]) -> Output {
        let tmp = format!("TMPDIR={}", self.path("tmp").display());
        let execs = format!("MOCK_CODEX_EXEC_COUNT={}", self.path("execs").display());
        let logins = format!(
            "MOCK_CODEX_LOGIN_LOG={}",
            self.path("logins.jsonl").display()
        );
        let url = format!("ONEHARNESS_CODEX_KEY_CHECK_URL={}", check.url);
        let turn = format!("MOCK_STDOUT={TURN}");
        let mut assignments = vec![tmp, url, execs, logins, turn];
        assignments.extend(envs.iter().map(|(key, value)| format!("{key}={value}")));
        self.cli()
            .args(["domain", "exec", "sealed", "--config"])
            .arg(self.config())
            .args([
                "--",
                "sh",
                "-c",
                r#"cd "$_ONEHARNESS_DOMAIN_LIVE/work" && exec "$@""#,
                "sh",
                "env",
            ])
            .args(&assignments)
            .arg(binary("oneharness"))
            .args(["run", "--config"])
            .arg(self.config())
            .args(["--prompt", "synthetic-prompt", "--timeout", "60"])
            .args(extra)
            .output()
            .unwrap()
    }

    /// How many `codex exec` turns have started.
    fn execs(&self) -> usize {
        std::fs::read_to_string(self.path("execs")).map_or(0, |text| text.lines().count())
    }

    fn live_areas(&self) -> usize {
        std::fs::read_dir(self.root().join("live")).map_or(0, Iterator::count)
    }
}

fn result(output: &Output) -> Value {
    let report: Value =
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("no report: {output:?}"));
    let results = report["results"].as_array().unwrap();
    assert_eq!(results.len(), 1, "a billing end fell through: {report}");
    results[0].clone()
}

#[test]
fn a_sealed_codex_turn_runs_only_on_a_logged_in_and_checked_api_key() {
    let world = World::new("journey");
    let passing = KeyCheck::answering(200, "{}");
    let snapshot = world.path("home-snapshot.jsonl");
    let output = world.run(
        &passing,
        &[
            ("MOCK_HOME_SNAPSHOT", snapshot.to_str().unwrap()),
            ("MOCK_ARGV_FILE", world.path("argv").to_str().unwrap()),
            ("CODEX_ACCESS_TOKEN", "scrubbed-marker"),
            ("OPENAI_BASE_URL", "scrubbed-marker"),
        ],
        &["--format", "json"],
    );
    let ran = result(&output);
    assert_eq!(ran["status"], "ok", "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    assert_eq!(ran["harness_id"], "codex:api-key");
    assert_eq!(world.execs(), 1);
    // Both candidates' keys were checked before anything ran, each with the
    // key the login stored, as a bearer credential.
    let served = passing.served();
    assert!(!served.is_empty());
    for request in &served {
        assert!(request.starts_with("get /v1/models "), "{request}");
        assert!(request.contains(&format!("authorization: bearer {KEY}")));
    }
    // What the Codex home held while the turn ran: the API-key login and
    // the overlay, inside the run's live area.
    let taken: Value = serde_json::from_str(
        std::fs::read_to_string(&snapshot)
            .unwrap()
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    let home = taken["home"].as_str().unwrap();
    let live = world.root().canonicalize().unwrap().join("live");
    assert!(home.starts_with(live.to_str().unwrap()), "{home}");
    let auth: Value =
        serde_json::from_str(taken["entries"]["auth.json"]["file"].as_str().unwrap()).unwrap();
    assert_eq!(auth["auth_mode"], "apikey");
    assert_eq!(auth["OPENAI_API_KEY"], KEY);
    let overlay: toml::Table = taken["entries"]["config.toml"]["file"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(overlay["forced_login_method"].as_str(), Some("api"));
    assert_eq!(overlay["cli_auth_credentials_store"].as_str(), Some("file"));
    assert_eq!(overlay["analytics"]["enabled"].as_bool(), Some(false));
    // Codex's plugins are off in the sealed home unless the variant opts in:
    // its catalog sync runs a detached `git` there that outlives the turn.
    assert_eq!(overlay["features"]["plugins"].as_bool(), Some(false));
    // The key travelled on no process's argv: not the turn's, not the login's.
    let argv = std::fs::read_to_string(world.path("argv")).unwrap();
    assert!(argv.lines().any(|arg| arg == "exec"), "{argv}");
    let logins = std::fs::read_to_string(world.path("logins.jsonl")).unwrap();
    assert!(logins.contains("--with-api-key"), "{logins}");
    for spawned in [&argv, &logins] {
        assert!(!spawned.contains(KEY), "{spawned}");
    }
    assert!(!world.path("later-spawned").exists());
    assert_eq!(world.live_areas(), 0);

    // A variant that opts into plugins keeps Codex's own default in its
    // sealed home.
    let snapshot = world.path("plugins-home-snapshot.jsonl");
    let output = world.run(
        &passing,
        &[("MOCK_HOME_SNAPSHOT", snapshot.to_str().unwrap())],
        &["--format", "json", "--harness", "codex:plugins"],
    );
    let ran = result(&output);
    assert_eq!(ran["status"], "ok", "{output:?}");
    assert_eq!(ran["harness_id"], "codex:plugins");
    let taken: Value = serde_json::from_str(
        std::fs::read_to_string(&snapshot)
            .unwrap()
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    let overlay: toml::Table = taken["entries"]["config.toml"]["file"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(overlay["forced_login_method"].as_str(), Some("api"));
    assert_eq!(
        overlay.get("features").and_then(|f| f.get("plugins")),
        None,
        "{overlay}"
    );
    assert_eq!(world.live_areas(), 0);
}

/// One refusal case: its label, the key check it meets, and the environment
/// that makes the login or the overlay refuse.
type Refusal<'a> = (&'a str, &'a KeyCheck, &'a [(&'a str, &'a str)]);

#[test]
fn a_sealed_codex_turn_without_a_verified_key_ends_billing_before_exec() {
    let world = World::new("refusals");
    let passing = KeyCheck::answering(200, "{}");
    let refusing = KeyCheck::answering(401, "{}");
    // Each refusal at a key check answering 200 is one the stored login or
    // the overlay gives before the check is reached; the rest are the check's.
    let cases: Vec<Refusal<'_>> = vec![
        (
            "linked login",
            &passing,
            &[("MOCK_CODEX_LOGIN_AUTH_LINK", "1")],
        ),
        (
            "linked overlay",
            &passing,
            &[("MOCK_CODEX_LOGIN_CONFIG_LINK", "1")],
        ),
        (
            "malformed login",
            &passing,
            &[("MOCK_CODEX_LOGIN_AUTH_RAW", "{\"auth_mode\": \"apikey\",")],
        ),
        (
            "endpoint in a nested array",
            &passing,
            &[(
                "MOCK_CODEX_LOGIN_CONFIG",
                r#"synthetic = [[{ openai_base_url = "http://127.0.0.1:1/v1" }]]"#,
            )],
        ),
        (
            "missing login",
            &passing,
            &[("MOCK_CODEX_LOGIN_BREAK", "auth.json:missing")],
        ),
        (
            "login is a directory",
            &passing,
            &[("MOCK_CODEX_LOGIN_BREAK", "auth.json:directory")],
        ),
        (
            "login not text",
            &passing,
            &[("MOCK_CODEX_LOGIN_BREAK", "auth.json:not-utf8")],
        ),
        (
            "missing overlay",
            &passing,
            &[("MOCK_CODEX_LOGIN_BREAK", "config.toml:missing")],
        ),
        (
            "overlay is a directory",
            &passing,
            &[("MOCK_CODEX_LOGIN_BREAK", "config.toml:directory")],
        ),
        (
            "overlay not text",
            &passing,
            &[("MOCK_CODEX_LOGIN_BREAK", "config.toml:not-utf8")],
        ),
        (
            "empty stored key",
            &passing,
            &[("MOCK_CODEX_LOGIN_AUTH", r#"{"OPENAI_API_KEY":""}"#)],
        ),
        (
            "missing stored key",
            &passing,
            &[("MOCK_CODEX_LOGIN_AUTH", r#"{"OPENAI_API_KEY":null}"#)],
        ),
        (
            "missing auth_mode",
            &passing,
            &[("MOCK_CODEX_LOGIN_AUTH", r#"{"auth_mode":null}"#)],
        ),
        (
            "ChatGPT login method",
            &passing,
            &[(
                "MOCK_CODEX_LOGIN_CONFIG_RAW",
                "forced_login_method = \"chatgpt\"\ncli_auth_credentials_store = \"file\"\n[analytics]\nenabled = false\n",
            )],
        ),
        (
            "keyring store",
            &passing,
            &[(
                "MOCK_CODEX_LOGIN_CONFIG_RAW",
                "forced_login_method = \"api\"\ncli_auth_credentials_store = \"keyring\"\n[analytics]\nenabled = false\n",
            )],
        ),
        (
            "analytics on",
            &passing,
            &[(
                "MOCK_CODEX_LOGIN_CONFIG_RAW",
                "forced_login_method = \"api\"\ncli_auth_credentials_store = \"file\"\n[analytics]\nenabled = true\n",
            )],
        ),
        (
            "analytics unset",
            &passing,
            &[(
                "MOCK_CODEX_LOGIN_CONFIG_RAW",
                "forced_login_method = \"api\"\ncli_auth_credentials_store = \"file\"\n",
            )],
        ),
        (
            "provider in a profile",
            &passing,
            &[(
                "MOCK_CODEX_LOGIN_CONFIG_RAW",
                "forced_login_method = \"api\"\ncli_auth_credentials_store = \"file\"\n[analytics]\nenabled = false\n[profiles.synthetic]\nmodel_provider = \"synthetic\"\n",
            )],
        ),
        (
            "endpoint in an array of tables",
            &passing,
            &[(
                "MOCK_CODEX_LOGIN_CONFIG_RAW",
                "forced_login_method = \"api\"\ncli_auth_credentials_store = \"file\"\n[analytics]\nenabled = false\n[[synthetic]]\nopenai_base_url = \"http://127.0.0.1:1/v1\"\n",
            )],
        ),
        (
            "unreadable overlay",
            &passing,
            &[("MOCK_CODEX_LOGIN_CONFIG", "[unclosed")],
        ),
        ("refused key", &refusing, &[]),
        (
            "tokens not an object",
            &passing,
            &[("MOCK_CODEX_LOGIN_AUTH", r#"{"tokens":"synthetic-token"}"#)],
        ),
        (
            "tokens an empty list",
            &passing,
            &[("MOCK_CODEX_LOGIN_AUTH", r#"{"tokens":[]}"#)],
        ),
        (
            "token of another type",
            &passing,
            &[("MOCK_CODEX_LOGIN_AUTH", r#"{"tokens":{"expires_at":1}}"#)],
        ),
        (
            "token list with an entry",
            &passing,
            &[("MOCK_CODEX_LOGIN_AUTH", r#"{"tokens":{"scopes":["synthetic"]}}"#)],
        ),
        (
            "ChatGPT login",
            &passing,
            &[("MOCK_CODEX_LOGIN_AUTH", r#"{"auth_mode":"chatgpt"}"#)],
        ),
        (
            "login tokens",
            &passing,
            &[(
                "MOCK_CODEX_LOGIN_AUTH",
                r#"{"tokens":{"access_token":"synthetic-token"}}"#,
            )],
        ),
        (
            "model_provider",
            &passing,
            &[("MOCK_CODEX_LOGIN_CONFIG", r#"model_provider = "synthetic""#)],
        ),
        (
            "model_providers",
            &passing,
            &[(
                "MOCK_CODEX_LOGIN_CONFIG",
                r#"model_providers = { synthetic = { name = "synthetic" } }"#,
            )],
        ),
        (
            "chatgpt_base_url",
            &passing,
            &[(
                "MOCK_CODEX_LOGIN_CONFIG",
                r#"chatgpt_base_url = "http://127.0.0.1:1/""#,
            )],
        ),
        (
            "openai_base_url",
            &passing,
            &[(
                "MOCK_CODEX_LOGIN_CONFIG",
                r#"openai_base_url = "http://127.0.0.1:1/v1""#,
            )],
        ),
        ("failed login", &passing, &[("MOCK_CODEX_LOGIN_EXIT", "1")]),
        (
            "stored key differs",
            &passing,
            &[("MOCK_CODEX_LOGIN_AUTH", r#"{"OPENAI_API_KEY":"another"}"#)],
        ),
    ];
    for (label, check, envs) in cases {
        let output = world.run(check, envs, &["--format", "json"]);
        let ended = result(&output);
        assert_eq!(ended["failure_kind"], "billing", "{label}: {output:?}");
        assert_eq!(ended["harness_id"], "codex:api-key", "{label}");
        assert!(!output.status.success(), "{label}");
        assert_eq!(world.execs(), 0, "{label}: codex exec started");
        assert!(!world.path("later-spawned").exists(), "{label}");
        assert_eq!(world.live_areas(), 0, "{label}");
    }
    // The passing stub was asked nothing: every refusal there came first.
    assert!(passing.served().is_empty(), "{:?}", passing.served());
    assert!(!refusing.served().is_empty());

    // No key at all: nothing is logged in, checked or started.
    std::fs::write(
        world.config(),
        std::fs::read_to_string(world.config())
            .unwrap()
            .replace(&format!("env = {{ OPENAI_API_KEY = \"{KEY}\" }}"), ""),
    )
    .unwrap();
    let _ = std::fs::remove_file(world.path("logins.jsonl"));
    let output = world.run(&passing, &[], &["--format", "json"]);
    assert_eq!(result(&output)["failure_kind"], "billing", "{output:?}");
    // Only the later twin, which keeps its key, was logged in (every chain
    // entry is vetted before the first one starts).
    let logins = std::fs::read_to_string(world.path("logins.jsonl")).unwrap();
    assert_eq!(logins.lines().count(), 1, "{logins}");
    assert_eq!(world.execs(), 0);
    assert!(!world.path("later-spawned").exists());
}

#[test]
fn a_login_with_emptied_tokens_still_bills_its_key() {
    // A key login may carry a `tokens` with nothing in it; only a non-empty
    // token is a ChatGPT login's.
    let world = World::new("emptied");
    let passing = KeyCheck::answering(200, "{}");
    for (count, emptied) in [
        r#"{"tokens":null}"#,
        r#"{"tokens":{}}"#,
        r#"{"tokens":{"id_token":"","access_token":null,"account":{},"scopes":[]}}"#,
    ]
    .into_iter()
    .enumerate()
    {
        let output = world.run(
            &passing,
            &[("MOCK_CODEX_LOGIN_AUTH", emptied)],
            &["--format", "json"],
        );
        let ran = result(&output);
        assert_eq!(ran["status"], "ok", "{emptied}: {output:?}");
        assert!(ran["failure_kind"].is_null(), "{emptied}");
        assert_eq!(world.execs(), count + 1, "{emptied}");
    }
    assert_eq!(world.live_areas(), 0);
}

#[test]
fn each_batched_turn_of_one_identity_seals_its_own_preflight() {
    // One identity planned twice: each turn's record holds the key check it
    // was vetted by, in plan order, and never the other's.
    let world = World::new("batched");
    let counting = KeyCheck::answering(200, "batched-check-{n}");
    let output = world.run(
        &counting,
        &[],
        &[
            "--format",
            "json",
            "--harness",
            "codex:api-key",
            "--prompt",
            "second-synthetic-prompt",
        ],
    );
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["results"].as_array().unwrap().len(), 2, "{report}");
    assert_eq!(counting.served().len(), 2);
    let pointers = std::fs::read_to_string(world.path("shared/pointer")).unwrap();
    let records: Vec<String> = pointers
        .lines()
        .map(|line| {
            let pointer: Value = serde_json::from_str(line).unwrap();
            let shown = world
                .cli()
                .args(["history", "show", "--domain", "sealed"])
                .arg(pointer["history_id"].as_str().unwrap())
                .arg("--config")
                .arg(world.config())
                .env("ONEHARNESS_DOMAIN", "sealed")
                .output()
                .unwrap();
            assert!(shown.status.success(), "{shown:?}");
            String::from_utf8(shown.stdout).unwrap()
        })
        .collect();
    assert_eq!(records.len(), 2, "{pointers}");
    for (index, record) in records.iter().enumerate() {
        let (own, other) = (index + 1, 2 - index);
        assert!(
            record.contains(&format!("batched-check-{own}")),
            "run {own}: {record}"
        );
        assert!(
            !record.contains(&format!("batched-check-{other}")),
            "run {own}: {record}"
        );
    }
}

#[test]
fn a_credential_check_that_cannot_complete_is_no_billing_refusal() {
    // Each case is a check that learned nothing about the key: the run says
    // which step could not complete, naming the harness and no path or
    // value, and ends `spawn-error` rather than `billing`, with no prompt
    // sent on it. The chain then moves to its next entry, whose own check
    // runs first. Missing or refused evidence still ends `billing`.
    let world = World::new("incomplete");
    let passing = KeyCheck::answering(200, "{}");
    let config = std::fs::read_to_string(world.config()).unwrap();
    let inline_key = format!("env = {{ OPENAI_API_KEY = \"{KEY}\" }}");
    let key_file = world.path("key.env");
    let with_key_file = config.replacen(
        &inline_key,
        &format!("env_file = '{}'", key_file.display()),
        1,
    );
    let mock = binary("oneharness-mock-harness");
    let no_interpreter = world.path("codex-no-interpreter");
    std::fs::write(&no_interpreter, "#!/nonexistent/interpreter\n").unwrap();
    std::fs::set_permissions(&no_interpreter, std::fs::Permissions::from_mode(0o755)).unwrap();
    let unstartable = config.replacen(
        &format!("bin = '{}'", mock.display()),
        &format!("bin = '{}'", no_interpreter.display()),
        1,
    );
    assert_ne!(with_key_file, config);
    assert_ne!(unstartable, config);

    // The first entry's result, after checking that it never reached exec
    // and the chain went on past it as past a candidate that cannot start.
    let incomplete = |label: &str, check: &KeyCheck, step: &str| {
        let execs = world.execs();
        let output = world.run(check, &[], &["--format", "json"]);
        let report: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| panic!("{label}: no report: {output:?}"));
        let first = &report["results"][0];
        assert_eq!(first["harness_id"], "codex:api-key", "{label}: {report}");
        assert_eq!(first["status"], "spawn-error", "{label}: {report}");
        assert_eq!(first["failure_kind"], Value::Null, "{label}: {report}");
        assert_eq!(
            first["error"],
            format!(
                "harness `codex` was not run: its credential check could not complete ({step}); \
                 this is no billing refusal, and no prompt was sent"
            ),
            "{label}"
        );
        assert_eq!(
            report["fallback"]["fell_through"][0]["reason"], "spawn-error",
            "{label}: {report}"
        );
        assert!(
            !String::from_utf8_lossy(&output.stdout).contains(KEY),
            "{label}"
        );
        // A Codex turn started only for an entry whose own check passed.
        let ran = report["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|result| result["status"] == "ok")
            .count();
        assert_eq!(world.execs() - execs, ran, "{label}: {report}");
        assert_eq!(world.live_areas(), 0, "{label}");
        report
    };

    // The variant's key file is there, private, but cannot be read. A
    // process that reads it anyway (root) cannot meet this case.
    std::fs::write(&key_file, format!("OPENAI_API_KEY={KEY}\n")).unwrap();
    std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o000)).unwrap();
    std::fs::write(world.config(), &with_key_file).unwrap();
    if !readable_without_permission(&world) {
        let report = incomplete(
            "unreadable key file",
            &passing,
            "the file its key is read from could not be read",
        );
        // The next entry, whose key is its own, passed its check and ran.
        assert_eq!(report["fallback"]["ran"], "codex:later", "{report}");
        assert_eq!(report["results"][1]["status"], "ok", "{report}");
    }
    // The same file absent is missing evidence: `billing`, which no chain
    // passes.
    std::fs::remove_file(&key_file).unwrap();
    let output = world.run(&passing, &[], &["--format", "json"]);
    let ended = result(&output);
    assert_eq!(ended["failure_kind"], "billing", "{ended}");
    assert!(
        ended["error"]
            .as_str()
            .unwrap_or_default()
            .starts_with("billing: harness `codex` was not run"),
        "{ended}"
    );
    // Present, private and readable but not text: malformed evidence,
    // `billing`, never an incomplete read.
    std::fs::write(&key_file, [0xff, 0xfe, 0x00]).unwrap();
    std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let output = world.run(&passing, &[], &["--format", "json"]);
    assert_eq!(
        result(&output)["failure_kind"],
        "billing",
        "not text: {output:?}"
    );
    // Readable, the same file runs the turn.
    std::fs::write(&key_file, format!("OPENAI_API_KEY={KEY}\n")).unwrap();
    std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let output = world.run(&passing, &[], &["--format", "json"]);
    assert_eq!(result(&output)["status"], "ok", "{output:?}");

    // The provider's key check is never answered, for either entry.
    std::fs::write(world.config(), &config).unwrap();
    let report = incomplete(
        "unreachable key check",
        &KeyCheck::unreachable(),
        "the provider's key check got no answer",
    );
    assert_eq!(report["results"][1]["status"], "spawn-error", "{report}");
    // A key check the provider answers is a refusal unless it is a clean
    // 200: a 401, and a 200 whose body is cut short, each end `billing`.
    for (label, check) in [
        ("answered 401", KeyCheck::answering(401, "{}")),
        ("200 cut short", KeyCheck::cut_short(200)),
    ] {
        let output = world.run(&check, &[], &["--format", "json"]);
        assert_eq!(
            result(&output)["failure_kind"],
            "billing",
            "{label}: {output:?}"
        );
        assert!(
            !check.served().is_empty(),
            "{label}: the check was never asked"
        );
    }

    // The first entry's login binary cannot start at all.
    std::fs::write(world.config(), &unstartable).unwrap();
    incomplete(
        "login cannot start",
        &passing,
        "its login did not run to an exit",
    );
    std::fs::write(world.config(), &config).unwrap();
}

/// Whether this process reads a file whatever its mode (it runs as root),
/// so a case that makes a file unreadable cannot be met.
fn readable_without_permission(world: &World) -> bool {
    let probe = world.path("unreadable-probe");
    std::fs::write(&probe, "probe").unwrap();
    std::fs::set_permissions(&probe, std::fs::Permissions::from_mode(0o000)).unwrap();
    let read = std::fs::read(&probe).is_ok();
    std::fs::remove_file(&probe).unwrap();
    read
}

#[test]
fn print_command_plans_a_sealed_codex_turn_without_logging_in() {
    let world = World::new("planned");
    let passing = KeyCheck::answering(200, "{}");
    let output = world.run(&passing, &[], &["--print-command"]);
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("exec"));
    assert!(!world.path("logins.jsonl").exists());
    assert!(passing.served().is_empty());
    assert_eq!(world.execs(), 0);
    assert_eq!(world.live_areas(), 0);
}

#[test]
fn a_key_revoked_after_the_check_stops_the_turn_and_ends_billing() {
    // A captured real `codex exec` turn on a key the provider
    // refuses: retries naming 401 / invalid_api_key, then `turn.failed`.
    let capture = include_str!("fixtures/codex-invalid-key.stdout.jsonl");
    let world = World::new("revoked");
    let passing = KeyCheck::answering(200, "{}");
    // One line a second: the turn is stopped at the first 401, long before
    // the stream's end, so the mock never records that it completed.
    let streamed = world.path("streamed");
    let output = world.run(
        &passing,
        &[
            ("MOCK_STDOUT", capture),
            ("MOCK_STREAM_DELAY_MS", "1000"),
            ("MOCK_LOG_FILE", streamed.to_str().unwrap()),
        ],
        &["--format", "json"],
    );
    let ended = result(&output);
    assert_eq!(ended["failure_kind"], "billing", "{output:?}");
    assert_eq!(ended["status"], "nonzero");
    assert!(ended["duration_ms"].as_u64().unwrap() < 10_000, "{ended}");
    // The sealed report says why, naming the harness and what was found,
    // and quotes nothing of the provider's answer.
    let why = ended["error"].as_str().unwrap_or_default();
    assert!(
        why.contains("`codex`") && why.contains("refused the domain's key"),
        "{ended}"
    );
    assert!(!why.contains("sk-") && !why.contains("cf-ray"), "{ended}");
    let log = std::fs::read_to_string(&streamed).unwrap_or_default();
    assert!(!log.contains("COMPLETE"), "{log}");
    assert_eq!(world.execs(), 1);
    assert!(!world.path("later-spawned").exists());
    assert_eq!(world.live_areas(), 0);

    // A stream whose only word of the refusal is its closing `turn.failed`
    // ends `billing` on that event alone.
    let failed_only: String = capture
        .lines()
        .filter(|line| !line.starts_with(r#"{"type":"error""#))
        .map(|line| format!("{line}\n"))
        .collect();
    assert!(failed_only.contains(r#""type":"turn.failed""#));
    let output = world.run(
        &passing,
        &[("MOCK_STDOUT", &failed_only)],
        &["--format", "json"],
    );
    assert_eq!(result(&output)["failure_kind"], "billing", "{output:?}");

    // A refusal naming only the provider's `invalid_api_key` code, no status,
    // ends `billing` too.
    let coded_only = capture.replace("401", "4xx");
    assert!(coded_only.contains("invalid_api_key"));
    let output = world.run(
        &passing,
        &[("MOCK_STDOUT", &coded_only)],
        &["--format", "json"],
    );
    assert_eq!(result(&output)["failure_kind"], "billing", "{output:?}");

    // The same stream without a key failure runs to its end.
    let benign: String = capture
        .lines()
        .filter(|line| !line.contains("401"))
        .map(|line| format!("{line}\n"))
        .collect();
    let output = world.run(&passing, &[("MOCK_STDOUT", &benign)], &["--format", "json"]);
    assert_eq!(result(&output)["status"], "ok", "{output:?}");
}

#[test]
fn a_transport_retry_naming_a_port_that_holds_401_is_no_billing_refusal() {
    // Codex 0.179 retries a refused websocket upgrade with an `error` event
    // naming the model server's URL (these lines are its own, from a real turn
    // against a server without websockets). Its port is random: one holding the digits 401 once ended
    // a sealed turn `billing` with no reason given.
    let world = World::new("port401");
    let passing = KeyCheck::answering(200, "{}");
    for port in ["40123", "34015", "54017"] {
        let retry = format!(
            r#"{{"type":"error","message":"Reconnecting... 2/5 (unexpected status 404 Not Found: Unknown error, url: ws://127.0.0.1:{port}/v1/responses)"}}"#
        );
        let fallback = format!(
            r#"{{"type":"item.completed","item":{{"id":"item_0","type":"error","message":"Falling back from WebSockets to HTTPS transport. unexpected status 404 Not Found: Unknown error, url: ws://127.0.0.1:{port}/v1/responses","severity":"warning"}}}}"#
        );
        let stream = format!("{retry}\n{fallback}\n{TURN}");
        let output = world.run(&passing, &[("MOCK_STDOUT", &stream)], &["--format", "json"]);
        let ran = result(&output);
        assert_eq!(ran["status"], "ok", "port {port}: {ran}");
        assert_eq!(ran["failure_kind"], Value::Null, "port {port}: {ran}");
    }
}

#[test]
fn a_sealed_controlled_codex_turn_runs_its_own_app_server_on_the_sealed_home() {
    // A pooled app-server runs on the user's own Codex home, outside the
    // domain, so a sealed controlled turn starts one of its own instead.
    let world = World::new("control");
    let passing = KeyCheck::answering(200, "{}");
    let frames = world.path("frames.log");
    let calls = world.path("calls.jsonl");
    // llmlint: ignore-block[e2e_not_mocked] Only Codex is doubled: it refuses `app-server`'s hook-trust flag as 0.159.2 does, which the gate cannot run for real; real Codex is the skill-isolation real-Codex journey.
    let output = world.run(
        &passing,
        &[
            ("MOCK_CODEX_APP_SERVER_LOG", frames.to_str().unwrap()),
            ("MOCK_CODEX_COMPLETE_TURN", "1"),
            ("MOCK_ARGV_FILE", world.path("argv").to_str().unwrap()),
            ("MOCK_ENV_FILE", world.path("env.json").to_str().unwrap()),
            // A shell command the run grants nothing for: the sealed guard's
            // allowlist denies it, once its hook loads and is trusted.
            ("MOCK_CODEX_SHELL_CALLS", "ls"),
            ("MOCK_CODEX_SHELL_LOG", calls.to_str().unwrap()),
        ],
        &["--format", "json", "--control", "--session", "sealed-turn"],
    );
    // llmlint: ignore-end[e2e_not_mocked]
    let ran = result(&output);
    assert_eq!(ran["status"], "ok", "{output:?}");
    let argv = std::fs::read_to_string(world.path("argv")).unwrap();
    assert!(argv.lines().any(|arg| arg == "app-server"), "{argv}");
    assert!(!argv.contains("--listen"), "{argv}");
    // `codex app-server` refuses `exec`'s hook-trust flag (the stand-in, as
    // codex-cli 0.159.2, exits 2 on it): the hooks are enabled on the argv
    // and trusted on the thread instead.
    assert!(
        argv.lines().any(|arg| arg == "features.hooks=true"),
        "{argv}"
    );
    assert!(!argv.contains("--dangerously-bypass-hook-trust"), "{argv}");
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
    let call: Value =
        serde_json::from_str(std::fs::read_to_string(&calls).unwrap().trim()).unwrap();
    assert_eq!(call["denied"], true, "the sealed guard never ran: {call}");
    let env: Value =
        serde_json::from_str(&std::fs::read_to_string(world.path("env.json")).unwrap()).unwrap();
    let live = world.root().canonicalize().unwrap().join("live");
    assert!(
        env["CODEX_HOME"]
            .as_str()
            .unwrap()
            .starts_with(live.to_str().unwrap()),
        "{env}"
    );
    assert!(std::fs::read_to_string(&frames)
        .unwrap()
        .contains("turn/start"));
}

#[test]
fn a_key_rejected_inside_a_controlled_turn_stops_it_and_ends_billing() {
    // The app-server reports a refused key as an `error` notification while
    // Codex keeps retrying; the turn is held open, so only the gate ends it.
    let world = World::new("control-revoked");
    let passing = KeyCheck::answering(200, "{}");
    let frames = world.path("frames.log");
    let output = world.run(
        &passing,
        &[
            ("MOCK_CODEX_APP_SERVER_LOG", frames.to_str().unwrap()),
            ("MOCK_CODEX_KEY_REJECTED", "1"),
        ],
        &["--format", "json", "--control", "--session", "revoked-turn"],
    );
    let ended = result(&output);
    assert_eq!(ended["failure_kind"], "billing", "{output:?}");
    assert_eq!(ended["status"], "nonzero", "{ended}");
    assert!(ended["duration_ms"].as_u64().unwrap() < 30_000, "{ended}");
    assert!(std::fs::read_to_string(&frames)
        .unwrap()
        .contains("KEY_REJECTED"));
    assert!(!world.path("later-spawned").exists());
    assert_eq!(world.live_areas(), 0);
}

/// Every file under `path`, with its content.
fn listing(path: &Path) -> std::collections::BTreeMap<PathBuf, String> {
    let mut found = std::collections::BTreeMap::new();
    for entry in std::fs::read_dir(path).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() && !path.is_symlink() {
            found.extend(listing(&path));
        } else {
            let content =
                String::from_utf8_lossy(&std::fs::read(&path).unwrap_or_default()).into_owned();
            found.insert(path, content);
        }
    }
    found
}

#[test]
fn what_a_codex_preflight_prints_stays_in_the_domain_record() {
    let world = World::new("canaries");
    // The key check's client writes a canary to stderr before it runs, so
    // its stderr is a channel this journey can watch.
    // llmlint: ignore-block[e2e_not_mocked] This journey watches the key check's stderr for a canary, and the real curl run `--silent` against a real stub writes none; this wrapper only prepends one line and then execs the real curl, which still makes the real request the stub answers.
    let client = world.path("client");
    std::fs::create_dir(&client).unwrap();
    let real =
        String::from_utf8(Command::new("which").arg("curl").output().unwrap().stdout).unwrap();
    let wrapper = client.join("curl");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\necho \"$CHECK_STDERR_CANARY\" >&2\nexec '{}' \"$@\"\n",
            real.trim()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    // llmlint: ignore-end[e2e_not_mocked]
    let path = format!(
        "{}:{}",
        client.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let passing = KeyCheck::answering(200, "passing-check-stdout-canary");
    let failing = KeyCheck::answering(401, "failing-check-stdout-canary");
    let mut canaries = Vec::new();
    let before = listing(&world.dir);
    for (phase, check) in [("passing", &passing), ("failing", &failing)] {
        let phased = |channel: &str| format!("{phase}-{channel}-canary");
        canaries.extend(
            [
                "login-stdout",
                "login-stderr",
                "check-stdout",
                "check-stderr",
            ]
            .map(phased),
        );
        for (format, stream) in [
            ("json", "--no-stream"),
            ("text", "--no-stream"),
            ("json", "--stream"),
            ("text", "--stream"),
        ] {
            let output = world.run(
                check,
                &[
                    ("PATH", &path),
                    ("MOCK_CODEX_LOGIN_STDOUT", &phased("login-stdout")),
                    ("MOCK_CODEX_LOGIN_STDERR", &phased("login-stderr")),
                    ("CHECK_STDERR_CANARY", &phased("check-stderr")),
                ],
                &["--format", format, stream],
            );
            assert_eq!(output.status.success(), phase == "passing", "{output:?}");
            let outward = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(!outward.contains("canary"), "CLI leaked: {outward}");
            if format == "json" && stream == "--no-stream" {
                let kind = &result(&output)["failure_kind"];
                assert_eq!(kind.is_null(), phase == "passing", "{output:?}");
            }
        }
    }
    // The library's refusal names nothing it saw either.
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "codex_preflight_library_child"])
        .env("CODEX_CHILD_CONFIG", world.config())
        .env("ONEHARNESS_CODEX_KEY_CHECK_URL", &failing.url)
        .env("PATH", &path)
        .env("MOCK_CODEX_LOGIN_STDOUT", "library-login-stdout-canary")
        .env("MOCK_CODEX_LOGIN_STDERR", "library-login-stderr-canary")
        .env("CHECK_STDERR_CANARY", "library-check-stderr-canary")
        .env("TMPDIR", world.path("tmp"))
        .env_remove("OPENAI_API_KEY")
        .output()
        .unwrap();
    assert!(child.status.success(), "{child:?}");
    let refusal = std::fs::read_to_string(world.path("library-error")).unwrap();
    assert!(!refusal.contains("canary"), "{refusal}");
    // Outside the root, only shared history and its pointer changed, and no
    // file anywhere outside it holds a canary.
    for (file, content) in listing(&world.dir) {
        if file.starts_with(world.root()) {
            assert!(!content.contains("canary"), "{} holds one", file.display());
            continue;
        }
        if before.get(&file) != Some(&content) {
            assert!(
                file.starts_with(world.path("shared"))
                    || file == world.path("library-error")
                    || file == world.path("execs")
                    || file == world.path("logins.jsonl")
                    || file.to_string_lossy().ends_with(".profraw"),
                "{} changed",
                file.display()
            );
        }
        assert!(!content.contains("canary"), "{} leaked", file.display());
    }
    assert_eq!(world.live_areas(), 0);
    // Every canary reads back, with the key, from the runs' sealed records.
    let pointers = std::fs::read_to_string(world.path("shared/pointer")).unwrap();
    let mut records = String::new();
    for line in pointers.lines() {
        let pointer: Value = serde_json::from_str(line).unwrap();
        assert_eq!(pointer["domain"], "sealed");
        let shown = world
            .cli()
            .args(["history", "show", "--domain", "sealed"])
            .arg(pointer["history_id"].as_str().unwrap())
            .arg("--config")
            .arg(world.config())
            .env("ONEHARNESS_DOMAIN", "sealed")
            .output()
            .unwrap();
        assert!(shown.status.success(), "{shown:?}");
        records.push_str(&String::from_utf8(shown.stdout).unwrap());
    }
    for canary in &canaries {
        assert!(
            records.contains(canary.as_str()),
            "the records lack {canary}"
        );
    }
}

/// The library half of the canary journey: `domain::billing::prepare` of a
/// Codex variant whose key check refuses, its error written beside the config.
#[test]
#[ignore = "spawned by what_a_codex_preflight_prints_stays_in_the_domain_record"]
fn codex_preflight_library_child() {
    use oneharness_core::domain::{billing::prepare, config::parse};
    use oneharness_core::io::confidentiality::Domain;
    let Some(path) = std::env::var_os("CODEX_CHILD_CONFIG") else {
        return;
    };
    let path = PathBuf::from(path);
    let config = parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let domain = Domain::from_config(&config).unwrap().unwrap();
    let live = domain.open_live("library").unwrap();
    let error = prepare(&domain, "codex:api-key", &live, true).unwrap_err();
    live.close().unwrap();
    std::fs::write(
        path.with_file_name("library-error"),
        format!("{error} {error:?}"),
    )
    .unwrap();
}
