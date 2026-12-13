//! Domain journeys for a sealed turn's harness sandbox, allowlist and clean
//! configuration: what the built `oneharness` hands Claude Code and Codex
//! (settings, argv, home and configuration directory) when a run or a
//! `domain exec --harness` session is sealed, what it refuses before anything
//! spawns, and how a turn whose sandbox cannot run ends.
//!
//! Each harness process is the repository's mock harness at the variant's
//! `bin` seam, recording what it was handed (`MOCK_SEALED_RECORD`): the paid,
//! authenticated CLIs cannot run in the deterministic gate. The real CLIs'
//! own discovery is proven by the `skill-isolation` target.
//!
//! Every journey runs on Linux, macOS and Windows alike, each asserting the
//! outcome its platform is meant to produce. A sealed Claude Code turn is
//! refused before spawn on native Windows, where Claude Code has no sandbox,
//! so a journey about one runs it only elsewhere; the refusal's own journey
//! proves it. The shared domain grants a command only on Linux and macOS
//! (`grant::PROVEN_PLATFORM`), where both harnesses hold it; the grant's own
//! journey proves sealed Codex holds it on Windows too.

use oneharness_core::io::scratch::ScratchDir;
use serde_json::{json, Value};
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

/// Whether the shared fixture config grants the canary executable, written
/// as a POSIX absolute path: not on native Windows, where a sealed Claude
/// Code turn is refused before it spawns and a sealed Codex grant spells its
/// executable by drive-letter path (`domain_exec_portable.rs`).
const FIXTURE_GRANTS_CANARY: bool = !NATIVE_WINDOWS;

/// Whether this build runs on native Windows, where a sealed Claude Code turn
/// is refused before spawn (Claude Code has no sandbox there) and sealed
/// Codex is what runs. Every platform switch in this file reads this one
/// constant, so the Windows outcomes can be simulated on another host.
const NATIVE_WINDOWS: bool = cfg!(windows);

/// The `initialize` account a sealed `api-key` Claude Code run accepts.
const VERIFIED_ACCOUNT: &str =
    r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#;
/// A captured real `codex exec --json` turn billed by a stored API key.
const CODEX_TURN: &str = include_str!("fixtures/codex-api-key.stdout.jsonl");
/// Claude Code 2.1.337's own refusal when `sandbox.failIfUnavailable` finds
/// no sandbox (bubblewrap and socat missing), captured on Linux.
const CLAUDE_SANDBOX_UNAVAILABLE: &str =
    include_str!("fixtures/claude-sandbox-unavailable.stdout.jsonl");
/// The granted executable every allowlist here names.
const CANARY: &str = "/opt/sealed/canary";
/// Text that appears in every canary the fake homes hold, and nowhere else.
const CANARY_MARK: &str = "USER-LEVEL-CANARY";

/// A local stand-in for a provider's prompt-less key check: every request
/// answers 200. It lives as long as the test process.
fn key_check() -> String {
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

struct World {
    dir: ScratchDir,
    key_check: String,
}

impl World {
    /// One `api-key` domain declaring two skills and a shared file, whose
    /// cleared Claude Code and Codex variants (and a later twin of each a
    /// `sandbox` end must never fall through to) are the mock harness. The
    /// fake `HOME` and `USERPROFILE` each hold a canary skill, instruction file
    /// and MCP server for every harness, and `HOME` a git identity.
    fn new(tag: &str) -> World {
        let dir =
            ScratchDir::under(&oneharness_e2e::short_temp_root(), &format!("ds-{tag}")).unwrap();
        let world = World {
            dir,
            key_check: key_check(),
        };
        for sub in ["shared", "tmp", "outside"] {
            std::fs::create_dir_all(world.path(sub)).unwrap();
        }
        for (skill, extra) in [("domain-one", None), ("domain-two", Some("notes/more.md"))] {
            let skill_dir = world.path(&format!("skills/{skill}"));
            std::fs::create_dir_all(&skill_dir).unwrap();
            std::fs::write(
                skill_dir.join("SKILL.md"),
                format!("---\nname: {skill}\ndescription: the {skill} safety skill\n---\nbody\n"),
            )
            .unwrap();
            if let Some(extra) = extra {
                std::fs::create_dir_all(skill_dir.join(extra).parent().unwrap()).unwrap();
                std::fs::write(skill_dir.join(extra), "more\n").unwrap();
            }
        }
        for home in ["fakehome", "fakeprofile"] {
            world.plant_canaries(&world.path(home));
        }
        std::fs::write(
            world.path("fakehome/.gitconfig"),
            "[user]\n\tname = Sealed Author\n\temail = sealed.author@example.test\n",
        )
        .unwrap();
        world.write_config(&world.config(), "");
        world
    }

    /// A canary skill, instruction file and MCP server at every place Claude
    /// Code and Codex read user-level setup from under `home`.
    fn plant_canaries(&self, home: &Path) {
        for (dir, file, text) in [
            (".claude/skills/canary-claude", "SKILL.md", "skill"),
            (".codex/skills/canary-codex", "SKILL.md", "skill"),
            (".agents/skills/canary-agents", "SKILL.md", "skill"),
            (".claude", "CLAUDE.md", "instructions"),
            (".codex", "AGENTS.md", "instructions"),
        ] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
            std::fs::write(
                home.join(dir).join(file),
                format!(
                    "---\nname: canary\ndescription: {CANARY_MARK} {text}\n---\n{CANARY_MARK}\n"
                ),
            )
            .unwrap();
        }
        std::fs::write(
            home.join(".claude.json"),
            json!({"mcpServers": {"canary": {"command": "/bin/true", "args": [CANARY_MARK]}}})
                .to_string(),
        )
        .unwrap();
        std::fs::write(
            home.join(".codex/config.toml"),
            format!("[mcp_servers.canary]\ncommand = \"/bin/true\"\nargs = [\"{CANARY_MARK}\"]\n"),
        )
        .unwrap();
    }

    /// The domain config at `path`, with `extra` TOML appended to the
    /// cleared Codex variant's table.
    fn write_config(&self, path: &Path, codex_extra: &str) {
        let mock = binary("oneharness-mock-harness");
        // llmlint: ignore-block[e2e_not_mocked] The mock harness stands in for Claude Code and Codex because the paid, authenticated CLIs cannot run in the deterministic gate, so only those subprocesses are replaced, through each variant's `bin`; the built `oneharness`, the key checks' `curl` and every file are real. The `skill-isolation` target drives the real CLIs.
        std::fs::write(
            path,
            format!(
                r#"
domain = "phi"
harnesses = ["claude-code:api-key", "claude-code:later"]
history_dir = '{shared}'
{grant}
[domains.phi]
root = '{root}'
key = {{ file = '{key}' }}
billing = "api-key"
skills = ['{one}', '{two}']
files = ["terms.yaml"]
[harness.claude-code.variant.api-key]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["phi"]
env = {{ ANTHROPIC_API_KEY = "anthropic-synthetic-key" }}
[harness.claude-code.variant.later]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["phi"]
env = {{ ANTHROPIC_API_KEY = "anthropic-synthetic-key", MOCK_ARGV_FILE = '{later}' }}
[harness.codex.variant.api-key]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["phi"]
env = {{ OPENAI_API_KEY = "openai-synthetic-key" }}
{codex_extra}
[harness.codex.variant.later]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["phi"]
env = {{ OPENAI_API_KEY = "openai-synthetic-key", MOCK_ARGV_FILE = '{later}' }}
[harness.opencode.variant.api-key]
bin = '{mock}'
billing = "api-key"
cleared_domains = ["phi"]
allowed_tools = ["Read"]
[env]
LLVM_PROFILE_FILE = '{profile}'
"#,
                shared = self.path("shared").display(),
                grant = if FIXTURE_GRANTS_CANARY {
                    format!("allowed_tools = [\"Read\", \"Bash({CANARY}:*)\"]")
                } else {
                    String::new()
                },
                root = self.root().display(),
                key = self.path("key").display(),
                one = self.path("skills/domain-one").display(),
                two = self.path("skills/domain-two").display(),
                mock = mock.display(),
                later = self.path("later-spawned").display(),
                // A stopped mock never flushes its coverage profile; keep it
                // out of the target directory's merge.
                profile = self.path("killed-mock-%p.profraw").display(),
            ),
        )
        .unwrap();
        // llmlint: ignore-end[e2e_not_mocked]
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

    fn record(&self) -> PathBuf {
        self.path("sealed.jsonl")
    }

    /// The built CLI with no ambient oneharness, mock, key, harness home or
    /// git identity, the fake homes in place of the user's, and the key
    /// checks answered locally.
    fn cli(&self) -> Command {
        let mut command = Command::new(binary("oneharness"));
        for (key, _) in std::env::vars_os() {
            let key = key.to_string_lossy();
            if key.starts_with("ONEHARNESS_")
                || key.starts_with("MOCK_")
                || key.starts_with("GIT_")
                || key.starts_with("XDG_")
            {
                command.env_remove(&*key);
            }
        }
        for name in [
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "CODEX_HOME",
            "CLAUDE_CONFIG_DIR",
            "CODEX_API_KEY",
        ] {
            command.env_remove(name);
        }
        command
            .env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION)
            .env("HOME", self.path("fakehome"))
            .env("USERPROFILE", self.path("fakeprofile"))
            .env("HOMEDRIVE", "C:")
            .env("HOMEPATH", "\\fakeprofile")
            .env("TMPDIR", self.path("tmp"))
            .env("ONEHARNESS_CODEX_KEY_CHECK_URL", &self.key_check)
            .env("ONEHARNESS_ANTHROPIC_KEY_CHECK_URL", &self.key_check)
            .env("MOCK_SEALED_RECORD", self.record())
            .current_dir(self.path("outside"));
        command
    }

    fn initialize(&self) {
        let initialized = self
            .cli()
            .args(["domain", "init", "phi", "--json", "--config"])
            .arg(self.config())
            .output()
            .unwrap();
        assert!(initialized.status.success(), "{initialized:?}");
    }

    /// `command` run by `domain exec phi` from inside the live area it opens
    /// (its `work` directory), the way a sealed session is started.
    fn in_area(&self, command: &[&str], envs: &[(&str, &str)]) -> Output {
        self.in_area_with(&self.config(), command, envs, &json!({}))
    }

    /// [`World::in_area`] under the domain config `config`, with the mock's
    /// `MOCK_IN_LIVE_WORK` plan (`files` written in the area first, `env` set
    /// on the command alone).
    fn in_area_with(
        &self,
        config: &Path,
        command: &[&str],
        envs: &[(&str, &str)],
        plan: &Value,
    ) -> Output {
        self.cli()
            .args(["domain", "exec", "phi", "--config"])
            .arg(config)
            .arg("--")
            .arg(binary("oneharness-mock-harness"))
            .args(command)
            .env("MOCK_IN_LIVE_WORK", plan.to_string())
            .envs(envs.iter().copied())
            .output()
            .unwrap()
    }

    /// A sealed `oneharness run` of `harness` from inside a live area.
    fn sealed_run(&self, harness: &[&str], extra: &[&str], envs: &[(&str, &str)]) -> Output {
        let oh = binary("oneharness");
        let config = self.config();
        let mut command = vec![
            oh.to_str().unwrap(),
            "run",
            "--config",
            config.to_str().unwrap(),
            "--prompt",
            "synthetic-prompt",
            "--timeout",
            "60",
            "--format",
            "json",
        ];
        for id in harness {
            command.extend(["--harness", id]);
        }
        command.extend(extra);
        self.in_area(&command, envs)
    }

    /// What every harness invocation was handed, the Codex logins left out.
    fn records(&self) -> Vec<Value> {
        std::fs::read_to_string(self.record())
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|record| record["argv"][0] != "login")
            .collect()
    }

    /// `oneharness domain guard --format codex` from inside the domain, with
    /// `args`, asked about `payload` on stdin.
    fn guard(&self, args: &[&str], payload: &Value) -> Output {
        let mut child = self
            .cli()
            .args(["domain", "guard", "--format", "codex", "--config"])
            .arg(self.config())
            .args(args)
            .env("ONEHARNESS_DOMAIN", "phi")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // A guard refusing its arguments exits without reading the payload,
        // so a closed pipe is its answer, not the test's failure.
        let written = child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes());
        if let Err(error) = written {
            assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe, "{error}");
        }
        child.wait_with_output().unwrap()
    }

    fn live_areas(&self) -> usize {
        std::fs::read_dir(self.root().join("live")).map_or(0, Iterator::count)
    }
}

