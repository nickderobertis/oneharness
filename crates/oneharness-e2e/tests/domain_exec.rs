//! Domain journeys for `oneharness domain exec`: a person's command run inside
//! a domain by the real CLI, the sealed mock-harness runs it starts, and the
//! live-history export it makes from inside the area.

use oneharness_core::io::scratch::ScratchDir;
use serde_json::Value;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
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

/// The `sh` text that writes this process's environment to the file `to`,
/// one `NAME=value` a line. On Windows that is `cmd /c set`: Git for
/// Windows' `sh` shows `HOME`, `TMPDIR` and their like in its own `/c/…`
/// spelling, and hands the Windows spelling only to a Windows program.
fn record_env(to: &Path) -> String {
    if cfg!(windows) {
        format!("cmd /c set > '{}'", to.display())
    } else {
        format!("env > '{}'", to.display())
    }
}

/// The `initialize` account a sealed `api-key` run accepts.
const VERIFIED_ACCOUNT: &str =
    r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#;

/// Native Windows, where a sealed Claude Code turn is refused before spawn
/// (Claude Code has no sandbox there): the runs a command makes inside the
/// domain are sealed Codex turns there, and a Claude Code session is refused.
const NATIVE_WINDOWS: bool = cfg!(windows);

/// The cleared variant the domain's sealed runs start.
const VEHICLE: &str = if NATIVE_WINDOWS {
    "codex:api-key"
} else {
    "claude-code:api-key"
};

/// A captured real `codex exec --json` turn billed by a stored API key.
const CODEX_TURN: &str = include_str!("fixtures/codex-api-key.stdout.jsonl");

struct World {
    dir: ScratchDir,
}

impl World {
    fn new(tag: &str) -> World {
        let dir =
            ScratchDir::under(&oneharness_e2e::short_temp_root(), &format!("dx-{tag}")).unwrap();
        let world = World { dir };
        // The check of the `live` kind records the ids it was handed, and
        // whether it could read each one's sealed session.
        let check = world.script(
            "ids-check",
            &format!(
                r#"input=$(cat)
for id in $(printf %s "$input" | sed -n 's/.*"history_ids":\[\([^]]*\)\].*/\1/p' | tr -d '"' | tr ',' ' '); do
  if '{oh}' history show --domain priv "$id" --config '{cfg}' > /dev/null 2>&1; then
    echo "$id read" >> '{seen}'
  else
    echo "$id unread" >> '{seen}'
  fi
done"#,
                oh = binary("oneharness").display(),
                cfg = world.config().display(),
                seen = world.path("seen").display(),
            ),
        );
        // llmlint: ignore-block[e2e_not_mocked] This node's acceptance criteria call for sealed mock-harness runs inside the live area: the paid, authenticated Claude Code cannot run in the deterministic gate, so only that subprocess is replaced, through the variant's `bin`, and the built `oneharness` and every file are real.
        std::fs::write(
            world.config(),
            format!(
                r#"
harnesses = ["{vehicle}"]
history = true
history_dir = '{shared}'
[domains.priv]
root = '{root}'
key = {{ file = '{key}' }}
billing = "api-key"
[[domains.priv.export.live]]
name = "ids"
command = ['{check}']
[harness.claude-code.variant.api-key]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["priv"]
env = {{ ANTHROPIC_API_KEY = "variant-key" }}
[harness.claude-code.variant.keyless]
billing = "api-key"
cleared_domains = ["priv"]
[harness.claude-code.variant.subscription]
billing = "subscription"
[harness.codex.variant.api-key]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["priv"]
env = {{ OPENAI_API_KEY = "openai-variant-key" }}
[harness.codex.variant.keyless]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["priv"]
[env]
LLVM_PROFILE_FILE = '{profile}'
"#,
                vehicle = VEHICLE,
                shared = world.path("shared").display(),
                root = world.root().display(),
                key = world.path("key").display(),
                check = check.display(),
                mock = binary("oneharness-mock-harness").display(),
                // A stopped mock never flushes its coverage profile; keep it
                // out of the target directory's merge.
                profile = world.path("killed-mock-%p.profraw").display(),
            ),
        )
        .unwrap();
        // llmlint: ignore-end[e2e_not_mocked]
        let initialized = world
            .cli()
            .args(["domain", "init", "priv", "--json", "--config"])
            .arg(world.config())
            .output()
            .unwrap();
        assert!(initialized.status.success(), "{initialized:?}");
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

    fn script(&self, name: &str, body: &str) -> PathBuf {
        oneharness_e2e::sh_fixture(&self.path(name), body)
    }

    fn cli(&self) -> Command {
        let mut command = Command::new(binary("oneharness"));
        for (key, _) in std::env::vars_os() {
            let key = key.to_string_lossy();
            if key.starts_with("ONEHARNESS_") || key.starts_with("MOCK_") {
                command.env_remove(&*key);
            }
        }
        // An ambient key or Codex home must never reach a sealed preflight:
        // every key a journey bills is one it names.
        for name in ["ANTHROPIC_API_KEY", "OPENAI_API_KEY", "CODEX_HOME"] {
            command.env_remove(name);
        }
        command
            .current_dir(&*self.dir)
            .env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION)
            // Git for Windows' `sh` hands a `/`-led argument to a Windows
            // program as written, not as a path it rewrites.
            .env("MSYS_NO_PATHCONV", "1");
        command
    }