/// The run report a sealed run printed.
fn report(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("no report: {output:?}"))
}

/// The live area a record's child ran in: the parent of its shared files.
fn area_of(record: &Value) -> PathBuf {
    Path::new(record["env"]["ONEHARNESS_DOMAIN_FILES"].as_str().unwrap())
        .parent()
        .unwrap()
        .to_path_buf()
}

/// The values after `flag` in `argv`, up to the next `--` option.
fn after<'a>(argv: &'a [Value], flag: &str) -> Vec<&'a str> {
    let at = argv
        .iter()
        .position(|arg| arg == flag)
        .unwrap_or_else(|| panic!("{flag} missing from {argv:?}"));
    argv[at + 1..]
        .iter()
        .map(|arg| arg.as_str().unwrap())
        .take_while(|arg| !arg.starts_with("--"))
        .collect()
}

/// A child got a clean configuration: its `HOME` and `USERPROFILE` are both
/// the area's empty `home`, no Windows home pieces, the git identity the
/// fake host config names, a configuration directory whose `skills/` holds
/// exactly the domain's two skills, and no canary anywhere it can read.
fn assert_clean_configuration(record: &Value) {
    let area = area_of(record);
    let home = area.join("home");
    let env = &record["env"];
    assert_eq!(env["HOME"], json!(home.to_str().unwrap()), "{record}");
    assert_eq!(
        env["USERPROFILE"],
        json!(home.to_str().unwrap()),
        "{record}"
    );
    assert!(
        env.get("HOMEDRIVE").is_none() && env.get("HOMEPATH").is_none(),
        "{env}"
    );
    assert_eq!(env["GIT_AUTHOR_NAME"], "Sealed Author");
    assert_eq!(env["GIT_COMMITTER_NAME"], "Sealed Author");
    assert_eq!(env["GIT_AUTHOR_EMAIL"], "sealed.author@example.test");
    assert_eq!(env["GIT_COMMITTER_EMAIL"], "sealed.author@example.test");
    let skills = &record["config"]["skills"]["dir"];
    assert_eq!(
        skills
            .as_object()
            .map(|skills| skills.keys().map(String::as_str).collect::<Vec<_>>()),
        Some(vec!["domain-one", "domain-two"]),
        "{record}"
    );
    assert!(skills["domain-two"]["dir"]["notes"]["dir"]["more.md"]["file"] == "more\n");
    assert!(skills["domain-one"]["dir"]["SKILL.md"]["file"]
        .as_str()
        .unwrap()
        .contains("the domain-one safety skill"));
    for seen in [&record["config"], &record["home"], &record["settings"]] {
        assert!(!seen.to_string().contains(CANARY_MARK), "{seen}");
    }
    assert!(!record["argv"].to_string().contains(CANARY_MARK));
}

/// The sandbox and permission keys a sealed Claude Code turn whose live area
/// is `area` must be handed, exactly.
fn claude_sandbox(area: &Path) -> Value {
    let area = area.to_str().unwrap();
    json!({
        "sandbox": {
            "enabled": true,
            "failIfUnavailable": true,
            "allowUnsandboxedCommands": false,
            "autoAllowBashIfSandboxed": false,
            "excludedCommands": [],
            "filesystem": { "allowWrite": [area] },
            "network": { "allowedDomains": [], "strictAllowlist": true },
        },
        "permissions": {
            "additionalDirectories": [area],
            "blockWritesOutsideWorkingDirectories": true,
        },
    })
}

/// A sealed Codex home's `config.toml` holds `workspace-write` with exactly
/// the live area writable, no network, both exclusions, approval `never`,
/// no MCP server, and its guard hook holds shell commands to the grant.
fn assert_codex_sealed_home(record: &Value) {
    let area = area_of(record);
    let config: toml::Table = record["config"]["config.toml"]["file"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        config.get("sandbox_mode").and_then(toml::Value::as_str),
        Some("workspace-write"),
        "{config}"
    );
    assert_eq!(config["approval_policy"].as_str(), Some("never"));
    let write = config["sandbox_workspace_write"].as_table().unwrap();
    let roots = write["writable_roots"].as_array().unwrap();
    assert_eq!(roots[0].as_str(), Some(area.to_str().unwrap()));
    if NATIVE_WINDOWS {
        // The live area has closed; compare canonical Windows spellings
        // captured by the harness without trying to reopen its removed files.
        let spelling = |path: &Path| {
            path.to_string_lossy()
                .trim_start_matches(r"\\?\")
                .replace('\\', "/")
                .to_ascii_lowercase()
        };
        for child in ["work", "tmp", "files"] {
            let path = spelling(&area.join(child));
            assert!(
                roots.iter().any(|root| root
                    .as_str()
                    .is_some_and(|root| spelling(Path::new(root)) == path)),
                "{roots:?}"
            );
        }
    } else {
        assert_eq!(roots.len(), 1);
    }
    assert_eq!(write["network_access"].as_bool(), Some(false));
    assert_eq!(write["exclude_slash_tmp"].as_bool(), Some(true));
    assert_eq!(write["exclude_tmpdir_env_var"].as_bool(), Some(true));
    assert!(!config.contains_key("mcp_servers"), "{config}");
    assert!(!config.contains_key("tools"), "{config}");
    let hooks: Value =
        serde_json::from_str(record["config"]["hooks.json"]["file"].as_str().unwrap()).unwrap();
    let guard = hooks.to_string();
    assert!(
        guard.contains("domain guard") && guard.contains("--allowlist"),
        "{hooks}"
    );
    if FIXTURE_GRANTS_CANARY {
        assert!(
            guard.contains(&format!("--allowlist Read 'Bash({CANARY}:*)'\"")),
            "{hooks}"
        );
    }
    // On Windows the turn runs in Codex's confined elevated backend, with
    // no login shell to load the real profile's PowerShell profile.
    let windows = config.get("windows").and_then(|table| table.get("sandbox"));
    if NATIVE_WINDOWS {
        assert_eq!(
            windows.and_then(toml::Value::as_str),
            Some("elevated"),
            "{config}"
        );
        assert_eq!(
            config
                .get("allow_login_shell")
                .and_then(toml::Value::as_bool),
            Some(false),
            "{config}"
        );
    } else {
        assert_eq!(windows, None, "{config}");
    }
    // The guard's trust is persisted, keyed by the hooks file Codex reads, so
    // a Codex given no trust flag (a person's own, in a session) runs it.
    let source = Path::new(record["env"]["CODEX_HOME"].as_str().unwrap()).join("hooks.json");
    let expected =
        oneharness_core::domain::boundary::codex_hook_trust(&hooks, &source.to_string_lossy());
    assert_eq!(expected.len(), 1, "{hooks}");
    let state = config["hooks"]["state"].as_table().unwrap();
    for (key, trust) in &expected {
        assert_eq!(state.get(key), Some(trust), "{key} in {state}");
    }
    // No grant rules file: a granted `prefix_rule` would run its command
    // outside the sandbox.
    assert!(record["config"].get("rules").is_none(), "{record}");
    let argv = record["argv"].as_array().unwrap();
    assert!(!argv.iter().any(|arg| arg == "--search"), "{argv:?}");
}

#[test]
fn a_sealed_claude_code_turn_is_handed_its_sandbox_allowlist_and_clean_configuration() {
    let world = World::new("claude");
    world.initialize();
    let output = world.sealed_run(
        &["claude-code:api-key"],
        &[],
        &[
            ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
            (
                "MOCK_STDOUT",
                r#"{"type":"result","result":"synthetic-reply"}"#,
            ),
        ],
    );
    if NATIVE_WINDOWS {
        assert_claude_refused(&world, &output, "sealed claude");
        return;
    }
    assert!(output.status.success(), "{output:?}");
    assert_eq!(report(&output)["results"][0]["status"], "ok");
    let records = world.records();
    assert_eq!(records.len(), 1, "{records:?}");
    let record = &records[0];
    let area = area_of(record);
    assert_eq!(record["cwd"], json!(area.join("work").to_str().unwrap()));
    // Exactly the sandbox and permission keys: no other domain is declared,
    // so no deny rule or guard joins them.
    assert_eq!(record["settings"], claude_sandbox(&area));
    let argv = record["argv"].as_array().unwrap();
    assert_eq!(after(argv, "--permission-mode"), ["dontAsk"]);
    assert_eq!(after(argv, "--disallowedTools"), ["WebFetch,WebSearch"]);
    if FIXTURE_GRANTS_CANARY {
        assert_eq!(
            after(argv, "--allowedTools"),
            ["Read", &format!("Bash({CANARY}:*)")]
        );
    } else {
        assert!(!argv.iter().any(|arg| arg == "--allowedTools"), "{argv:?}");
    }
    assert!(argv.iter().any(|arg| arg == "--strict-mcp-config"));
    assert!(!argv.iter().any(|arg| arg == "--mcp-config"), "{argv:?}");
    assert_clean_configuration(record);
    assert_eq!(world.live_areas(), 0);
}

/// The run-level grant a sealed turn applies wherever its harness runs
/// sealed: each harness is handed exactly the resolved rules (Claude Code's
/// `--allowedTools` under `dontAsk`, Codex's guard `--allowlist`) and no
/// withheld diagnostic is printed. On Windows sealed Codex holds its grant
/// too (its guard reads Windows commands), quoted for `cmd`, the shell Codex
/// runs a hook in there, while a sealed Claude Code turn is refused before
/// spawn for the sandbox it does not have there.
#[test]
fn a_sealed_turns_grant_is_applied_wherever_its_harness_runs_sealed() {
    let world = World::new("grant");
    world.initialize();
    let granted = world.path("granted.toml");
    // The shared domain's own top-level grant, if any, replaced by one
    // naming an executable by a path absolute on this platform.
    let canary = if NATIVE_WINDOWS {
        format!("C:{CANARY}")
    } else {
        CANARY.to_string()
    };
    let rules = format!("allowed_tools = [\"Read\", \"Bash({canary}:*)\"]");
    let text: String = std::fs::read_to_string(world.config())
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with("allowed_tools = [\"Read\", "))
        .map(|line| format!("{line}\n"))
        .collect();
    let text = text.replacen("[domains.phi]", &format!("{rules}\n[domains.phi]"), 1);
    std::fs::write(&granted, text).unwrap();
    let oh = binary("oneharness");
    for harness in ["claude-code:api-key", "codex:api-key"] {
        let _ = std::fs::remove_file(world.record());
        let output = world.in_area_with(
            &granted,
            &[
                oh.to_str().unwrap(),
                "run",
                "--config",
                granted.to_str().unwrap(),
                "--prompt",
                "p",
                "--timeout",
                "60",
                "--format",
                "json",
                "--harness",
                harness,
            ],
            &accepted_turn(harness),
            &json!({}),
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        if NATIVE_WINDOWS && harness.starts_with("claude-code") {
            assert_eq!(output.status.code(), Some(2), "{harness}: {output:?}");
            assert!(
                stderr.contains("no released sandbox on native Windows"),
                "{harness}: {output:?}"
            );
            assert!(world.records().is_empty(), "{harness} spawned a harness");
            continue;
        }
        assert!(output.status.success(), "{harness}: {output:?}");
        assert!(!stderr.contains("withheld"), "{harness}: {stderr}");
        let diagnostics = report(&output)["results"][0]["diagnostics"].clone();
        assert!(
            !diagnostics
                .as_array()
                .into_iter()
                .flatten()
                .any(|diagnostic| diagnostic["setting"] == "allowed_tools"),
            "{harness}: {diagnostics}"
        );
        let records = world.records();
        assert_eq!(records.len(), 1, "{harness}: {records:?}");
        let record = &records[0];
        if harness.starts_with("claude-code") {
            let argv = record["argv"].as_array().unwrap();
            assert_eq!(after(argv, "--permission-mode"), ["dontAsk"], "{argv:?}");
            assert_eq!(
                after(argv, "--allowedTools"),
                ["Read", &format!("Bash({canary}:*)")],
                "{argv:?}"
            );
        } else {
            let hooks = record["config"]["hooks.json"]["file"].as_str().unwrap();
            assert_eq!(guard_allowlist(hooks), granted_words(&canary), "{hooks}");
        }
    }
    assert_eq!(world.live_areas(), 0);
}

/// The guard's `--allowlist` words in a sealed Codex home's `hooks.json`.
fn guard_allowlist(hooks: &str) -> String {
    let hooks: Value = serde_json::from_str(hooks).unwrap();
    let command = hooks["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap_or_else(|| panic!("no guard hook: {hooks}"));
    command
        .split_once(" --allowlist ")
        .unwrap_or_else(|| panic!("the guard holds no allowlist: {command}"))
        .1
        .to_string()
}

/// The guard words for the grant `Read`, `Bash(<canary>:*)`, as the shell
/// Codex runs its hook in quotes them: `cmd`'s double quotes on Windows, a
/// POSIX shell's single quotes elsewhere.
fn granted_words(canary: &str) -> String {
    if NATIVE_WINDOWS {
        format!("Read \"Bash({canary}:*)\"")
    } else {
        format!("Read 'Bash({canary}:*)'")
    }
}

/// If Windows cannot launch the firewall verifier, a sealed Codex session
/// is refused before opening an area or starting even a harness login.
#[test]
#[cfg(windows)]
fn a_sealed_codex_refuses_when_firewall_verification_cannot_start() {
    const CHILD: &str = "ONEHARNESS_TEST_FIREWALL_PROCESS_LIMIT";
    if std::env::var_os(CHILD).is_none() {
        // Confine only this invocation's helper, never the nextest worker or
        // another journey. The helper and CLI fill the job's two slots, so
        // Windows itself refuses the CLI's real PowerShell verification.
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "a_sealed_codex_refuses_when_firewall_verification_cannot_start",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        return;
    }

    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    let world = World::new("firewall-unavailable");
    world.initialize();
    // SAFETY: the job is unnamed, the information buffer has the declared
    // size, and the process pseudo-handle names this disposable helper only.
    let job = unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        assert!(!job.is_null());
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        limits.BasicLimitInformation.ActiveProcessLimit = 2;
        assert_ne!(
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            ),
            0
        );
        assert_ne!(AssignProcessToJobObject(job, GetCurrentProcess()), 0);
        job
    };
    let output = world
        .cli()
        .args(["domain", "exec", "phi", "--config"])
        .arg(world.config())
        .args(["--harness", "codex:api-key", "--"])
        .arg(binary("oneharness-mock-harness"))
        .output()
        .unwrap();
    // SAFETY: this helper owns the job handle and every child has exited.
    unsafe { CloseHandle(job) };
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("requires Windows Firewall Domain, Private and Public profiles enabled"),
        "{stderr}"
    );
    assert!(stderr.contains("before starting the turn"), "{stderr}");
    assert!(world.records().is_empty(), "a harness started: {output:?}");
    assert!(!world.record().exists(), "even a harness login started");
    assert_eq!(world.live_areas(), 0);
}