    /// `oneharness domain exec priv <extra> -- <command>`.
    fn exec(&self, extra: &[&str], command: &[&Path], envs: &[(&str, &str)]) -> Output {
        self.cli()
            .args(["domain", "exec", "priv", "--config"])
            .arg(self.config())
            .args(extra)
            .arg("--")
            .args(command)
            .envs(envs.iter().copied())
            .output()
            .unwrap()
    }

    /// `exec` nested inside the live area an enclosing `domain exec priv`
    /// opens, started from its `work` directory, as a `--harness` session
    /// must be. `envs` are set on the nested exec alone, past the enclosing
    /// one's sealed environment, so what the nested exec scrubs is its own.
    fn exec_in_area(&self, extra: &[&str], command: &[&Path], envs: &[(&str, &str)]) -> Output {
        self.cli()
            .args(["domain", "exec", "priv", "--config"])
            .arg(self.config())
            .arg("--")
            .arg(oneharness_e2e::sh())
            .args([
                "-c",
                r#"cd "$_ONEHARNESS_DOMAIN_LIVE/work" && exec "$@""#,
                "sh",
                "env",
            ])
            .args(envs.iter().map(|(key, value)| format!("{key}={value}")))
            .arg(binary("oneharness"))
            .args(["domain", "exec", "priv", "--config"])
            .arg(self.config())
            .args(extra)
            .arg("--")
            .args(command)
            .output()
            .unwrap()
    }

    /// How many live areas the domain root still holds.
    fn live_areas(&self) -> usize {
        std::fs::read_dir(self.root().join("live")).map_or(0, Iterator::count)
    }

    fn lines(&self, name: &str) -> Vec<String> {
        std::fs::read_to_string(self.path(name))
            .unwrap_or_else(|error| panic!("{name} was not written: {error}"))
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// The environment a fixture recorded with `env > <name>`.
    fn recorded_env(&self, name: &str) -> std::collections::BTreeMap<String, String> {
        self.lines(name)
            .iter()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }
}

/// A local stand-in for the provider's prompt-less key check answering every
/// request 200, for as long as the test process lives.
fn key_check_always_200() -> String {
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

/// A local stand-in for the provider's prompt-less key check: it answers one
/// request with `status`, or nothing listens at all when `status` is `None`.
/// Returns the URL, and what the one request it served carried.
fn key_check(status: Option<u16>) -> (String, Option<std::thread::JoinHandle<String>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/models", listener.local_addr().unwrap());
    let Some(status) = status else {
        return (url, None);
    };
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
            "HTTP/1.1 {status} Reply\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        )
        .unwrap();
        String::from_utf8_lossy(&request).to_ascii_lowercase()
    });
    (url, Some(served))
}

#[test]
fn exec_runs_a_command_sealed_and_its_runs_and_export_share_its_live_area() {
    let world = World::new("journey");
    let oh = binary("oneharness");
    let transcript = concat!(
        "{\"type\":\"system\",\"subtype\":\"init\",\"apiKeySource\":\"ANTHROPIC_API_KEY\",\"session_id\":\"s\"}\n",
        "{\"type\":\"result\",\"result\":\"a sealed reply\",\"session_id\":\"s\"}\n"
    );
    let inner = world.script(
        "inner",
        &format!(
            r#"set -e
{record_env}
cd "$_ONEHARNESS_DOMAIN_LIVE/work"
for turn in 1 2; do
  '{oh}' run --config '{cfg}' --prompt "turn $turn" --timeout 30 --format json > /dev/null
done
test -d "$_ONEHARNESS_DOMAIN_LIVE" && echo kept > '{kept}'
cp "$_ONEHARNESS_DOMAIN_LIVE/history-ids" '{ledger}'
first=$(head -n 1 '{ledger}')
printf '{{"content":{{"text":"fine"}},"history_ids":["input-own","%s","input-own"]}}' "$first" > '{input}'
'{oh}' domain export --domain priv --kind live --input '{input}' --live-history --json --config '{cfg}' > '{verdict}'
exit 7"#,
            oh = oh.display(),
            cfg = world.config().display(),
            record_env = record_env(&world.path("exec-env")),
            kept = world.path("kept").display(),
            ledger = world.path("ledger").display(),
            input = world.path("input.json").display(),
            verdict = world.path("verdict.json").display(),
        ),
    );
    let nested_env = world.path("nested-env.json");
    let checked = key_check_always_200();
    let mut envs = vec![
        ("MOCK_ENV_FILE", nested_env.to_str().unwrap()),
        ("CODEX_API_KEY", "scrubbed-marker"),
        ("OPENAI_BASE_URL", "scrubbed-marker"),
    ];
    if NATIVE_WINDOWS {
        envs.extend([
            ("MOCK_STDOUT", CODEX_TURN),
            ("ONEHARNESS_CODEX_KEY_CHECK_URL", checked.as_str()),
        ]);
    } else {
        envs.extend([
            ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
            ("MOCK_STDOUT", transcript),
        ]);
    }
    let output = world.exec(&[], &[&inner], &envs);
    // The command's own exit status is exec's.
    assert_eq!(output.status.code(), Some(7), "{output:?}");

    // The sealed environment: the domain, and every routed directory inside
    // one live area under the root, with the scrubbed variables gone.
    let env = world.recorded_env("exec-env");
    let area = PathBuf::from(&env["_ONEHARNESS_DOMAIN_LIVE"]);
    // Both sides resolved, as each platform spells a resolved path its own way.
    assert_eq!(
        area.parent().unwrap().canonicalize().unwrap(),
        world.root().join("live").canonicalize().unwrap()
    );
    assert_eq!(env["ONEHARNESS_DOMAIN"], "priv");
    assert_eq!(Path::new(&env["TMPDIR"]), area.join("tmp"));
    for routed in [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
    ] {
        assert!(Path::new(&env[routed]).starts_with(&area), "{routed}");
    }
    assert!(!env.contains_key("CODEX_API_KEY") && !env.contains_key("OPENAI_BASE_URL"));

    // A nested run used that area and left it in place for the command...
    let nested: Value =
        serde_json::from_str(&std::fs::read_to_string(&nested_env).unwrap()).unwrap();
    assert_eq!(
        nested["_ONEHARNESS_DOMAIN_LIVE"],
        env["_ONEHARNESS_DOMAIN_LIVE"]
    );
    if NATIVE_WINDOWS {
        assert_eq!(nested["OPENAI_API_KEY"], "openai-variant-key");
    } else {
        assert_eq!(nested["ANTHROPIC_API_KEY"], "variant-key");
    }
    assert_eq!(world.lines("kept"), ["kept"]);
    // ...and exec removed it when the command exited.
    assert_eq!(world.live_areas(), 0);

    // Both runs' history ids were in the ledger, and `--live-history` handed
    // the check those and the input's own, each once.
    let ledger = world.lines("ledger");
    assert_eq!(ledger.len(), 2, "{ledger:?}");
    assert_ne!(ledger[0], ledger[1]);
    assert_eq!(
        world.lines("seen"),
        [
            "input-own unread".to_string(),
            format!("{} read", ledger[0]),
            format!("{} read", ledger[1]),
        ]
    );
    let verdict: Value =
        serde_json::from_str(&std::fs::read_to_string(world.path("verdict.json")).unwrap())
            .unwrap();
    assert_eq!(verdict["verdict"], "pass");

    // A command that cannot be started is an error, with no area left open.
    let missing = world.exec(&[], &[&world.path("no-such-command")], &[]);
    assert_eq!(missing.status.code(), Some(2), "{missing:?}");
    assert_eq!(world.live_areas(), 0);
}