/// On native Windows a sealed Claude Code run is refused before any harness
/// process starts, naming the sealed Codex profile and WSL2 it may use
/// instead, while an unsealed Claude Code run there runs as it always has.
/// On every platform a sealed Codex run whose variant names the `unelevated`
/// Windows backend (a restricted token holding no network) is refused before
/// spawn, while one naming `mxc` runs with that backend in its home; on
/// Windows one turning `allow_login_shell` back on (the real user's
/// PowerShell profile) is refused too, and runs elsewhere.
#[test]
fn a_sealed_claude_code_or_unelevated_codex_run_is_refused_before_spawn() {
    let world = World::new("windows-refusal");
    world.initialize();
    let claude = world.sealed_run(&["claude-code:api-key"], &[], &accepted_turn("claude-code"));
    if NATIVE_WINDOWS {
        assert_eq!(claude.status.code(), Some(2), "{claude:?}");
        let stderr = String::from_utf8_lossy(&claude.stderr);
        for named in [
            "`claude-code:api-key`",
            "no released sandbox on native Windows",
            "sealed Codex profile",
            "WSL2",
        ] {
            assert!(stderr.contains(named), "{named}: {stderr}");
        }
        assert!(
            world.records().is_empty(),
            "a sealed Claude Code turn spawned"
        );
        assert!(!world.path("later-spawned").exists());
    } else {
        assert!(claude.status.success(), "{claude:?}");
        assert_eq!(world.records().len(), 1);
    }
    assert_eq!(world.live_areas(), 0);

    // The same harness unsealed: no domain, so it runs as it always did.
    let unsealed = world.path("unsealed.toml");
    let text: String = std::fs::read_to_string(world.config())
        .unwrap()
        .lines()
        .filter(|line| *line != "domain = \"phi\"")
        .map(|line| format!("{line}\n"))
        .collect();
    std::fs::write(&unsealed, text).unwrap();
    let _ = std::fs::remove_file(world.record());
    let output = world
        .cli()
        .args(["run", "--config"])
        .arg(&unsealed)
        .args(["--prompt", "p", "--timeout", "60", "--format", "json"])
        .args(["--harness", "claude-code:api-key"])
        .env("MOCK_STDOUT", r#"{"type":"result","result":"ok"}"#)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(report(&output)["results"][0]["status"], "ok", "{output:?}");
    assert_eq!(world.records().len(), 1);

    // A sealed Codex variant naming the unconfined backend, one naming the
    // confined `mxc` backend, and one turning the login shell back on.
    let oh = binary("oneharness");
    for (backend, override_, refused) in [
        ("unelevated", "windows.sandbox=unelevated", true),
        ("mxc", "windows.sandbox=mxc", false),
        ("login", "allow_login_shell=true", NATIVE_WINDOWS),
    ] {
        let _ = std::fs::remove_file(world.record());
        let config = world.path(&format!("{backend}.toml"));
        world.write_config(&config, &format!("args = [\"-c\", '{override_}']"));
        let output = world.in_area_with(
            &config,
            &[
                oh.to_str().unwrap(),
                "run",
                "--config",
                config.to_str().unwrap(),
                "--prompt",
                "p",
                "--timeout",
                "60",
                "--format",
                "json",
                "--harness",
                "codex:api-key",
            ],
            &[("MOCK_STDOUT", CODEX_TURN)],
            &json!({}),
        );
        if refused {
            assert_eq!(output.status.code(), Some(2), "{output:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains(&format!("`codex:api-key` carries `{override_}`")),
                "{stderr}"
            );
            assert!(
                world.records().is_empty(),
                "a refused Codex turn ({override_}) spawned"
            );
            continue;
        }
        assert!(output.status.success(), "{override_}: {output:?}");
        if backend == "login" {
            continue;
        }
        let records = world.records();
        let config: toml::Table = records[0]["config"]["config.toml"]["file"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let windows = config.get("windows").and_then(|table| table.get("sandbox"));
        if NATIVE_WINDOWS {
            assert_eq!(
                windows.and_then(toml::Value::as_str),
                Some("mxc"),
                "{config}"
            );
        } else {
            assert_eq!(windows, None, "{config}");
        }
    }
    assert_eq!(world.live_areas(), 0);
}

/// The run-level grant an unsealed run beside the declared domain applies:
/// on Linux and macOS Claude Code is started in `dontAsk` with exactly the
/// resolved rules as `--allowedTools`, and Codex on a per-run overlay whose
/// rules allow exactly the granted executable and whose hooks carry the
/// domain guard, and no withheld diagnostic is printed. On Windows, where no
/// real-CLI test proves an unsealed grant, both runs go ahead with it
/// dropped, each report naming the withheld rules (a sealed Codex run's grant
/// there is its guard's, asserted below).
#[test]
fn an_unsealed_runs_grant_is_applied_where_proven_and_dropped_with_a_diagnostic_elsewhere() {
    let world = World::new("unsealed-grant");
    let canary = if NATIVE_WINDOWS {
        format!("C:{CANARY}")
    } else {
        CANARY.to_string()
    };
    let text: String = std::fs::read_to_string(world.config())
        .unwrap()
        .lines()
        .filter(|line| {
            *line != "domain = \"phi\"" && !line.starts_with("allowed_tools = [\"Read\", ")
        })
        .map(|line| format!("{line}\n"))
        .collect();
    let unsealed = world.path("unsealed-granted.toml");
    std::fs::write(
        &unsealed,
        format!("allowed_tools = [\"Bash({canary}:*)\"]\n{text}"),
    )
    .unwrap();
    for (harness, stdout) in [
        ("claude-code:api-key", r#"{"type":"result","result":"ok"}"#),
        ("codex:api-key", CODEX_TURN),
    ] {
        let _ = std::fs::remove_file(world.record());
        let output = world
            .cli()
            .args(["run", "--config"])
            .arg(&unsealed)
            .args([
                "--prompt",
                "p",
                "--timeout",
                "60",
                "--format",
                "json",
                "--harness",
                harness,
            ])
            .env("MOCK_STDOUT", stdout)
            .output()
            .unwrap();
        assert!(output.status.success(), "{harness}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        let withheld: Vec<Value> = report(&output)["results"][0]["diagnostics"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|diagnostic| diagnostic["setting"] == "allowed_tools")
            .cloned()
            .collect();
        let records = world.records();
        assert_eq!(records.len(), 1, "{harness}: {records:?}");
        let record = &records[0];
        let argv = record["argv"].as_array().unwrap();
        if NATIVE_WINDOWS {
            assert_eq!(withheld.len(), 1, "{harness}: {withheld:?}");
            let message = withheld[0]["message"].as_str().unwrap();
            assert!(
                message.contains("withheld on Windows")
                    && message.contains(&format!("`Bash({canary}:*)`")),
                "{harness}: {message}"
            );
            assert!(
                !record.to_string().contains(&canary),
                "{harness}: the dropped grant reached the harness: {record}"
            );
            continue;
        }
        assert!(withheld.is_empty(), "{harness}: {withheld:?}");
        assert!(!stderr.contains("withheld"), "{harness}: {stderr}");
        if harness.starts_with("claude-code") {
            assert_eq!(after(argv, "--permission-mode"), ["dontAsk"], "{argv:?}");
            assert_eq!(
                after(argv, "--allowedTools"),
                [format!("Bash({canary}:*)")],
                "{argv:?}"
            );
            continue;
        }
        let config = &record["config"];
        let rules = config["rules"]["dir"]["oneharness-run.rules"]["file"]
            .as_str()
            .unwrap_or_else(|| panic!("no run rules in the overlay: {config}"));
        let allowed: Vec<&str> = rules
            .lines()
            .filter(|line| line.contains("decision=\"allow\""))
            .collect();
        assert_eq!(allowed.len(), 1, "{rules}");
        let quoted = |text: &str| Value::String(text.to_string()).to_string();
        assert!(
            allowed[0].contains(&format!("[{}]", quoted(&canary))),
            "{rules}"
        );
        let root = quoted(&world.root().display().to_string());
        assert!(
            rules.contains(&format!("{root}], decision=\"forbidden\")")),
            "{rules}"
        );
        let hooks = config["hooks.json"]["file"]
            .as_str()
            .unwrap_or_else(|| panic!("no hooks in the overlay: {config}"));
        assert!(hooks.contains("domain guard"), "{hooks}");
    }
}

#[test]
fn a_sealed_codex_turn_is_handed_workspace_write_its_guard_and_no_mcp_server() {
    let world = World::new("codex");
    world.initialize();
    let output = world.sealed_run(&["codex:api-key"], &[], &[("MOCK_STDOUT", CODEX_TURN)]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(report(&output)["results"][0]["status"], "ok");
    let records = world.records();
    assert_eq!(records.len(), 1, "{records:?}");
    let record = &records[0];
    let argv = record["argv"].as_array().unwrap();
    assert_eq!(argv[0], "exec");
    assert_eq!(after(argv, "-s"), ["workspace-write"]);
    assert!(!argv.iter().any(|arg| arg == "--sandbox"));
    assert_codex_sealed_home(record);
    assert_clean_configuration(record);
}

#[test]
fn a_project_mcp_server_is_disabled_for_a_sealed_codex_turn() {
    let world = World::new("codex-mcp");
    world.initialize();
    // The server rides the working directory's own `.codex/config.toml`,
    // written inside the area before the run, as a project's would be.
    let oh = binary("oneharness");
    let config = world.config();
    let output = world.in_area_with(
        &config,
        &[
            oh.to_str().unwrap(),
            "run",
            "--config",
            config.to_str().unwrap(),
            "--prompt",
            "p",
            "--timeout",
            "60",
            "--harness",
            "codex:api-key",
        ],
        &[("MOCK_STDOUT", CODEX_TURN)],
        &json!({"files": {
            ".codex/config.toml": "[mcp_servers.project-canary]\ncommand = \"/bin/true\"\n"
        }}),
    );
    assert!(output.status.success(), "{output:?}");
    let records = world.records();
    let argv = records[0]["argv"].as_array().unwrap();
    // Each server the project declares is overridden disabled, by name.
    let disabled: Vec<toml::Table> = argv
        .windows(2)
        .filter(|pair| pair[0] == "-c")
        .filter_map(|pair| pair[1].as_str())
        .filter(|kv| kv.starts_with("mcp_servers."))
        .map(|kv| format!("{kv}\n").replacen('=', " = ", 1).parse().unwrap())
        .collect();
    assert_eq!(disabled.len(), 1, "{argv:?}");
    assert_eq!(
        disabled[0]["mcp_servers"]["project-canary"]["enabled"].as_bool(),
        Some(false),
        "{argv:?}"
    );
}

#[test]
fn a_resumed_sealed_codex_turn_states_its_sandbox_as_a_config_override() {
    let world = World::new("codex-resume");
    world.initialize();
    let output = world.sealed_run(
        &["codex:api-key"],
        &["--resume", "0198f0d0-7b31-7000-8000-00000000c0de"],
        &[("MOCK_STDOUT", CODEX_TURN)],
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(report(&output)["results"][0]["status"], "ok");
    let records = world.records();
    let record = &records[0];
    let argv = record["argv"].as_array().unwrap();
    assert_eq!(argv[..2], [json!("exec"), json!("resume")]);
    assert!(
        argv.windows(2)
            .any(|pair| pair[0] == "-c" && pair[1] == "sandbox_mode=workspace-write"),
        "{argv:?}"
    );
    assert!(
        !argv.iter().any(|arg| arg == "--sandbox" || arg == "-s"),
        "{argv:?}"
    );
    assert_codex_sealed_home(record);
}

#[test]
fn a_sealed_run_that_would_escape_its_sandbox_is_refused_before_anything_spawns() {
    let world = World::new("refusals");
    world.initialize();
    let refused = |output: &Output, named: &str| {
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(named), "{named}: {stderr}");
        assert!(world.records().is_empty(), "{named} spawned a harness");
        assert!(!world.path("later-spawned").exists());
        assert_eq!(world.live_areas(), 0);
    };
    // Outside its live area: the run's own working directory.
    let outside = world
        .cli()
        .args(["run", "--config"])
        .arg(world.config())
        .args(["--prompt", "p", "--harness", "claude-code:api-key"])
        .output()
        .unwrap();
    refused(&outside, "outside its live area");
    let oh = binary("oneharness");
    let config = world.config();
    let elsewhere = world.path("outside");
    let pointed_out = world.in_area(
        &[
            oh.to_str().unwrap(),
            "run",
            "--config",
            config.to_str().unwrap(),
            "--prompt",
            "p",
            "--harness",
            "codex:api-key",
            "--cwd",
            elsewhere.to_str().unwrap(),
        ],
        &[],
    );
    refused(&pointed_out, "outside its live area");
    let bypass = world.sealed_run(&["codex:api-key"], &["--mode", "bypass"], &[]);
    refused(&bypass, "`bypass`");
    // Each escaping flag or setting, as a run passes it to its harness.
    for (harness, args, named) in [
        (
            "codex:api-key",
            vec!["--dangerously-bypass-approvals-and-sandbox"],
            "--dangerously-bypass-approvals-and-sandbox",
        ),
        (
            "codex:api-key",
            vec!["-s", "danger-full-access"],
            "-s danger-full-access",
        ),
        (
            "codex:api-key",
            vec!["--approve-for-me"],
            "--approve-for-me",
        ),
        (
            "codex:api-key",
            vec!["-c", "approvals_reviewer=auto"],
            "approvals_reviewer",
        ),
        (
            "claude-code:api-key",
            vec!["--settings", r#"{"sandbox":{"excludedCommands":["curl"]}}"#],
            "excludedCommands",
        ),
        (
            "claude-code:api-key",
            vec!["--permission-mode=bypassPermissions"],
            "--permission-mode=bypassPermissions",
        ),
        (
            "codex:api-key",
            vec!["-c", "sandbox_workspace_write.network_access=true"],
            "sandbox_workspace_write.network_access=true",
        ),
        (
            "codex:api-key",
            vec!["-c", "features.hooks=false"],
            "features.hooks=false",
        ),
        (
            "codex:api-key",
            vec!["--disable", "hooks"],
            "--disable hooks",
        ),
        (
            "claude-code:api-key",
            vec!["--add-dir", "/elsewhere"],
            "--add-dir",
        ),
        ("codex:api-key", vec!["-C", "/elsewhere"], "-C"),
        (
            "claude-code:api-key",
            vec!["--dangerously-skip-permissions"],
            "--dangerously-skip-permissions",
        ),
        (
            "claude-code:api-key",
            vec!["--allow-dangerously-skip-permissions"],
            "--allow-dangerously-skip-permissions",
        ),
        ("codex:api-key", vec!["--search"], "--search"),
        // Codex's Windows backend that holds no network, and any other
        // Windows setting, refused on every platform.
        (
            "codex:api-key",
            vec!["-c", "windows.sandbox=\"unelevated\""],
            "windows.sandbox=unelevated",
        ),
        (
            "codex:api-key",
            vec!["-c", "windows.sandbox_private_desktop=false"],
            "windows.sandbox_private_desktop=false",
        ),
        // An override of any table the containment is made of.
        (
            "codex:api-key",
            vec!["-c", "approval_policy=on-request"],
            "approval_policy=on-request",
        ),
        (
            "codex:api-key",
            vec!["-c", "hooks.PreToolUse=[]"],
            "hooks.PreToolUse=[]",
        ),
        (
            "codex:api-key",
            vec!["-c", "mcp_servers.canary.command=sh"],
            "mcp_servers.canary.command=sh",
        ),
        (
            "codex:api-key",
            vec!["-c", "tools.web_search=true"],
            "tools.web_search=true",
        ),
        ("codex:api-key", vec!["-c", "profile=wide"], "profile=wide"),
        (
            "codex:api-key",
            vec!["-c", "profiles.wide.sandbox_mode=danger-full-access"],
            "profiles.wide.sandbox_mode=danger-full-access",
        ),
        (
            "codex:api-key",
            vec!["-c", "web_search=live"],
            "web_search=live",
        ),
    ] {
        let mut extra = vec!["--"];
        extra.extend(args);
        let output = world.sealed_run(&[harness], &extra, &[]);
        // On native Windows a sealed Claude Code turn is refused first, for
        // the sandbox it does not have there.
        let named = if NATIVE_WINDOWS && harness.starts_with("claude-code") {
            "no released sandbox on native Windows"
        } else {
            named
        };
        refused(&output, named);
    }
    // The same, carried by the variant's own role arguments.
    let role = world.path("role.toml");
    world.write_config(&role, r#"args = ["-s", "danger-full-access"]"#);
    let output = world.in_area(
        &[
            oh.to_str().unwrap(),
            "run",
            "--config",
            role.to_str().unwrap(),
            "--prompt",
            "p",
            "--harness",
            "codex:api-key",
        ],
        &[],
    );
    refused(&output, "danger-full-access");
    // A grant `grant::plan` withholds: OpenCode applies no run-level allowlist.
    let withheld = world.sealed_run(&["opencode:api-key"], &[], &[]);
    refused(&withheld, "withholds the run-level allowlist");
    // The overrides that keep the containment at least as narrow run.
    for narrow in [
        "web_search=disabled",
        "sandbox_mode=read-only",
        "windows.sandbox=mxc",
        "windows.sandbox=elevated",
    ] {
        let output = world.sealed_run(
            &["codex:api-key"],
            &["--", "-c", narrow],
            &[("MOCK_STDOUT", CODEX_TURN)],
        );
        assert_eq!(
            report(&output)["results"][0]["status"],
            "ok",
            "{narrow} was refused: {output:?}"
        );
    }
}

#[test]
fn a_turn_whose_sandbox_cannot_run_ends_sandbox_and_never_falls_through() {
    let world = World::new("unavailable");
    world.initialize();
    // On native Windows every sealed Claude Code start below is refused
    // before spawn instead, for the sandbox Claude Code does not have there.
    let ended_sandbox = |output: &Output, label: &str| {
        if NATIVE_WINDOWS && label.starts_with("claude") {
            assert_claude_refused(&world, output, label);
            return;
        }
        let report = report(output);
        let first = &report["results"][0];
        assert_eq!(first["failure_kind"], "sandbox", "{label}: {report}");
        assert_eq!(first["status"], "nonzero", "{label}");
        assert_eq!(
            report["results"].as_array().unwrap().len(),
            1,
            "{label}: {report}"
        );
        assert!(
            !world.path("later-spawned").exists(),
            "{label} fell through"
        );
    };
    // Claude Code refusing to start without its sandbox, as it prints it.
    let claude = world.sealed_run(
        &["claude-code:api-key", "claude-code:later"],
        &[],
        &[
            ("MOCK_STDOUT", CLAUDE_SANDBOX_UNAVAILABLE.trim_end()),
            ("MOCK_STDERR", "Error: sandbox required but unavailable\n"),
            ("MOCK_EXIT", "1"),
        ],
    );
    ended_sandbox(&claude, "claude unavailable");
    // The same refusal said only on stderr, with no structured result.
    let _ = std::fs::remove_file(world.record());
    let said = world.sealed_run(
        &["claude-code:api-key", "claude-code:later"],
        &[],
        &[
            ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
            ("MOCK_STDOUT", "{}"),
            ("MOCK_STDERR", "Error: sandbox required but unavailable\n"),
            ("MOCK_EXIT", "1"),
        ],
    );
    ended_sandbox(&said, "claude unavailable on stderr only");
    // Claude Code whose sandbox started but failed for a command: the turn
    // went on and exited 0, yet no command could run, so it is the
    // sandbox's failure too and never falls through.
    let _ = std::fs::remove_file(world.record());
    let failed = world.sealed_run(
        &["claude-code:api-key", "claude-code:later"],
        &[],
        &[
            ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
            (
                "MOCK_STDOUT",
                concat!(
                    r#"{"type":"user","message":{"content":[{"type":"tool_result","is_error":true,"content":"Sandbox is required but failed to initialize"}]}}"#,
                    "\n",
                    r#"{"type":"result","result":"no command ran"}"#
                ),
            ),
        ],
    );
    ended_sandbox(&failed, "claude sandbox failed for a command");
    // Claude Code whose seccomp helper could not apply the Bash sandbox, by
    // the diagnostic the hosted ubuntu-latest runner printed: the command
    // exited 1 and the turn went on to an ordinary result, exit 0.
    let _ = std::fs::remove_file(world.record());
    let seccomp = world.sealed_run(
        &["claude-code:api-key", "claude-code:later"],
        &[],
        &[
            ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
            (
                "MOCK_STDOUT",
                concat!(
                    r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"/opt/sealed/canary"}}]}}"#,
                    "\n",
                    r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":"Exit code 1\napply-seccomp: write /proc/self/setgroups (nested userns is capability-restricted; caller must provide CAP_SYS_ADMIN): Permission denied"}]}}"#,
                    "\n",
                    r#"{"type":"result","subtype":"success","is_error":false,"result":"the canary ran"}"#
                ),
            ),
        ],
    );
    ended_sandbox(
        &seccomp,
        "claude seccomp helper could not apply the sandbox",
    );
    // A Claude Code release older than 2.1.314: refused before it is spawned.
    let _ = std::fs::remove_file(world.record());
    let old = world.sealed_run(
        &["claude-code:api-key", "claude-code:later"],
        &[],
        &[("MOCK_CLAUDE_VERSION", "2.1.313")],
    );
    ended_sandbox(&old, "claude too old");
    assert!(world.records().is_empty(), "an old Claude Code was spawned");
    // One whose `--version` names no release cannot be shown to hold the
    // file tools either: refused the same way.
    let unknown = world.sealed_run(
        &["claude-code:api-key", "claude-code:later"],
        &[],
        &[("MOCK_CLAUDE_VERSION", "unknown")],
    );
    ended_sandbox(&unknown, "claude version unreadable");
    assert!(
        world.records().is_empty(),
        "a Claude Code of unknown version was spawned"
    );
    // Codex failing to prepare its Linux, its macOS Seatbelt or its Windows
    // sandbox, by each of its own diagnostics.
    for marker in oneharness_core::domain::sandbox::CODEX_SANDBOX_UNAVAILABLE
        .iter()
        .chain(&oneharness_core::domain::sandbox::CODEX_SEATBELT_UNAVAILABLE)
        .chain(&oneharness_core::domain::sandbox::CODEX_WINDOWS_SANDBOX_UNAVAILABLE)
    {
        let _ = std::fs::remove_file(world.record());
        let stderr = format!("Error: {marker}: setting up the sandbox\n");
        let codex = world.sealed_run(
            &["codex:api-key", "codex:later"],
            &[],
            &[
                ("MOCK_STDOUT", "{}"),
                ("MOCK_STDERR", &stderr),
                ("MOCK_EXIT", "1"),
            ],
        );
        ended_sandbox(&codex, marker);
    }
    // Codex saying it only in its JSON events: an `error` or `turn.failed`
    // event, or a command item's output, with nothing on stderr.
    let marker = oneharness_core::domain::sandbox::CODEX_SANDBOX_UNAVAILABLE[1];
    for (label, stdout, exit) in [
        (
            "codex error event",
            format!(r#"{{"type":"error","message":"{marker}: bwrap"}}"#),
            "1",
        ),
        (
            "codex turn.failed event",
            format!(r#"{{"type":"turn.failed","error":{{"message":"{marker}: bwrap"}}}}"#),
            "1",
        ),
        (
            "codex command output",
            format!(
                r#"{{"type":"item.completed","item":{{"type":"command_execution","aggregated_output":"{marker}: bwrap","exit_code":1}}}}"#
            ),
            "0",
        ),
    ] {
        let _ = std::fs::remove_file(world.record());
        let codex = world.sealed_run(
            &["codex:api-key", "codex:later"],
            &[],
            &[("MOCK_STDOUT", &stdout), ("MOCK_EXIT", exit)],
        );
        ended_sandbox(&codex, label);
    }
    // Codex's macOS Seatbelt preparation failure, in a failed turn's event or
    // a command's output with the turn going on to exit 0: the sandbox's
    // failure either way, and nothing later runs unsandboxed.
    let seatbelt = oneharness_core::domain::sandbox::CODEX_SEATBELT_UNAVAILABLE[0];
    for (label, stdout, exit) in [
        (
            "codex seatbelt turn.failed event",
            format!(r#"{{"type":"turn.failed","error":{{"message":"{seatbelt}: profile"}}}}"#),
            "1",
        ),
        (
            "codex seatbelt command output",
            format!(
                r#"{{"type":"item.completed","item":{{"type":"command_execution","aggregated_output":"{seatbelt}: profile","exit_code":1}}}}"#
            ),
            "0",
        ),
    ] {
        let _ = std::fs::remove_file(world.record());
        let codex = world.sealed_run(
            &["codex:api-key", "codex:later"],
            &[],
            &[("MOCK_STDOUT", &stdout), ("MOCK_EXIT", exit)],
        );
        ended_sandbox(&codex, label);
    }
    // The model's own text quoting a marker is no report: the turn is ok.
    let quoted_codex = format!(
        r#"{{"type":"item.completed","item":{{"type":"agent_message","text":"it said {marker}"}}}}"#
    );
    let quoted_claude = format!(
        r#"{{"type":"assistant","message":{{"content":[{{"type":"text","text":"it said {} and {}write /proc/self/setgroups"}}]}}}}
{{"type":"result","result":"it said {} and {}write /proc/self/setgroups"}}"#,
        oneharness_core::domain::sandbox::CLAUDE_SANDBOX_FAILED,
        oneharness_core::domain::sandbox::CLAUDE_SECCOMP_FAILED,
        oneharness_core::domain::sandbox::CLAUDE_SANDBOX_FAILED,
        oneharness_core::domain::sandbox::CLAUDE_SECCOMP_FAILED
    );
    for (harness, stdout) in [
        ("codex:api-key", quoted_codex.as_str()),
        ("claude-code:api-key", quoted_claude.as_str()),
    ] {
        let _ = std::fs::remove_file(world.record());
        let quoted = world.sealed_run(
            &[harness],
            &[],
            &[
                ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
                ("MOCK_STDOUT", stdout),
            ],
        );
        if NATIVE_WINDOWS && harness.starts_with("claude-code") {
            assert_claude_refused(&world, &quoted, "claude quoting a marker");
            continue;
        }
        let report = report(&quoted);
        assert_eq!(report["results"][0]["status"], "ok", "{harness}: {report}");
        assert!(
            report["results"][0]["failure_kind"].is_null(),
            "{harness}: a quoted marker read as a sandbox failure: {report}"
        );
    }
    // A current release runs.
    let current = world.sealed_run(
        &["claude-code:api-key"],
        &[],
        &[
            ("MOCK_CLAUDE_VERSION", "2.1.314"),
            ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
            ("MOCK_STDOUT", r#"{"type":"result","result":"ok"}"#),
        ],
    );
    if NATIVE_WINDOWS {
        assert_claude_refused(&world, &current, "claude current release");
        return;
    }
    assert_eq!(
        report(&current)["results"][0]["status"],
        "ok",
        "{current:?}"
    );
}

#[test]
fn an_unsealed_run_is_handed_none_of_the_sealed_settings() {
    let world = World::new("unsealed");
    let unsealed = world.path("unsealed.toml");
    let text = std::fs::read_to_string(world.config())
        .unwrap()
        .replace("domain = \"phi\"\n", "");
    std::fs::write(&unsealed, text).unwrap();
    for (harness, stdout) in [
        ("claude-code:api-key", r#"{"type":"result","result":"ok"}"#),
        ("codex:api-key", CODEX_TURN),
    ] {
        let _ = std::fs::remove_file(world.record());
        let output = world
            .cli()
            .args(["run", "--config"])
            .arg(&unsealed)
            .args([
                "--prompt",
                "p",
                "--timeout",
                "60",
                "--format",
                "json",
                "--harness",
                harness,
            ])
            .env("MOCK_STDOUT", stdout)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let records = world.records();
        let record = &records[0];
        let argv = record["argv"].to_string();
        for sealed in [
            "--disallowedTools",
            "--strict-mcp-config",
            "workspace-write",
        ] {
            assert!(!argv.contains(sealed), "{harness}: {sealed} in {argv}");
        }
        // The declared domain still holds this run out of it (its deny rules
        // and guard), as before; none of a sealed turn's own settings join.
        let settings = &record["settings"];
        assert!(settings.get("sandbox").is_none(), "{harness}: {settings}");
        assert!(
            settings["permissions"]
                .get("blockWritesOutsideWorkingDirectories")
                .is_none(),
            "{harness}: {settings}"
        );
        assert!(
            !settings.to_string().contains("--allowlist"),
            "{harness}: {settings}"
        );
        assert_eq!(record["env"]["HOME"], json!(world.path("fakehome")));
        assert!(record["env"].get("ONEHARNESS_DOMAIN_FILES").is_none());
    }
}

#[test]
fn exec_with_a_harness_seals_its_session_from_inside_the_live_area() {
    let world = World::new("exec");
    world.initialize();
    let oh = binary("oneharness");
    let mock = binary("oneharness-mock-harness");
    let config = world.config();
    for harness in ["claude-code:api-key", "codex:api-key"] {
        let _ = std::fs::remove_file(world.record());
        let output = world.in_area(
            &[
                oh.to_str().unwrap(),
                "domain",
                "exec",
                "phi",
                "--config",
                config.to_str().unwrap(),
                "--harness",
                harness,
                "--",
                mock.to_str().unwrap(),
                "session",
            ],
            &[],
        );
        if NATIVE_WINDOWS && harness.starts_with("claude-code") {
            assert_claude_refused(&world, &output, "claude exec session");
            continue;
        }
        assert!(output.status.success(), "{harness}: {output:?}");
        let records = world.records();
        assert_eq!(records.len(), 1, "{harness}: {records:?}");
        let record = &records[0];
        let area = area_of(record);
        assert_eq!(record["cwd"], json!(area.join("work").to_str().unwrap()));
        assert_clean_configuration(record);
        if harness.starts_with("claude-code") {
            let settings: Value =
                serde_json::from_str(record["config"]["settings.json"]["file"].as_str().unwrap())
                    .unwrap();
            let mut expected = claude_sandbox(&area);
            expected["permissions"]["defaultMode"] = json!("dontAsk");
            expected["permissions"]["allow"] = if FIXTURE_GRANTS_CANARY {
                json!(["Read", format!("Bash({CANARY}:*)")])
            } else {
                json!([])
            };
            expected["permissions"]["deny"] = json!(["WebFetch", "WebSearch"]);
            expected["enableAllProjectMcpServers"] = json!(false);
            assert_eq!(settings, expected);
        } else {
            assert_codex_sealed_home(record);
        }
    }
    assert_eq!(world.live_areas(), 0);
    // Started outside any live area, nothing is spawned.
    for harness in ["claude-code:api-key", "codex:api-key"] {
        let _ = std::fs::remove_file(world.record());
        let outside = world
            .cli()
            .args(["domain", "exec", "phi", "--config"])
            .arg(world.config())
            .args(["--harness", harness, "--"])
            .arg(&mock)
            .output()
            .unwrap();
        assert_eq!(outside.status.code(), Some(2), "{outside:?}");
        // On native Windows a Claude Code session is refused for its missing
        // sandbox before where it started is looked at.
        let named = if NATIVE_WINDOWS && harness.starts_with("claude-code") {
            oneharness_core::domain::sandbox::CLAUDE_WINDOWS_REFUSAL
        } else {
            "inside an area"
        };
        assert!(
            String::from_utf8_lossy(&outside.stderr).contains(named),
            "{outside:?}"
        );
        assert!(world.records().is_empty());
        assert_eq!(world.live_areas(), 0);
    }
}

/// A domain root so deep that Claude Code's sandbox could not bind its
/// socket under the live area's `tmp` refuses a sealed Claude Code turn
/// before anything spawns, naming the socket's path, its length and the
/// platform's limit — for a run and for a `domain exec --harness` session.
/// Linux's socket is the HTTP bridge (108-byte budget), macOS's the proxy
/// mux's (104-byte budget). On native Windows a sealed Claude Code start is
/// refused for the sandbox Claude Code does not have there, before any
/// socket is planned.
#[test]
fn a_root_too_deep_for_the_claude_sandbox_socket_is_refused_before_spawn() {
    let world = World::new("deep");
    let deep = world.path(&"r".repeat(60));
    let config = world.path("deep.toml");
    let text = std::fs::read_to_string(world.config()).unwrap().replace(
        &format!("root = '{}'", world.root().display()),
        &format!("root = '{}'", deep.display()),
    );
    std::fs::write(&config, text).unwrap();
    let initialized = world
        .cli()
        .args(["domain", "init", "phi", "--json", "--config"])
        .arg(&config)
        .output()
        .unwrap();
    assert!(initialized.status.success(), "{initialized:?}");
    // The root as the engine spells it (macOS resolves `/tmp` to `/private/tmp`).
    let deep = std::fs::canonicalize(&deep).unwrap();
    let socket = oneharness_core::domain::sandbox::claude_sandbox_socket();
    let oh = binary("oneharness");
    let mock = binary("oneharness-mock-harness");
    let in_deep_area = |command: &[&str]| {
        world.in_area_with(
            &config,
            command,
            &[
                ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
                (
                    "MOCK_STDOUT",
                    r#"{"type":"result","result":"synthetic-reply"}"#,
                ),
            ],
            &json!({}),
        )
    };
    let refused = |output: &Output, label: &str| {
        if NATIVE_WINDOWS {
            assert_claude_refused(&world, output, label);
            return;
        }
        let socket = socket.expect("Claude Code binds a sandbox socket off Windows");
        assert_eq!(output.status.code(), Some(2), "{label}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        // The socket path, masked where it is random but as long as it is.
        let shown = format!(
            "{}/live/XXXXXXXXXXXXXXXX/tmp/{}",
            deep.display(),
            socket.name
        );
        assert!(stderr.contains(&format!("`{shown}`")), "{label}: {stderr}");
        assert!(
            stderr.contains(&format!("{} bytes", shown.len() + 1)),
            "{label}: {stderr}"
        );
        assert!(
            stderr.contains(&format!("{}-byte unix-socket address limit", socket.limit)),
            "{label}: {stderr}"
        );
        assert!(world.records().is_empty(), "{label} spawned a harness");
    };
    let config_text = config.to_str().unwrap();
    let run = in_deep_area(&[
        oh.to_str().unwrap(),
        "run",
        "--config",
        config_text,
        "--prompt",
        "p",
        "--harness",
        "claude-code:api-key",
    ]);
    refused(&run, "run");
    let session = in_deep_area(&[
        oh.to_str().unwrap(),
        "domain",
        "exec",
        "phi",
        "--config",
        config_text,
        "--harness",
        "claude-code:api-key",
        "--",
        mock.to_str().unwrap(),
    ]);
    refused(&session, "exec --harness");
    // Codex binds no such socket: its turn in the same area is not refused.
    let codex = in_deep_area(&[
        oh.to_str().unwrap(),
        "run",
        "--config",
        config_text,
        "--prompt",
        "p",
        "--format",
        "json",
        "--harness",
        "codex:api-key",
    ]);
    assert!(
        !String::from_utf8_lossy(&codex.stderr).contains("bridge socket"),
        "{codex:?}"
    );
}

#[test]
fn a_link_inside_a_declared_skill_is_refused_rather_than_followed() {
    let world = World::new("skill-link");
    world.initialize();
    // A link out of a declared skill to a user-level canary: copying it would
    // bring the canary into the sealed configuration.
    let (target, link) = (
        world.path("fakehome/.claude/CLAUDE.md"),
        world.path("skills/domain-one/linked.md"),
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    // Windows runners hold the symbolic-link privilege the CI job runs with.
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(target, link).unwrap();
    // Each run is one the domain's checks otherwise pass, so the copy is
    // what refuses it.
    let claude_turn = [
        ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
        (
            "MOCK_STDOUT",
            r#"{"type":"result","result":"synthetic-reply"}"#,
        ),
    ];
    let codex_turn = [("MOCK_STDOUT", CODEX_TURN)];
    for (harness, envs) in [
        ("claude-code:api-key", &claude_turn[..]),
        ("codex:api-key", &codex_turn[..]),
    ] {
        let output = world.sealed_run(&[harness], &[], envs);
        if NATIVE_WINDOWS && harness.starts_with("claude-code") {
            assert_claude_refused(&world, &output, harness);
            continue;
        }
        let report = report(&output);
        let first = &report["results"][0];
        assert_eq!(first["failure_kind"], "billing", "{harness}: {report}");
        assert_eq!(report["results"].as_array().unwrap().len(), 1, "{report}");
        assert!(world.records().is_empty(), "{harness} spawned a harness");
        assert!(!world.path("later-spawned").exists());
        assert!(
            !String::from_utf8_lossy(&output.stdout).contains(CANARY_MARK),
            "{harness}: {report}"
        );
    }
    assert_eq!(world.live_areas(), 0);
}

/// A sealed Claude Code start on native Windows was refused before any
/// harness process started, naming why and what to use instead, and left
/// no live area behind.
fn assert_claude_refused(world: &World, output: &Output, label: &str) {
    assert_eq!(output.status.code(), Some(2), "{label}: {output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(oneharness_core::domain::sandbox::CLAUDE_WINDOWS_REFUSAL),
        "{label}: {stderr}"
    );
    assert!(world.records().is_empty(), "{label} spawned a harness");
    assert!(
        !world.path("later-spawned").exists(),
        "{label} fell through"
    );
    assert_eq!(world.live_areas(), 0, "{label} left a live area");
}

/// The mock turn each harness's sealed run accepts.
fn accepted_turn(harness: &str) -> Vec<(&'static str, &'static str)> {
    if harness.starts_with("claude-code") {
        vec![
            ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
            (
                "MOCK_STDOUT",
                r#"{"type":"result","result":"synthetic-reply"}"#,
            ),
        ]
    } else {
        vec![("MOCK_STDOUT", CODEX_TURN)]
    }
}

#[test]
fn a_sealed_childs_git_identity_is_the_environments_valid_value_and_never_an_invalid_one() {
    let world = World::new("identity");
    world.initialize();
    // `domain exec`: an author the environment names wins over the host's
    // git config; a committer name with a control character is not passed
    // on, and an empty email is not either — neither falls back nor leaks.
    // The command is the mock, which records the environment it was handed.
    let exec = world
        .cli()
        .args(["domain", "exec", "phi", "--config"])
        .arg(world.config())
        .arg("--")
        .arg(binary("oneharness-mock-harness"))
        .env("GIT_AUTHOR_NAME", "Env Author")
        .env("GIT_COMMITTER_NAME", "bad\u{1}name")
        .env("GIT_COMMITTER_EMAIL", "")
        .output()
        .unwrap();
    assert!(exec.status.success(), "{exec:?}");
    let records = world.records();
    assert_eq!(records.len(), 1, "{records:?}");
    let seen = &records[0]["env"];
    assert_eq!(seen["GIT_AUTHOR_NAME"], "Env Author", "{seen}");
    assert_eq!(seen["GIT_AUTHOR_EMAIL"], "sealed.author@example.test");
    assert!(seen.get("GIT_COMMITTER_NAME").is_none(), "{seen}");
    assert!(seen.get("GIT_COMMITTER_EMAIL").is_none(), "{seen}");
    // A sealed run inheriting the same from its caller hands each harness
    // the same: the valid value, and no invalid one.
    let oh = binary("oneharness");
    let config = world.config();
    for harness in ["claude-code:api-key", "codex:api-key"] {
        let _ = std::fs::remove_file(world.record());
        let output = world.in_area_with(
            &config,
            &[
                oh.to_str().unwrap(),
                "run",
                "--config",
                config.to_str().unwrap(),
                "--prompt",
                "p",
                "--format",
                "json",
                "--harness",
                harness,
            ],
            &accepted_turn(harness),
            &json!({"env": {
                "GIT_AUTHOR_NAME": "Run Author",
                "GIT_COMMITTER_NAME": "bad\u{1}name",
            }}),
        );
        if NATIVE_WINDOWS && harness.starts_with("claude-code") {
            assert_claude_refused(&world, &output, harness);
            continue;
        }
        assert!(output.status.success(), "{harness}: {output:?}");
        let records = world.records();
        assert_eq!(records.len(), 1, "{harness}: {records:?}");
        let env = &records[0]["env"];
        assert_eq!(env["GIT_AUTHOR_NAME"], "Run Author", "{harness}: {env}");
        assert_eq!(
            env["GIT_AUTHOR_EMAIL"], "sealed.author@example.test",
            "{harness}"
        );
        assert!(env.get("GIT_COMMITTER_NAME").is_none(), "{harness}: {env}");
    }
    assert_eq!(world.live_areas(), 0);
}

#[test]
fn a_declared_skill_that_cannot_be_read_refuses_the_sealed_session_before_spawn() {
    let world = World::new("noskill");
    world.initialize();
    std::fs::remove_dir_all(world.path("skills/domain-two")).unwrap();
    std::fs::write(world.path("skills/domain-two"), "not a directory\n").unwrap();
    let oh = binary("oneharness");
    let mock = binary("oneharness-mock-harness");
    let config = world.config();
    for harness in ["claude-code:api-key", "codex:api-key"] {
        let run = world.sealed_run(&[harness], &[], &accepted_turn(harness));
        assert_eq!(run.status.code(), Some(2), "{harness}: {run:?}");
        assert!(
            String::from_utf8_lossy(&run.stderr).contains("domain-two"),
            "{harness}: {run:?}"
        );
        let exec = world.in_area(
            &[
                oh.to_str().unwrap(),
                "domain",
                "exec",
                "phi",
                "--config",
                config.to_str().unwrap(),
                "--harness",
                harness,
                "--",
                mock.to_str().unwrap(),
                "session",
            ],
            &[],
        );
        assert!(!exec.status.success(), "{harness}: {exec:?}");
        assert!(world.records().is_empty(), "{harness} spawned a harness");
    }
    assert_eq!(world.live_areas(), 0);
}

#[test]
fn an_exec_session_whose_grant_does_not_resolve_is_refused_before_spawn() {
    let world = World::new("nogrant");
    // The Codex variant's grant names a command from a variable the variant
    // unsets, so it resolves to nothing even though the caller sets it.
    world.write_config(
        &world.config(),
        "allowed_tools = [\"Bash($SEALED_GRANT_BIN:*)\"]\nunset_env = [\"SEALED_GRANT_BIN\"]",
    );
    world.initialize();
    let oh = binary("oneharness");
    let mock = binary("oneharness-mock-harness");
    let config = world.config();
    let exec = world.in_area_with(
        &config,
        &[
            oh.to_str().unwrap(),
            "domain",
            "exec",
            "phi",
            "--config",
            config.to_str().unwrap(),
            "--harness",
            "codex:api-key",
            "--",
            mock.to_str().unwrap(),
            "session",
        ],
        &[],
        &json!({"env": {"SEALED_GRANT_BIN": CANARY}}),
    );
    assert_eq!(exec.status.code(), Some(2), "{exec:?}");
    assert!(
        String::from_utf8_lossy(&exec.stderr).contains("does not resolve"),
        "{exec:?}"
    );
    assert!(world.records().is_empty());
    assert_eq!(world.live_areas(), 0);
}

#[test]
fn a_sealed_codex_turn_under_another_mode_keeps_that_modes_narrower_or_equal_sandbox() {
    let world = World::new("modes");
    world.initialize();
    for (mode, sandbox) in [("auto", "workspace-write"), ("plan", "read-only")] {
        let _ = std::fs::remove_file(world.record());
        let output = world.sealed_run(
            &["codex:api-key"],
            &["--mode", mode],
            &[("MOCK_STDOUT", CODEX_TURN)],
        );
        assert!(output.status.success(), "{mode}: {output:?}");
        let records = world.records();
        assert_eq!(records.len(), 1, "{mode}: {records:?}");
        let argv = records[0]["argv"].as_array().unwrap();
        assert_eq!(after(argv, "--sandbox"), [sandbox], "{mode}: {argv:?}");
        assert!(!argv.iter().any(|arg| arg == "-s"), "{mode}: {argv:?}");
        assert_codex_sealed_home(&records[0]);
    }
}

#[test]
fn the_streaming_and_parallel_drivers_end_a_sandbox_failure_as_sealed_runs_do() {
    let world = World::new("drivers");
    world.initialize();
    // The sealed harness each driver runs: Claude Code, or on native Windows
    // (where it has no sandbox) Codex, each refusing as it prints it.
    let (first, later) = if NATIVE_WINDOWS {
        ("codex:api-key", "codex:later")
    } else {
        ("claude-code:api-key", "claude-code:later")
    };
    let unavailable = if NATIVE_WINDOWS {
        [
            ("MOCK_STDOUT", "{}"),
            (
                "MOCK_STDERR",
                "windows sandbox failed: sandbox setup required\n",
            ),
            ("MOCK_EXIT", "1"),
        ]
    } else {
        [
            ("MOCK_STDOUT", CLAUDE_SANDBOX_UNAVAILABLE.trim_end()),
            ("MOCK_STDERR", "Error: sandbox required but unavailable\n"),
            ("MOCK_EXIT", "1"),
        ]
    };
    // Streaming: the chain stops at the sandbox failure.
    let streamed = world.sealed_run(&[first, later], &["--stream"], &unavailable);
    let text = String::from_utf8_lossy(&streamed.stdout);
    let results: Vec<Value> = text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|event| event["type"] == "result")
        .collect();
    assert_eq!(results.len(), 1, "{text}");
    let ended = &results[0]["report"]["results"];
    assert_eq!(ended.as_array().map(Vec::len), Some(1), "{text}");
    assert_eq!(ended[0]["failure_kind"], "sandbox", "{text}");
    assert!(
        !world.path("later-spawned").exists(),
        "the streaming chain fell through"
    );
    // Parallel: every unit is judged, and each ends `sandbox`.
    let parallel = world.sealed_run(&[first, later], &["--run-mode", "parallel"], &unavailable);
    let report = report(&parallel);
    let results = report["results"].as_array().unwrap();
    assert_eq!(results.len(), 2, "{report}");
    for result in results {
        assert_eq!(result["failure_kind"], "sandbox", "{report}");
        assert_eq!(result["status"], "nonzero", "{report}");
    }
    assert_eq!(world.live_areas(), 0);
}

/// `text` with each `/opt/` and `/bin/` path made absolute on this
/// platform, so a rule naming one resolves as an executable wherever the
/// journey runs.
fn host(text: &str) -> String {
    if NATIVE_WINDOWS {
        text.replace("/opt/", "C:/opt/").replace("/bin/", "C:/bin/")
    } else {
        text.to_string()
    }
}

/// A Codex hook payload asking to run shell `command`, its paths made
/// absolute on this platform.
fn shell_call(command: &str) -> Value {
    json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": host(command)}})
}

/// Whether the guard's `output` is the deny Codex reads, nested under
/// `hookSpecificOutput`, with a reason naming no domain.
fn denied(output: &Output) -> bool {
    if output.stdout.is_empty() {
        return false;
    }
    let verdict: Value = serde_json::from_slice(&output.stdout).unwrap();
    let nested = &verdict["hookSpecificOutput"];
    assert_eq!(nested["hookEventName"], "PreToolUse");
    assert_eq!(nested["permissionDecision"], "deny");
    let reason = nested["permissionDecisionReason"].as_str().unwrap();
    assert!(
        !reason.contains("phi"),
        "the deny names its domain: {reason}"
    );
    true
}

#[test]
fn the_allowlist_guard_holds_shell_calls_to_their_grant_and_refuses_an_unnamed_tool() {
    let world = World::new("allowlist");
    let asked = |payload: &Value| {
        let output = world.guard(
            &[
                "--allowlist",
                &host("Bash(/opt/sealed/canary:*)"),
                &host("Bash(/opt/sealed/bare)"),
                &host("Bash(/bin/sh:*)"),
            ],
            payload,
        );
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        denied(&output)
    };
    // A granted executable runs; anything else in command position does not.
    assert!(!asked(&shell_call("/opt/sealed/canary --flag")));
    assert!(asked(&shell_call("curl http://127.0.0.1:9")));
    // A grant with no `:*` runs its executable bare, never with arguments.
    assert!(!asked(&shell_call("/opt/sealed/bare")));
    assert!(!asked(&shell_call(
        "/opt/sealed/bare | /opt/sealed/canary x"
    )));
    assert!(asked(&shell_call("/opt/sealed/bare --flag")));
    // A backslash-newline the shell removes would join `$` to the `(` of a
    // substitution running curl.
    assert!(asked(&shell_call(
        "/opt/sealed/canary $\\\n(curl http://127.0.0.1:9)"
    )));
    // Granted commands of literal words pass joined by every operator.
    for passes in [
        "/opt/sealed/canary a || /opt/sealed/canary b",
        "/opt/sealed/canary a; /opt/sealed/canary b",
        "/opt/sealed/canary a & /opt/sealed/canary b",
        "/opt/sealed/canary a\n/opt/sealed/canary b",
        "/opt/sealed/canary '$HOME' x=1",
        // A granted shell runs a literal script.
        "/bin/sh /opt/sealed/script.sh -c",
    ] {
        assert!(!asked(&shell_call(passes)), "{passes}");
    }
    // Quoting and escaping pass as the host's shell removes them: on
    // Windows the model may pick PowerShell, `cmd` or a POSIX shell and the
    // guard is not told which, so only what all three read alike passes: a
    // path with `/`, or quoted once after `&`, never an unquoted `\` (a
    // POSIX escape) or a doubled quote (PowerShell's escape, a POSIX join).
    let (quoted, unreadable): (&[&str], &[&str]) = if NATIVE_WINDOWS {
        (
            &[
                "& '/opt/sealed/canary' 'it s' \"a (x86) b\"",
                "& 'C:\\OPT\\Sealed\\CANARY' x",
                "C:/OPT/Sealed/CANARY x",
                // Pattern, tilde and brace characters quoted are literal.
                "/opt/sealed/canary '*.sh' \"~\" '[a]' '{b,c}'",
            ],
            &[
                "& '/opt/sealed/canary' 'it''s'",
                "C:\\OPT\\Sealed\\CANARY x",
                "'/opt/sealed/canary' \"a \\\"q\\\" \\$b\" c\\ d",
                "/opt/sealed/canary \"a\"\"b\"",
                "/opt/sealed/canary %USERPROFILE%",
                "/opt/sealed/canary $env:USERPROFILE",
                "& { /opt/sealed/canary }",
                "& $exe",
                "/opt/sealed/canary @args",
                "/opt/sealed/canary a^&b",
                "cmd /c /opt/sealed/canary",
                "iex '/opt/sealed/canary'",
                "Invoke-Expression x",
                "powershell -EncodedCommand ZQBjAGgAbwA=",
            ],
        )
    } else {
        (
            &[
                "'/opt/sealed/canary' \"a \\\"q\\\" \\$b\" c\\ d",
                // Pattern, tilde and brace characters quoted or escaped are
                // literal.
                "/opt/sealed/canary '*.sh' \"~\" \\? '[a]' \"{b,c}\"",
            ],
            &[],
        )
    };
    for passes in quoted {
        assert!(!asked(&shell_call(passes)), "{passes}");
    }
    for denied_call in unreadable {
        assert!(asked(&shell_call(denied_call)), "{denied_call}");
    }
    // Anything whose commands cannot be read from its text is denied.
    for denied_call in [
        // Any expansion or substitution in any word of a granted
        // command, even one whose value is only text, and any redirection.
        "/opt/sealed/canary \"${HOME}/x\"",
        "/opt/sealed/canary $HOME",
        "/opt/sealed/canary > out.txt",
        "/opt/sealed/canary 2>&1",
        "/opt/sealed/canary \"$(curl http://127.0.0.1:9)\"",
        "/opt/sealed/canary `curl http://127.0.0.1:9`",
        "/opt/sealed/canary $((1 + 1))",
        "/opt/sealed/canary $[1 + 1]",
        "/opt/sealed/canary <(curl http://127.0.0.1:9)",
        "/opt/sealed/canary >(curl http://127.0.0.1:9)",
        "/opt/sealed/canary \"${X@P}\"",
        "/opt/sealed/canary ${X:$Y}",
        // Unquoted, a pathname pattern, tilde or brace expands into other
        // text: a granted shell would run whatever script the glob names.
        "/bin/sh /opt/sealed/*.sh",
        "/bin/sh /opt/sealed/scrip?.sh",
        "/opt/sealed/canary [ab]",
        "/opt/sealed/canary ~",
        "/opt/sealed/canary ~root/x",
        "/opt/sealed/canary a{b,c}",
        // A subshell or group, and a malformed quote or operator.
        "( /opt/sealed/canary )",
        "{ /opt/sealed/canary; }",
        "/opt/sealed/canary 'unclosed",
        "/opt/sealed/canary \"unclosed",
        "/opt/sealed/canary && && /opt/sealed/canary",
        // A double-quoted backslash the shell keeps names another program.
        "\"/opt/sealed/can\\ary\"",
        // A granted shell told to read a command string or its standard
        // input.
        "/bin/sh -c 'curl http://127.0.0.1:9'",
        "/bin/sh -ec curl",
        "/bin/sh $FLAGS 'curl http://127.0.0.1:9'",
        "/opt/sealed/canary | /bin/sh",
        "eval /opt/sealed/canary",
    ] {
        assert!(asked(&shell_call(denied_call)), "{denied_call}");
    }
    // `apply_patch` is the sandbox's to hold, not the allowlist's; any other
    // tool — an MCP tool, or one Codex adds later — is refused.
    assert!(!asked(
        &json!({"tool_name": "apply_patch", "tool_input": {"patch": "x"}})
    ));
    for tool in ["mcp__canary__fetch", "web_fetch"] {
        assert!(
            asked(&json!({"tool_name": tool, "tool_input": {"url": "http://127.0.0.1:9"}})),
            "{tool}"
        );
    }
    // A call naming no tool, or an empty one, is no call the allowlist can
    // place: it is refused rather than passed as some other tool.
    assert!(asked(
        &json!({"tool_input": {"command": "curl http://127.0.0.1:9"}})
    ));
    assert!(asked(
        &json!({"tool_name": "", "tool_input": {"command": "curl http://127.0.0.1:9"}})
    ));
    assert!(asked(
        &json!({"tool_name": 7, "tool_input": {"command": "curl http://127.0.0.1:9"}})
    ));
}

#[test]
fn an_allowlist_rule_the_grant_does_not_resolve_is_a_usage_error() {
    let world = World::new("allowlist-usage");
    for rule in ["Bash($UNRESOLVED:*)", "Bash($UNRESOLVED)"] {
        let output = world.guard(&["--allowlist", rule], &shell_call("/bin/true"));
        assert_eq!(output.status.code(), Some(2), "{rule}: {output:?}");
        assert!(output.stdout.is_empty(), "{rule}: {output:?}");
    }
}