/// The command is the caller's own: it reads exec's stdin, writes to exec's
/// stdout and stderr, and starts in the caller's directory, not the domain's.
#[test]
fn exec_hands_its_command_the_callers_streams_and_directory() {
    let world = World::new("streams");
    let caller = world.path("caller");
    std::fs::create_dir(&caller).unwrap();
    let command = world.script(
        "streams",
        &format!(
            r#"read -r line
echo "out:$line"
echo "err:$line" >&2
{pwd}"#,
            // Windows' `cmd` names the directory as Windows does; `sh` its own way.
            pwd = if cfg!(windows) { "cmd /c cd" } else { "pwd -P" }
        ),
    );
    let mut exec = world.cli();
    exec.current_dir(&caller)
        .args(["domain", "exec", "priv", "--config"])
        .arg(world.config())
        .arg("--")
        .arg(&command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = exec.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"stdin-marker\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let (echoed, directory) = stdout.split_once('\n').unwrap();
    assert_eq!(echoed, "out:stdin-marker");
    assert_eq!(
        Path::new(directory.trim_end()).canonicalize().unwrap(),
        caller.canonicalize().unwrap(),
        "{stdout}"
    );
    assert!(String::from_utf8(output.stderr)
        .unwrap()
        .contains("err:stdin-marker\n"));
    assert_eq!(world.live_areas(), 0);
}

/// Exec starts nothing it could not keep sealed, and never reports a command's
/// exit as its own once the area it ran in could not be removed.
#[test]
fn exec_refuses_without_its_key_or_live_area_and_fails_an_area_it_cannot_close() {
    let world = World::new("refusals");
    let started = world.path("started");
    let command = world.script("marker", &format!("echo run >> '{}'", started.display()));
    let refused = |output: Output, case: &str| {
        assert_eq!(output.status.code(), Some(2), "{case}: {output:?}");
        assert!(!started.exists(), "{case}: the command ran");
    };

    let key = world.path("key");
    let moved = world.path("key.moved");
    std::fs::rename(&key, &moved).unwrap();
    refused(world.exec(&[], &[&command], &[]), "no key");
    assert_eq!(world.live_areas(), 0);
    std::fs::rename(&moved, &key).unwrap();

    let live = world.root().join("live");
    let _ = std::fs::remove_dir_all(&live);
    std::fs::write(&live, "in the way").unwrap();
    refused(world.exec(&[], &[&command], &[]), "no live area");
    std::fs::remove_file(&live).unwrap();

    // The command leaves a directory in its area that cannot be emptied.
    // Unix makes the directory read-only. Windows lets a file go when either
    // the file grants DELETE or its directory grants delete-child, and the
    // owner-only live area grants the owner both, so everyone is denied both:
    // DELETE on the file and delete-child on the directory holding it.
    let lock = if cfg!(windows) {
        r#"icacls "$_ONEHARNESS_DOMAIN_LIVE/locked/file" /deny '*S-1-1-0:(DE)' > /dev/null && icacls "$_ONEHARNESS_DOMAIN_LIVE/locked" /deny '*S-1-1-0:(DC)' > /dev/null"#
    } else {
        r#"chmod 500 "$_ONEHARNESS_DOMAIN_LIVE/locked""#
    };
    let locking = world.script(
        "locking",
        &format!(
            r#"mkdir "$_ONEHARNESS_DOMAIN_LIVE/locked" && touch "$_ONEHARNESS_DOMAIN_LIVE/locked/file" && {lock}"#
        ),
    );
    let output = world.exec(&[], &[&locking], &[]);
    let areas: Vec<_> = std::fs::read_dir(&live)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    for area in &areas {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(area.join("locked"), std::fs::Permissions::from_mode(0o700))
                .unwrap();
        }
        #[cfg(windows)]
        {
            for locked in [area.join("locked"), area.join("locked").join("file")] {
                let unlocked = Command::new("icacls")
                    .arg(&locked)
                    .args(["/remove:d", "*S-1-1-0"])
                    .output()
                    .unwrap();
                assert!(unlocked.status.success(), "{unlocked:?}");
            }
        }
    }
    assert_eq!(areas.len(), 1, "{output:?}");
    assert_eq!(output.status.code(), Some(2), "{output:?}");
}

#[test]
fn exec_with_a_harness_verifies_its_billing_before_the_command_starts() {
    let world = World::new("harness");
    let claude = world.script(
        "claude",
        &format!(
            "{}\nls -A \"$CLAUDE_CONFIG_DIR\" > '{}'",
            record_env(&world.path("claude-env")),
            world.path("config-entries").display()
        ),
    );
    let ambient = [
        ("CLAUDE_CODE_OAUTH_TOKEN", "scrubbed-marker"),
        ("ANTHROPIC_AUTH_TOKEN", "scrubbed-marker"),
    ];

    // On native Windows a Claude Code session is refused before its billing
    // is checked or the command starts, for the sandbox it does not have
    // there; a variant the domain does not clear is still a usage error.
    if NATIVE_WINDOWS {
        let (url, _) = key_check(None);
        let mut envs = ambient.to_vec();
        envs.push(("ONEHARNESS_ANTHROPIC_KEY_CHECK_URL", &url));
        for variant in ["claude-code:api-key", "claude-code:keyless"] {
            let refused = world.exec_in_area(&["--harness", variant], &[&claude], &envs);
            assert_eq!(refused.status.code(), Some(2), "{variant}: {refused:?}");
            assert!(
                String::from_utf8_lossy(&refused.stderr)
                    .contains(oneharness_core::domain::sandbox::CLAUDE_WINDOWS_REFUSAL),
                "{variant}: {refused:?}"
            );
        }
        for variant in ["claude-code:subscription", "claude-code:undeclared"] {
            let refused = world.exec_in_area(&["--harness", variant], &[&claude], &envs);
            assert_eq!(refused.status.code(), Some(2), "{variant}: {refused:?}");
        }
        assert!(!world.path("claude-env").exists());
        assert_eq!(world.live_areas(), 0);
        return;
    }

    // The key check answers 200: the stand-in runs with the variant's key and
    // a configuration directory of its own.
    let (url, served) = key_check(Some(200));
    let mut envs = ambient.to_vec();
    envs.push(("ONEHARNESS_ANTHROPIC_KEY_CHECK_URL", &url));
    let output = world.exec_in_area(&["--harness", "claude-code:api-key"], &[&claude], &envs);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(served
        .unwrap()
        .join()
        .unwrap()
        .contains("x-api-key: variant-key"));
    let env = world.recorded_env("claude-env");
    let area = PathBuf::from(&env["_ONEHARNESS_DOMAIN_LIVE"]);
    assert_eq!(env["ANTHROPIC_API_KEY"], "variant-key");
    assert!(Path::new(&env["CLAUDE_CONFIG_DIR"]).starts_with(area.join("harness")));
    // The fresh configuration directory holds only the session's sealed
    // settings (its sandbox and allowlist).
    assert_eq!(world.lines("config-entries"), ["settings.json"]);
    for scrubbed in oneharness_core::io::billing::SCRUBBED_ENV {
        assert!(!env.contains_key(scrubbed), "{scrubbed}");
    }
    assert_eq!(world.live_areas(), 0);
    std::fs::remove_file(world.path("claude-env")).unwrap();

    // A variant the domain does not clear on its billing is a usage error.
    for variant in ["claude-code:subscription", "claude-code:undeclared"] {
        let refused = world.exec_in_area(&["--harness", variant], &[&claude], &envs);
        assert_eq!(refused.status.code(), Some(2), "{variant}: {refused:?}");
    }

    // A missing key, a refused key and an unreachable key check each end
    // `billing`, with the stand-in never started.
    let (refusing, refused) = key_check(Some(401));
    let (unreachable, _) = key_check(None);
    for (variant, url) in [
        ("claude-code:keyless", &url),
        ("claude-code:api-key", &refusing),
        ("claude-code:api-key", &unreachable),
    ] {
        let mut envs = ambient.to_vec();
        envs.push(("ONEHARNESS_ANTHROPIC_KEY_CHECK_URL", url));
        let output = world.exec_in_area(&["--harness", variant], &[&claude], &envs);
        assert_eq!(output.status.code(), Some(1), "{variant} {url}: {output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("billing"));
    }
    refused.unwrap().join().unwrap();
    assert!(!world.path("claude-env").exists());
    assert_eq!(world.live_areas(), 0);
}

#[test]
fn exec_with_codex_logs_its_key_in_and_checks_it_before_the_command_starts() {
    let world = World::new("codex");
    let codex = world.script(
        "codex",
        &format!(
            "{}\nls -A \"$CODEX_HOME\" > '{}'\ncat \"$CODEX_HOME/auth.json\" > '{}'",
            record_env(&world.path("codex-env")),
            world.path("home-entries").display(),
            world.path("auth.json").display()
        ),
    );
    let ambient = [
        ("CODEX_API_KEY", "scrubbed-marker"),
        ("CODEX_ACCESS_TOKEN", "scrubbed-marker"),
        ("OPENAI_BASE_URL", "scrubbed-marker"),
    ];
    let logins = world.path("logins.jsonl");

    // The key check answers 200 for the key the login stored: the stand-in
    // runs with the variant's key, logged into a Codex home of its own.
    let (url, served) = key_check(Some(200));
    let mut envs = ambient.to_vec();
    envs.push(("ONEHARNESS_CODEX_KEY_CHECK_URL", &url));
    envs.push(("MOCK_CODEX_LOGIN_LOG", logins.to_str().unwrap()));
    let output = world.exec_in_area(&["--harness", "codex:api-key"], &[&codex], &envs);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(served
        .unwrap()
        .join()
        .unwrap()
        .contains("authorization: bearer openai-variant-key"));
    let env = world.recorded_env("codex-env");
    let area = PathBuf::from(&env["_ONEHARNESS_DOMAIN_LIVE"]);
    assert_eq!(env["OPENAI_API_KEY"], "openai-variant-key");
    assert!(Path::new(&env["CODEX_HOME"]).starts_with(area.join("harness")));
    // The login, the config with its sandbox section, and the guard hook.
    assert_eq!(
        world.lines("home-entries"),
        ["auth.json", "config.toml", "hooks.json"]
    );
    let auth: Value = serde_json::from_str(&world.lines("auth.json")[0]).unwrap();
    assert_eq!(auth["auth_mode"], "apikey");
    assert_eq!(auth["OPENAI_API_KEY"], "openai-variant-key");
    for scrubbed in oneharness_core::io::billing::SCRUBBED_ENV {
        assert!(!env.contains_key(scrubbed), "{scrubbed}");
    }
    // The key reached the login on stdin, never its argv.
    let login = std::fs::read_to_string(&logins).unwrap();
    assert_eq!(login.lines().count(), 1, "{login}");
    assert!(login.contains("--with-api-key") && !login.contains("openai-variant-key"));
    assert_eq!(world.live_areas(), 0);
    std::fs::remove_file(world.path("codex-env")).unwrap();

    // A missing key, a refused key and an unreachable key check each end
    // `billing`, with the stand-in never started.
    let (refusing, refused) = key_check(Some(401));
    let (unreachable, _) = key_check(None);
    for (variant, url) in [
        ("codex:keyless", &url),
        ("codex:api-key", &refusing),
        ("codex:api-key", &unreachable),
    ] {
        let mut envs = ambient.to_vec();
        envs.push(("ONEHARNESS_CODEX_KEY_CHECK_URL", url));
        let output = world.exec_in_area(&["--harness", variant], &[&codex], &envs);
        assert_eq!(output.status.code(), Some(1), "{variant} {url}: {output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("billing"));
    }
    assert!(refused
        .unwrap()
        .join()
        .unwrap()
        .contains("authorization: bearer openai-variant-key"));
    assert!(!world.path("codex-env").exists());
    assert_eq!(world.live_areas(), 0);
}

/// Unix alone: the stop is a `SIGTERM` sent by pid, which Windows has no
/// counterpart of to send one process (its console control events reach a
/// whole console process group, this test's runner among them).
#[cfg(unix)]
#[test]
fn exec_stopped_by_a_signal_ends_its_command_and_closes_the_live_area() {
    let world = World::new("signal");
    let started = world.path("started");
    let waiting = world.script(
        "waiting",
        &format!("echo started > '{}'\nexec sleep 60", started.display()),
    );
    let mut exec = world
        .cli()
        .args(["domain", "exec", "priv", "--config"])
        .arg(world.config())
        .arg("--")
        .arg(&waiting)
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !started.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "the command never started"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(world.live_areas(), 1);
    // The stop is asked of exec alone, by the pid this test started.
    let asked = Command::new("kill")
        .args(["-TERM", &exec.id().to_string()])
        .status()
        .unwrap();
    assert!(asked.success());
    // The command was ended by the signal exec passed on, and the area is gone.
    assert_eq!(exec.wait().unwrap().code(), Some(128 + 15));
    assert_eq!(world.live_areas(), 0);
}
