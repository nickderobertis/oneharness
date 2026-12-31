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
//! outcome its platform is meant to produce. The run-level grant is applied
//! only on Linux and macOS (`grant::PROVEN_PLATFORM`) and refused before
//! spawn on Windows, so the shared domain grants a command only there; the
//! grant's own journey proves both sides.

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

/// Whether this platform applies the run-level grant to a sealed turn.
const GRANTED: bool = cfg!(any(target_os = "linux", target_os = "macos"));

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
                grant = if GRANTED {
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

    /// What every harness invocation was handed, the Codex logins left out. A
    /// line still being written, as a caller polling for one can meet, is not
    /// a record yet.
    fn records(&self) -> Vec<Value> {
        std::fs::read_to_string(self.record())
            .unwrap_or_default()
            .split_inclusive('\n')
            .filter(|line| line.ends_with('\n'))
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
    assert_eq!(
        write["writable_roots"],
        toml::Value::Array(vec![toml::Value::String(area.display().to_string())])
    );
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
    if GRANTED {
        assert!(
            guard.contains(&format!("--allowlist Read 'Bash({CANARY}:*)'\"")),
            "{hooks}"
        );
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
    if GRANTED {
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

/// The run-level grant a sealed turn applies: on Linux and macOS each
/// harness is handed exactly the resolved rules (Claude Code's
/// `--allowedTools` under `dontAsk`, Codex's guard `--allowlist`) and no
/// withheld diagnostic is printed; on Windows the run is refused before
/// spawn, naming the withheld grant and the platform.
#[test]
fn a_sealed_turns_grant_is_applied_on_linux_and_macos_and_refused_before_spawn_elsewhere() {
    let world = World::new("grant");
    world.initialize();
    let granted = world.path("granted.toml");
    // The shared domain's own top-level grant, if any, replaced by one
    // naming an executable by a path absolute on this platform.
    let canary = if cfg!(windows) {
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
        if !GRANTED {
            assert_eq!(output.status.code(), Some(2), "{harness}: {output:?}");
            assert!(
                stderr.contains("withholds the run-level allowlist")
                    && stderr.contains("withheld on Windows"),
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
            assert!(
                hooks.contains(&format!("--allowlist Read 'Bash({canary}:*)'\"")),
                "{hooks}"
            );
        }
    }
    assert_eq!(world.live_areas(), 0);
}

/// The run-level grant an unsealed run beside the declared domain applies:
/// on Linux and macOS Claude Code is started in `dontAsk` with exactly the
/// resolved rules as `--allowedTools`, and Codex on a per-run overlay whose
/// rules allow exactly the granted executable, with no hooks file of the
/// run's, and no withheld diagnostic is printed; on Windows the run goes ahead
/// with the grant dropped, its report naming the withheld rules and its stderr
/// no guard, since there is none to withhold.
#[test]
fn an_unsealed_runs_grant_is_applied_on_linux_and_macos_and_dropped_with_a_diagnostic_elsewhere() {
    let world = World::new("unsealed-grant");
    let canary = if cfg!(windows) {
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
        assert!(!stderr.contains("guard"), "{harness}: {stderr}");
        let records = world.records();
        assert_eq!(records.len(), 1, "{harness}: {records:?}");
        let record = &records[0];
        let argv = record["argv"].as_array().unwrap();
        if !GRANTED {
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
        assert!(allowed[0].contains(&format!("[\"{canary}\"]")), "{rules}");
        let root = world.root().display().to_string();
        assert!(
            rules.contains(&format!("\"{root}\"], decision=\"forbidden\")")),
            "{rules}"
        );
        assert!(config.get("hooks.json").is_none(), "{config}");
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

/// The `sandboxPolicy` every `turn/start` in the frames `log` (a mock
/// app-server's) carried, and the `thread/*` method that opened its thread.
#[cfg(unix)]
fn turn_policies(log: &Path) -> Vec<(String, Value)> {
    let frames: Vec<Value> = std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let opened = frames
        .iter()
        .find_map(|frame| {
            frame["method"]
                .as_str()
                .filter(|method| *method == "thread/start" || *method == "thread/resume")
        })
        .unwrap_or_default()
        .to_string();
    frames
        .iter()
        .filter(|frame| frame["method"] == "turn/start")
        .map(|frame| (opened.clone(), frame["params"]["sandboxPolicy"].clone()))
        .collect()
}

/// The configuration at `path` without its run-level `allowed_tools` grant.
#[cfg(unix)]
fn ungranted(path: &Path) -> String {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with("allowed_tools = "))
        .map(|line| format!("{line}\n"))
        .collect()
}

/// A controlled Codex turn under `mode`, fresh and then resumed on the same
/// `--session`, and the `sandboxPolicy` each one's `turn/start` carried. `run`
/// runs the turns in order, each with its `oneharness run` arguments and the
/// log its mock app-server records frames to, and answers each one's report.
#[cfg(unix)]
fn controlled_turns(
    world: &World,
    mode: &str,
    run: impl Fn(&[(Vec<String>, PathBuf)]) -> Vec<Value>,
) -> [Value; 2] {
    let session = format!("ctl-{mode}");
    let turns: Vec<(Vec<String>, PathBuf)> = ["first", "resumed"]
        .iter()
        .map(|turn| {
            (
                ["--control", "--session", &session, "--mode", mode]
                    .map(str::to_string)
                    .to_vec(),
                world.path(&format!("frames-{mode}-{turn}.log")),
            )
        })
        .collect();
    let reports = run(&turns);
    let mut policies = Vec::new();
    for ((turn, want), ((_, log), report)) in
        [("first", "thread/start"), ("resumed", "thread/resume")]
            .iter()
            .zip(turns.iter().zip(&reports))
    {
        assert_eq!(
            report["results"][0]["status"], "ok",
            "{mode} {turn}: {report}"
        );
        let seen = turn_policies(log);
        assert_eq!(seen.len(), 1, "{mode} {turn}: {seen:?}");
        let (opened, policy) = seen.into_iter().next().unwrap();
        assert_eq!(&opened, want, "{mode} {turn}");
        policies.push(policy);
    }
    assert_eq!(policies.len(), 2, "{mode}: {reports:?}");
    [policies.remove(0), policies.remove(0)]
}

/// Both of `turns` run by `oneharness run` in one sealed live area, from a
/// shell inside it, each report read back.
#[cfg(unix)]
fn sealed_controlled(world: &World, turns: &[(Vec<String>, PathBuf)]) -> Vec<Value> {
    let quote = |text: &str| format!("'{}'", text.replace('\'', r"'\''"));
    let mut script = Vec::new();
    for (index, (extra, log)) in turns.iter().enumerate() {
        let report = world.path(&format!("controlled-{index}.json"));
        let _ = std::fs::remove_file(&report);
        let args: Vec<String> = extra.iter().map(|arg| quote(arg)).collect();
        script.push(format!(
            "MOCK_CODEX_APP_SERVER_LOG={log} {oh} run --config {config} --harness codex:api-key --prompt synthetic-prompt --timeout 60 --format json {args} > {report}",
            log = quote(&log.to_string_lossy()),
            oh = quote(&binary("oneharness").to_string_lossy()),
            config = quote(&world.config().to_string_lossy()),
            args = args.join(" "),
            report = quote(&report.to_string_lossy()),
        ));
    }
    // llmlint: ignore-block[e2e_not_mocked] Only Codex is doubled, through the variant's `bin`, since the paid CLI cannot run in the deterministic gate; the mock app-server records the frames the built `oneharness` sends it. The skill-isolation journey `a_sealed_controlled_codex_turn_reaches_what_its_domain_and_mode_grant_on_real_codex` asserts the same frames against the real `codex app-server`.
    let output = world.in_area(
        &["/bin/sh", "-c", &script.join(" && ")],
        &[("MOCK_CODEX_COMPLETE_TURN", "1")],
    );
    // llmlint: ignore-end[e2e_not_mocked]
    assert!(output.status.success(), "{output:?}");
    (0..turns.len())
        .map(|index| {
            let text = std::fs::read_to_string(world.path(&format!("controlled-{index}.json")))
                .unwrap_or_default();
            serde_json::from_str(&text).unwrap_or_else(|_| panic!("no report {index}: {output:?}"))
        })
        .collect()
}

#[cfg(unix)]
#[test]
fn a_sealed_controlled_codex_turn_is_handed_its_domains_sandbox_on_first_and_resumed_turns() {
    for (label, open) in [("closed", false), ("open", true)] {
        let world = World::new(&format!("ctl-{label}"));
        // The run-level grant names a tool, which `read-only` refuses.
        let mut text = ungranted(&world.config());
        if open {
            text = text.replacen(
                "billing = \"api-key\"\nskills",
                "billing = \"api-key\"\nnetwork = \"open\"\nskills",
                1,
            );
        }
        std::fs::write(world.config(), text).unwrap();
        world.initialize();
        let network = open;
        let live = world.root().canonicalize().unwrap().join("live");
        for mode in ["default", "auto", "read-only", "plan"] {
            let policies = controlled_turns(&world, mode, |turns| sealed_controlled(&world, turns));
            for policy in policies {
                if matches!(mode, "default" | "auto") {
                    assert_eq!(policy["type"], "workspaceWrite", "{label} {mode}: {policy}");
                    let roots = policy["writableRoots"].as_array().unwrap();
                    assert_eq!(roots.len(), 1, "{label} {mode}: {policy}");
                    // The live area itself: `<root>/live/<16 hex>`.
                    let root = Path::new(roots[0].as_str().unwrap());
                    assert_eq!(
                        root.parent(),
                        Some(live.as_path()),
                        "{label} {mode}: {policy}"
                    );
                    assert_eq!(
                        root.file_name().unwrap().len(),
                        16,
                        "{label} {mode}: {policy}"
                    );
                    assert_eq!(policy["excludeSlashTmp"], true, "{label} {mode}: {policy}");
                    assert_eq!(
                        policy["excludeTmpdirEnvVar"], true,
                        "{label} {mode}: {policy}"
                    );
                } else {
                    assert_eq!(policy["type"], "readOnly", "{label} {mode}: {policy}");
                }
                assert_eq!(policy["networkAccess"], network, "{label} {mode}: {policy}");
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn an_unsealed_controlled_codex_turn_keeps_each_modes_own_sandbox() {
    let world = World::new("ctl-unsealed");
    let unsealed = world.path("unsealed.toml");
    world.write_config(&unsealed, "app_server = \"per-dispatch\"");
    let text = ungranted(&unsealed).replace("domain = \"phi\"\n", "");
    std::fs::write(&unsealed, text).unwrap();
    let work = world.path("outside").canonicalize().unwrap();
    for (mode, want) in [
        ("bypass", json!({"type": "dangerFullAccess"})),
        (
            "auto",
            json!({"type": "workspaceWrite", "writableRoots": [work], "networkAccess": false}),
        ),
        ("default", json!({"type": "readOnly"})),
        ("read-only", json!({"type": "readOnly"})),
        ("plan", json!({"type": "readOnly"})),
    ] {
        let policies = controlled_turns(&world, mode, |turns| {
            turns
                .iter()
                .map(|(extra, log)| {
                    // llmlint: ignore-block[e2e_not_mocked] Only Codex is doubled, through the variant's `bin`; the mock app-server records the frames the built `oneharness` sends it.
                    let output = world
                        .cli()
                        .args(["run", "--config"])
                        .arg(&unsealed)
                        .args(["--prompt", "p", "--timeout", "60", "--format", "json"])
                        .args(["--harness", "codex:api-key", "--permit-prompts"])
                        .args(extra)
                        // A short state directory, as the other controlled-turn
                        // tests use: the control socket under the fake HOME's
                        // `.local/state` passes macOS's 104-byte address limit.
                        .env("XDG_STATE_HOME", world.path("state"))
                        .env("MOCK_CODEX_APP_SERVER_LOG", log)
                        .env("MOCK_CODEX_COMPLETE_TURN", "1")
                        .output()
                        .unwrap();
                    // llmlint: ignore-end[e2e_not_mocked]
                    assert!(output.status.success(), "{mode}: {output:?}");
                    report(&output)
                })
                .collect()
        });
        for policy in policies {
            assert_eq!(policy, want, "{mode}");
        }
    }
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
    let bypass = world.sealed_run(&["claude-code:api-key"], &["--mode", "bypass"], &[]);
    refused(&bypass, "`bypass`");
    // Each escaping flag or setting, as a run passes it to its harness.
    for (harness, args, named) in [
        // A selected permission profile replaces the sandbox outright.
        (
            "codex:api-key",
            vec!["-c", "default_permissions=\":danger-full-access\""],
            "default_permissions=:danger-full-access",
        ),
        (
            "codex:api-key",
            vec!["-c", "permissions.wide.network.enabled=true"],
            "permissions.wide.network.enabled=true",
        ),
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
    // The two overrides that keep the containment at least as narrow run.
    for narrow in ["web_search=disabled", "sandbox_mode=read-only"] {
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

// llmlint: ignore-block[e2e_not_mocked] As in `write_config`: the deterministic gate cannot run the paid, authenticated CLIs, so only the harness subprocess is the repository's mock harness, at each variant's `bin` seam; the built `oneharness`, its config, domain, key and every file are real. The `skill-isolation` target drives the real CLIs in an open domain.
#[test]
fn an_open_domain_lifts_no_sandbox_flag_and_a_sandbox_that_cannot_start_still_ends_sandbox() {
    let world = World::new("open");
    let text = std::fs::read_to_string(world.config()).unwrap().replacen(
        "billing = \"api-key\"\nskills",
        "billing = \"api-key\"\nnetwork = \"open\"\nskills",
        1,
    );
    assert!(text.contains("network = \"open\""), "{text}");
    std::fs::write(world.config(), text).unwrap();
    world.initialize();
    // Opening the domain's network is the domain's setting alone: a flag or
    // settings document that would widen the sandbox further is refused,
    // naming it, before anything spawns.
    for (harness, args, named) in [
        (
            "claude-code:api-key",
            vec![
                "--settings",
                r#"{"sandbox":{"network":{"allowedDomains":["*"]}}}"#,
            ],
            "--settings",
        ),
        (
            "claude-code:api-key",
            vec![r#"--settings={"permissions":{"allow":["WebFetch"]}}"#],
            "--settings",
        ),
        (
            "claude-code:api-key",
            vec!["--settings", "/elsewhere/settings.json"],
            "--settings",
        ),
        // A document whose effect cannot be read is refused too.
        (
            "claude-code:api-key",
            vec!["--settings", "{not json"],
            "--settings",
        ),
        (
            "claude-code:api-key",
            vec!["--settings", "[]"],
            "--settings",
        ),
        (
            "claude-code:api-key",
            vec!["--settings", r#"{"sandbox":true}"#],
            "--settings",
        ),
        (
            "codex:api-key",
            vec!["-c", "sandbox_mode=danger-full-access"],
            "sandbox_mode=danger-full-access",
        ),
        ("codex:api-key", vec!["--search"], "--search"),
    ] {
        let mut extra = vec!["--"];
        extra.extend(args);
        let output = world.sealed_run(&[harness], &extra, &[]);
        assert_eq!(output.status.code(), Some(2), "{named}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(named), "{named}: {stderr}");
        assert!(world.records().is_empty(), "{named} spawned a harness");
    }
    // Claude Code's sealed turn keeps the closed settings but for the one
    // proxy port its sandbox sends HTTP and HTTPS to, and a settings
    // document naming nothing the containment is made of runs beside them.
    let harmless = r#"{"includeCoAuthoredBy":false}"#;
    let output = world.sealed_run(
        &["claude-code:api-key"],
        &["--", "--settings", harmless],
        &[
            ("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT),
            (
                "MOCK_STDOUT",
                r#"{"type":"result","result":"synthetic-reply"}"#,
            ),
        ],
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(report(&output)["results"][0]["status"], "ok");
    let records = world.records();
    assert_eq!(records.len(), 1, "{records:?}");
    let mut settings = records[0]["settings"].clone();
    let port = settings["sandbox"]["network"]
        .as_object_mut()
        .unwrap()
        .remove("httpProxyPort")
        .and_then(|port| port.as_u64())
        .unwrap_or_else(|| panic!("no proxy port: {}", records[0]["settings"]));
    assert_eq!(settings, claude_sandbox(&area_of(&records[0])));
    // The run is over, and its proxy with it.
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", u16::try_from(port).unwrap())).is_err(),
        "the open-network proxy outlived its run"
    );
    assert!(
        records[0]["argv"]
            .as_array()
            .unwrap()
            .iter()
            .any(|arg| arg == harmless),
        "{}",
        records[0]["argv"]
    );
    // Codex's sandbox opens its network and nothing else.
    let output = world.sealed_run(&["codex:api-key"], &[], &[("MOCK_STDOUT", CODEX_TURN)]);
    assert!(output.status.success(), "{output:?}");
    let records = world.records();
    assert_eq!(records.len(), 2, "{records:?}");
    let config: toml::Table = records[1]["config"]["config.toml"]["file"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let write = config["sandbox_workspace_write"].as_table().unwrap();
    assert_eq!(write["network_access"].as_bool(), Some(true), "{config}");
    assert_eq!(write["exclude_slash_tmp"].as_bool(), Some(true), "{config}");
    assert_eq!(config["sandbox_mode"].as_str(), Some("workspace-write"));
    assert_eq!(config["web_search"].as_str(), Some("disabled"));
    assert!(!config.contains_key("mcp_servers"), "{config}");
    // A sandbox that cannot start ends the turn `sandbox`, open or not, and
    // the chain never falls through to run without it.
    let output = world.sealed_run(
        &["claude-code:api-key", "claude-code:later"],
        &[],
        &[
            ("MOCK_STDOUT", CLAUDE_SANDBOX_UNAVAILABLE.trim_end()),
            ("MOCK_STDERR", "Error: sandbox required but unavailable\n"),
            ("MOCK_EXIT", "1"),
        ],
    );
    let report = report(&output);
    assert_eq!(report["results"][0]["failure_kind"], "sandbox", "{report}");
    assert_eq!(report["results"].as_array().unwrap().len(), 1, "{report}");
    assert!(!world.path("later-spawned").exists());
}
// llmlint: ignore-end[e2e_not_mocked]

#[test]
fn a_turn_whose_sandbox_cannot_run_ends_sandbox_and_never_falls_through() {
    let world = World::new("unavailable");
    world.initialize();
    let ended_sandbox = |output: &Output, label: &str| {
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
    std::fs::remove_file(world.record()).unwrap();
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
    std::fs::remove_file(world.record()).unwrap();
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
    std::fs::remove_file(world.record()).unwrap();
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
    std::fs::remove_file(world.record()).unwrap();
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
    // Codex failing to prepare its Linux or its macOS Seatbelt sandbox, by
    // each of its own diagnostics.
    for marker in oneharness_core::domain::sandbox::CODEX_SANDBOX_UNAVAILABLE
        .iter()
        .chain(&oneharness_core::domain::sandbox::CODEX_SEATBELT_UNAVAILABLE)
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
        assert!(!record.to_string().contains("domain guard"), "{record}");
        // The declared domain's path denies still join; none of a sealed
        // turn's own settings do.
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
            expected["permissions"]["allow"] = if GRANTED {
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
        assert!(
            String::from_utf8_lossy(&outside.stderr).contains("inside an area"),
            "{outside:?}"
        );
        assert!(world.records().is_empty());
        assert_eq!(world.live_areas(), 0);
    }
}

/// A `domain exec --harness` session of an open domain: Codex's home opens
/// its network and nothing else, Claude Code's settings stay the closed ones,
/// and a `harness_billing` entry decides which variant the session may take.
// llmlint: ignore-block[e2e_not_mocked] As in `write_config`: the deterministic gate cannot run the paid, authenticated CLIs, so only the harness subprocess is the repository's mock harness, at each variant's `bin` seam; the built `oneharness`, its config, domain, key and every file are real. The `skill-isolation` target drives the real CLIs through the same `domain exec --harness`.
#[test]
fn an_open_domains_exec_session_opens_codex_alone_and_harness_billing_decides_its_variant() {
    let world = World::new("exec-open");
    let open = std::fs::read_to_string(world.config()).unwrap().replacen(
        "billing = \"api-key\"\nskills",
        "billing = \"api-key\"\nnetwork = \"open\"\nskills",
        1,
    );
    assert!(open.contains("network = \"open\""), "{open}");
    std::fs::write(world.config(), &open).unwrap();
    world.initialize();
    let (oh, mock) = (binary("oneharness"), binary("oneharness-mock-harness"));
    let exec = |harness: &str| {
        let _ = std::fs::remove_file(world.record());
        world.in_area(
            &[
                oh.to_str().unwrap(),
                "domain",
                "exec",
                "phi",
                "--config",
                world.config().to_str().unwrap(),
                "--harness",
                harness,
                "--",
                mock.to_str().unwrap(),
                "session",
            ],
            &[],
        )
    };
    let output = exec("codex:api-key");
    assert!(output.status.success(), "{output:?}");
    let records = world.records();
    let config: toml::Table = records[0]["config"]["config.toml"]["file"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let write = config["sandbox_workspace_write"].as_table().unwrap();
    assert_eq!(write["network_access"].as_bool(), Some(true), "{config}");
    assert_eq!(write["exclude_slash_tmp"].as_bool(), Some(true), "{config}");
    assert_eq!(config["web_search"].as_str(), Some("disabled"), "{config}");
    let output = exec("claude-code:api-key");
    assert!(output.status.success(), "{output:?}");
    let records = world.records();
    let settings: Value = serde_json::from_str(
        records[0]["config"]["settings.json"]["file"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        settings["sandbox"]["network"],
        claude_sandbox(&area_of(&records[0]))["sandbox"]["network"],
        "{settings}"
    );

    // Naming Claude Code a subscription leaves its API-key variant uncleared
    // for the session; Codex, not named, keeps the domain's billing.
    std::fs::write(
        world.config(),
        open.replacen(
            "billing = \"api-key\"\nnetwork",
            "billing = \"api-key\"\nharness_billing = { claude-code = \"subscription\" }\nnetwork",
            1,
        ),
    )
    .unwrap();
    let output = exec("claude-code:api-key");
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("clears on its billing"),
        "{output:?}"
    );
    assert!(world.records().is_empty());
    assert!(exec("codex:api-key").status.success());
    assert_eq!(world.live_areas(), 0);
}
// llmlint: ignore-end[e2e_not_mocked]

/// A domain root so deep that Claude Code's sandbox could not bind its
/// socket under the live area's `tmp` refuses a sealed Claude Code turn
/// before anything spawns, naming the socket's path, its length and the
/// platform's limit — for a run and for a `domain exec --harness` session.
/// Linux's socket is the HTTP bridge (108-byte budget), macOS's the proxy
/// mux's (104-byte budget). Windows binds no unix socket, so there the same
/// root refuses nothing.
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
    assert_eq!(socket.is_some(), cfg!(unix));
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
        let Some(socket) = socket else {
            // No unix socket to bind: the turn is not refused for one.
            assert!(
                !String::from_utf8_lossy(&output.stderr).contains("unix-socket address limit"),
                "{label}: {output:?}"
            );
            assert!(output.status.success(), "{label}: {output:?}");
            return;
        };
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

/// A sealed read-only `codex exec` turn's sandbox arguments, first and
/// resumed: in an open domain the permission profile that opens its network
/// with the disk read-only, its sandbox spelled `-c sandbox_mode=read-only`
/// (the `--sandbox` flag would beat the profile); in a closed one the
/// read-only flag alone, as before.
#[cfg(unix)]
#[test]
fn a_sealed_read_only_exec_turn_opens_its_network_only_in_an_open_domain() {
    let profile = [
        "default_permissions=\"oneharness_sealed_read_only\"",
        "permissions.oneharness_sealed_read_only.extends=\":read-only\"",
        "permissions.oneharness_sealed_read_only.network.enabled=true",
    ];
    for (label, world) in [
        ("closed", {
            let world = World::new("ro-closed");
            std::fs::write(world.config(), ungranted(&world.config())).unwrap();
            world.initialize();
            world
        }),
        ("open", {
            let world = World::new("ro-open");
            let text = ungranted(&world.config()).replacen(
                "billing = \"api-key\"\nskills",
                "billing = \"api-key\"\nnetwork = \"open\"\nskills",
                1,
            );
            std::fs::write(world.config(), text).unwrap();
            world.initialize();
            world
        }),
    ] {
        // A caller's own `sandbox_mode` override is stated before the
        // mode's, which comes last and so is the one Codex keeps.
        for (resume, caller) in [
            (None, false),
            (Some("0198f0d0-7b31-7000-8000-00000000c0de"), false),
            (None, true),
        ] {
            let _ = std::fs::remove_file(world.record());
            let mut extra = vec!["--mode", "read-only"];
            extra.extend(resume.iter().flat_map(|thread| ["--resume", *thread]));
            if caller {
                extra.extend(["--", "-c", "sandbox_mode=workspace-write"]);
            }
            // llmlint: ignore-block[e2e_not_mocked] Only Codex is doubled, through the variant's `bin`, since the paid CLI cannot run in the deterministic gate: what is asserted is the argv the built `oneharness` hands it. The skill-isolation journey `a_sealed_read_only_codex_exec_turn_reaches_an_open_domains_network_with_its_disk_read_only` runs the same turn on the real Codex.
            let output =
                world.sealed_run(&["codex:api-key"], &extra, &[("MOCK_STDOUT", CODEX_TURN)]);
            // llmlint: ignore-end[e2e_not_mocked]
            assert!(
                output.status.success(),
                "{label} {resume:?} {caller}: {output:?}"
            );
            let records = world.records();
            let argv: Vec<&str> = records[0]["argv"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let settings: Vec<&str> = argv
                .windows(2)
                .filter(|pair| pair[0] == "-c")
                .map(|pair| pair[1])
                .collect();
            let flagged = argv
                .windows(2)
                .any(|pair| pair == ["--sandbox", "read-only"]);
            assert_eq!(
                settings.contains(&"sandbox_mode=workspace-write"),
                caller,
                "{label} {resume:?} {caller}: {argv:?}"
            );
            if label == "open" {
                for setting in profile {
                    assert!(
                        settings.contains(&setting),
                        "{label} {resume:?} {caller}: {argv:?}"
                    );
                }
                assert!(
                    !flagged && !argv.contains(&"-s"),
                    "{label} {resume:?} {caller}: {argv:?}"
                );
                assert_eq!(
                    settings.iter().rfind(|kv| kv.starts_with("sandbox_mode=")),
                    Some(&"sandbox_mode=read-only"),
                    "{label} {resume:?} {caller}: {argv:?}"
                );
            } else {
                assert!(
                    !settings.iter().any(|kv| kv.contains("permissions")),
                    "{label} {resume:?} {caller}: {argv:?}"
                );
                assert_eq!(
                    flagged,
                    resume.is_none(),
                    "{label} {resume:?} {caller}: {argv:?}"
                );
                if caller {
                    // Unrespelled, the `--sandbox read-only` flag beats the
                    // caller's override.
                    assert!(flagged, "{label}: {argv:?}");
                }
            }
            // The home's own sandbox says the same network.
            let home: toml::Table = records[0]["config"]["config.toml"]["file"]
                .as_str()
                .unwrap()
                .parse()
                .unwrap();
            assert_eq!(
                home["sandbox_workspace_write"]["network_access"].as_bool(),
                Some(label == "open"),
                "{label}: {home}"
            );
        }
    }
}

#[test]
fn the_streaming_and_parallel_drivers_end_a_sandbox_failure_as_sealed_runs_do() {
    let world = World::new("drivers");
    world.initialize();
    let unavailable = [
        ("MOCK_STDOUT", CLAUDE_SANDBOX_UNAVAILABLE.trim_end()),
        ("MOCK_STDERR", "Error: sandbox required but unavailable\n"),
        ("MOCK_EXIT", "1"),
    ];
    // Streaming: the chain stops at the sandbox failure.
    let streamed = world.sealed_run(
        &["claude-code:api-key", "claude-code:later"],
        &["--stream"],
        &unavailable,
    );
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
    let parallel = world.sealed_run(
        &["claude-code:api-key", "claude-code:later"],
        &["--run-mode", "parallel"],
        &unavailable,
    );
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
    if cfg!(windows) {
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
    // Granted commands of literal words pass joined by every operator,
    // quoted and escaped as the shell removes it.
    for passes in [
        "/opt/sealed/canary a || /opt/sealed/canary b",
        "/opt/sealed/canary a; /opt/sealed/canary b",
        "/opt/sealed/canary a & /opt/sealed/canary b",
        "/opt/sealed/canary a\n/opt/sealed/canary b",
        "'/opt/sealed/canary' \"a \\\"q\\\" \\$b\" c\\ d",
        "/opt/sealed/canary '$HOME' x=1",
        // Pattern, tilde and brace characters quoted or escaped are literal.
        "/opt/sealed/canary '*.sh' \"~\" \\? '[a]' \"{b,c}\"",
        // A granted shell runs a literal script.
        "/bin/sh /opt/sealed/script.sh -c",
    ] {
        assert!(!asked(&shell_call(passes)), "{passes}");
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

/// A world whose domain declares `network = "open"`, initialized.
#[cfg(unix)]
fn open_world(tag: &str) -> World {
    let world = World::new(tag);
    let text = std::fs::read_to_string(world.config()).unwrap().replacen(
        "billing = \"api-key\"\nskills",
        "billing = \"api-key\"\nnetwork = \"open\"\nskills",
        1,
    );
    assert!(text.contains("network = \"open\""), "{text}");
    std::fs::write(world.config(), text).unwrap();
    world.initialize();
    world
}

/// A sealed Claude Code run of `world`'s domain, started inside its live area
/// and left running: the `domain exec` holding the area, the pid of the
/// `oneharness run` inside it, and the proxy port its turn was handed. The
/// mock turn answers and then sleeps, so the run (and its proxy) lives on
/// until the test ends it.
#[cfg(unix)]
// The child is handed to the caller, which waits on it; one that never
// starts its turn is killed and waited on before the panic.
#[allow(clippy::zombie_processes)]
fn running_open_turn(world: &World) -> (std::process::Child, String, u16) {
    let pid_file = world.path("run.pid");
    let script = format!(
        "'{oh}' run --config '{config}' --harness claude-code:api-key --prompt synthetic-prompt --timeout 60 --format json > '{out}' 2> '{err}' & echo $! > '{pid}'; wait $!",
        oh = binary("oneharness").display(),
        config = world.config().display(),
        out = world.path("run.json").display(),
        err = world.path("run.stderr").display(),
        pid = pid_file.display(),
    );
    // llmlint: ignore-block[e2e_not_mocked] As in `write_config`: the paid, authenticated Claude Code cannot run in the deterministic gate, so only the harness subprocess is the mock (at the variant's `bin`), and the mock here is also the `MOCK_IN_LIVE_WORK` launcher that starts `/bin/sh` in the live area; the built `oneharness`, its proxy and every socket the journey opens are real. The `skill-isolation` target drives the real CLI through the same proxy.
    let mut exec = world
        .cli()
        .args(["domain", "exec", "phi", "--config"])
        .arg(world.config())
        .arg("--")
        .arg(binary("oneharness-mock-harness"))
        .args(["/bin/sh", "-c", &script])
        .env("MOCK_IN_LIVE_WORK", "{}")
        .env("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT)
        .env(
            "MOCK_STDOUT",
            r#"{"type":"result","result":"synthetic-reply"}"#,
        )
        .env("MOCK_SLEEP_MS", "20000")
        .spawn()
        .unwrap();
    // llmlint: ignore-end[e2e_not_mocked]
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let port = world
            .records()
            .first()
            .and_then(|record| record["settings"]["sandbox"]["network"]["httpProxyPort"].as_u64());
        let pid = std::fs::read_to_string(&pid_file).unwrap_or_default();
        if let (Some(port), false) = (port, pid.trim().is_empty()) {
            return (exec, pid.trim().to_string(), u16::try_from(port).unwrap());
        }
        if std::time::Instant::now() >= deadline {
            let _ = exec.kill();
            let _ = exec.wait();
            panic!(
                "the sealed turn never started with a proxy port: {:?}",
                world.records()
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// A one-connection origin server on this machine: it records the bytes it
/// is sent until `END-OF-REQUEST`, answers `reply`, and closes.
#[cfg(unix)]
fn origin(reply: &'static [u8]) -> (u16, std::thread::JoinHandle<Vec<u8>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let served = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .unwrap();
        let mut received = Vec::new();
        let mut chunk = [0; 4096];
        while !received
            .windows(b"END-OF-REQUEST".len())
            .any(|window| window == b"END-OF-REQUEST")
        {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(read) => received.extend_from_slice(&chunk[..read]),
            }
        }
        stream.write_all(reply).unwrap();
        received
    });
    (port, served)
}

/// Everything the proxy on `port` answers `request`, read to its close.
#[cfg(unix)]
fn through_proxy(port: u16, request: &[u8]) -> Vec<u8> {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    stream.write_all(request).unwrap();
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    answer
}

/// Whether any file under `dir` holds `needle`.
#[cfg(unix)]
fn any_file_holds(dir: &Path, needle: &[u8]) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() && !path.is_symlink() {
            if let Some(found) = any_file_holds(&path, needle) {
                return Some(found);
            }
        } else if std::fs::read(&path)
            .is_ok_and(|bytes| bytes.windows(needle.len()).any(|window| window == needle))
        {
            return Some(path);
        }
    }
    None
}

/// Text sent through the proxy in a request and a response, which must be
/// stored or logged nowhere.
#[cfg(unix)]
const REQUEST_SECRET: &[u8] = b"request-body-the-proxy-must-not-keep";
#[cfg(unix)]
const RESPONSE_SECRET: &[u8] = b"response-body-the-proxy-must-not-keep";

/// An open domain's sealed Claude Code turn is pointed at a proxy that
/// listens on this machine's loopback alone, forwards a plain HTTP request
/// to any host (in origin form, its proxy headers dropped), tunnels a
/// `CONNECT` byte for byte (so HTTPS passes through undecrypted), keeps
/// nothing it relays, and is gone — its open tunnels with it — once an
/// interrupt ends the run.
#[cfg(unix)]
#[test]
fn an_open_domains_claude_code_turn_reaches_any_host_through_a_loopback_proxy_gone_with_its_run() {
    let world = open_world("proxy");
    let (mut exec, pid, port) = running_open_turn(&world);

    // A plain request, to a host named rather than numbered.
    let (plain, served) =
        origin(b"HTTP/1.1 200 OK\r\nContent-Length: 51\r\nConnection: close\r\n\r\nresponse-body-the-proxy-must-not-keep END-OF-REPLY");
    let body = [REQUEST_SECRET, b" END-OF-REQUEST"].concat();
    let request = [
        format!(
            "POST http://localhost:{plain}/upload?x=1 HTTP/1.1\r\nHost: localhost:{plain}\r\nProxy-Connection: keep-alive\r\nProxy-Authorization: Basic c2VjcmV0\r\nConnection: keep-alive, X-Hop\r\nX-Hop: 1\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes(),
        body.clone(),
    ]
    .concat();
    let answer = through_proxy(port, &request);
    assert!(
        answer.ends_with(b"response-body-the-proxy-must-not-keep END-OF-REPLY"),
        "{}",
        String::from_utf8_lossy(&answer)
    );
    let received = served.join().unwrap();
    assert_eq!(
        received,
        [
            format!(
                "POST /upload?x=1 HTTP/1.1\r\nHost: localhost:{plain}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .into_bytes(),
            body,
        ]
        .concat(),
        "{}",
        String::from_utf8_lossy(&received)
    );

    // An OPTIONS request reaches its origin one hop fewer, under the
    // target's `Host` rather than the one the client sent.
    let (hops, served) = origin(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
    let answer = through_proxy(
        port,
        format!("OPTIONS http://127.0.0.1:{hops}/ HTTP/1.1\r\nHost: elsewhere.test\r\nMax-Forwards: 3\r\nX-End: END-OF-REQUEST\r\n\r\n").as_bytes(),
    );
    assert!(answer.starts_with(b"HTTP/1.1 204 "), "{answer:?}");
    assert_eq!(
        String::from_utf8(served.join().unwrap()).unwrap(),
        format!("OPTIONS / HTTP/1.1\r\nHost: 127.0.0.1:{hops}\r\nMax-Forwards: 2\r\nX-End: END-OF-REQUEST\r\nConnection: close\r\n\r\n")
    );
    // One for the server itself, with no path, reaches it in asterisk form
    // (RFC 9112 §3.2.4), its tab-padded hop count read as the number.
    let (whole, served) = origin(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
    let answer = through_proxy(
        port,
        format!("OPTIONS http://127.0.0.1:{whole} HTTP/1.1\r\nHost: elsewhere.test\r\nMax-Forwards:\t1 \r\nX-End: END-OF-REQUEST\r\n\r\n").as_bytes(),
    );
    assert!(answer.starts_with(b"HTTP/1.1 204 "), "{answer:?}");
    assert_eq!(
        String::from_utf8(served.join().unwrap()).unwrap(),
        format!("OPTIONS * HTTP/1.1\r\nHost: 127.0.0.1:{whole}\r\nMax-Forwards: 0\r\nX-End: END-OF-REQUEST\r\nConnection: close\r\n\r\n")
    );

    // A tunnel carries bytes it cannot read (a TLS record's header, then
    // the payload) unchanged both ways.
    let sealed: &[u8] = b"\x16\x03\x01\x00\x2a sealed-bytes END-OF-REQUEST";
    let (tls, served) = origin(b"\x16\x03\x03 sealed-reply");
    let answer = through_proxy(
        port,
        &[
            format!("CONNECT 127.0.0.1:{tls} HTTP/1.1\r\nHost: 127.0.0.1:{tls}\r\n\r\n").as_bytes(),
            sealed,
        ]
        .concat(),
    );
    assert_eq!(
        answer,
        b"HTTP/1.1 200 Connection established\r\n\r\n\x16\x03\x03 sealed-reply"
    );
    assert_eq!(served.join().unwrap(), sealed);

    // A tunnel whose client closes its sending half still carries the
    // origin's answer back.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let half = listener.local_addr().unwrap().port();
    let served = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut received = Vec::new();
        stream.read_to_end(&mut received).unwrap();
        stream.write_all(b"answered-after-close").unwrap();
        received
    });
    let mut tunnel = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    tunnel
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    tunnel
        .write_all(format!("CONNECT 127.0.0.1:{half} HTTP/1.1\r\n\r\nall-sent").as_bytes())
        .unwrap();
    tunnel.shutdown(std::net::Shutdown::Write).unwrap();
    let mut answer = Vec::new();
    tunnel.read_to_end(&mut answer).unwrap();
    assert_eq!(
        answer,
        b"HTTP/1.1 200 Connection established\r\n\r\nanswered-after-close"
    );
    assert_eq!(served.join().unwrap(), b"all-sent");

    // What it cannot place, or cannot reach, it answers and closes: a
    // relative target, a head cut off by its client, a head too long, a
    // body framed two ways at once.
    assert!(through_proxy(port, b"GET /relative HTTP/1.1\r\n\r\n").starts_with(b"HTTP/1.1 400 "));
    let mut cut = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    cut.set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    cut.write_all(b"GET http://localhost/ HTTP/1.1\r\nHost: loc")
        .unwrap();
    cut.shutdown(std::net::Shutdown::Write).unwrap();
    let mut answer = Vec::new();
    let _ = cut.read_to_end(&mut answer);
    assert!(answer.starts_with(b"HTTP/1.1 400 "), "{answer:?}");
    let long = format!(
        "GET http://localhost/ HTTP/1.1\r\nX-Long: {}\r\n\r\n",
        "a".repeat(70 << 10)
    );
    assert!(through_proxy(port, long.as_bytes()).starts_with(b"HTTP/1.1 400 "));
    assert!(through_proxy(
        port,
        b"POST http://localhost/ HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n"
    )
    .starts_with(b"HTTP/1.1 400 "));
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    assert!(through_proxy(
        port,
        format!("CONNECT 127.0.0.1:{closed} HTTP/1.1\r\n\r\n").as_bytes()
    )
    .starts_with(b"HTTP/1.1 502 "));

    // Every head the proxy refuses as malformed HTTP/1.x, sent to it live:
    // a bad method, version or header, an authority it cannot place, a
    // missing, doubled or bad `Host`, a fragment, a body framed ambiguously,
    // a connection option that is no token, a hop count spent, malformed or
    // doubled, a field padded with other whitespace, a signed port, and a
    // method in the wrong case.
    for bad in [
        "G(T http://localhost/ HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "GET http://localhost/ HTTP/2.0\r\n\r\n",
        "GET https://localhost/ HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "GET http://localhost/ HTTP/1.1\r\nHost: localhost\r\nBad Name: x\r\n\r\n",
        "GET http://localhost/ HTTP/1.1\r\nHost: localhost\r\nno colon\r\n\r\n",
        "GET http://localhost/ HTTP/1.1\r\nHost: localhost\r\nX: a\x01b\r\n\r\n",
        "GET http://[not-v6]/ HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "GET http://user@localhost/ HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "CONNECT localhost HTTP/1.1\r\n\r\n",
        "CONNECT localhost:0 HTTP/1.1\r\n\r\n",
        "CONNECT [::1]junk HTTP/1.1\r\n\r\n",
        "POST http://localhost/ HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n",
        "POST http://localhost/ HTTP/1.1\r\nHost: localhost\r\nContent-Length: +1\r\n\r\n",
        "POST http://localhost/ HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked, gzip\r\n\r\n",
        "POST http://localhost/ HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1\r\nConnection: Content-Length\r\n\r\n",
        "GET http://localhost/ HTTP/1.1\r\n\r\n",
        "GET http://localhost/ HTTP/1.1\r\nHost: localhost\r\nHost: localhost\r\n\r\n",
        "GET http://localhost/ HTTP/1.1\r\nHost: user@localhost\r\n\r\n",
        "GET http://localhost/a#b HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "POST http://localhost/ HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n",
        "GET http://localhost/ HTTP/1.1\r\nHost: localhost\r\nConnection: bad name\r\n\r\n",
        "TRACE http://localhost/ HTTP/1.1\r\nHost: localhost\r\nMax-Forwards: 0\r\n\r\n",
        "OPTIONS http://localhost/ HTTP/1.1\r\nHost: localhost\r\nMax-Forwards: x\r\n\r\n",
        "OPTIONS http://localhost/ HTTP/1.1\r\nHost: localhost\r\nMax-Forwards: 1\r\nMax-Forwards: 1\r\n\r\n",
        // A field padded with whitespace other than spaces and tabs.
        "GET http://localhost/ HTTP/1.1\r\nHost: localhost\u{a0}\r\n\r\n",
        "POST http://localhost/ HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1\u{a0}\r\n\r\n",
        "POST http://localhost/ HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: \u{2003}chunked\r\n\r\n",
        "GET http://localhost/ HTTP/1.1\r\nHost: localhost\r\nConnection: \u{a0}close\r\n\r\n",
        "OPTIONS http://localhost/ HTTP/1.1\r\nHost: localhost\r\nMax-Forwards: \u{a0}1\r\n\r\n",
        // A port that is not decimal digits alone, and a lowercase `connect`,
        // which is no tunnel request (methods are case-sensitive).
        "CONNECT localhost:+443 HTTP/1.1\r\n\r\n",
        "GET http://localhost:+80/ HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "GET http://localhost/ HTTP/1.1\r\nHost: localhost:+80\r\n\r\n",
        "connect localhost:443 HTTP/1.1\r\nHost: localhost:443\r\n\r\n",
        // A request line of two parts or four, an empty method or target,
        // and a target byte that is not visible ASCII.
        "GET http://localhost/\r\nHost: localhost\r\n\r\n",
        "GET http://localhost/ HTTP/1.1 extra\r\nHost: localhost\r\n\r\n",
        " http://localhost/ HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "GET  HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "GET http://localhost/\x7f HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "GET http://localhost/\u{e9} HTTP/1.1\r\nHost: localhost\r\n\r\n",
        // Codings that are not tokens, or that repeat `chunked`, in one
        // field or two.
        "POST http://localhost/ HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked, \r\n\r\n",
        "POST http://localhost/ HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: bad coding, chunked\r\n\r\n",
        "POST http://localhost/ HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked, chunked\r\n\r\n",
        "POST http://localhost/ HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\nTransfer-Encoding: chunked\r\n\r\n",
        // A hop count too large to be one, and a `Connection` naming the
        // other framing fields.
        "OPTIONS http://localhost/ HTTP/1.1\r\nHost: localhost\r\nMax-Forwards: 99999999999999999999\r\n\r\n",
        "POST http://localhost/ HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\nConnection: Transfer-Encoding\r\n\r\n",
        "GET http://localhost/ HTTP/1.1\r\nHost: localhost\r\nConnection: host\r\n\r\n",
        // An authority whose bracket never closes, whose port is empty or
        // past 65535, or whose host is empty or holds a character no host
        // name or IPv4 address does.
        "CONNECT [::1 HTTP/1.1\r\n\r\n",
        "CONNECT localhost: HTTP/1.1\r\n\r\n",
        "CONNECT localhost:99999 HTTP/1.1\r\n\r\n",
        "CONNECT ::1:443 HTTP/1.1\r\n\r\n",
        "CONNECT a]b:443 HTTP/1.1\r\n\r\n",
        "GET http://:80/ HTTP/1.1\r\nHost: localhost\r\n\r\n",
    ] {
        assert!(
            through_proxy(port, bad.as_bytes()).starts_with(b"HTTP/1.1 400 "),
            "{bad:?}"
        );
    }
    // A head that is not UTF-8, in a header value and in the target.
    for bad in [
        &b"GET http://localhost/ HTTP/1.1\r\nHost: localhost\r\nX: \xff\r\n\r\n"[..],
        b"GET http://localhost/\xc3 HTTP/1.1\r\nHost: localhost\r\n\r\n",
    ] {
        assert!(
            through_proxy(port, bad).starts_with(b"HTTP/1.1 400 "),
            "{}",
            String::from_utf8_lossy(bad)
        );
    }
    // A request with a query and no path, its chunked body relayed as
    // framed and its `Host` replaced by the target's, to an IPv6 origin
    // where this host has one.
    // (The default port 80 is the same branch with no port named; binding
    // it needs privileges a test does not have, so the parser's unit test
    // `a_plain_request_is_rewritten_to_origin_form_without_hop_headers`
    // proves it.)
    if let Ok(listener) = std::net::TcpListener::bind("[::1]:0") {
        let six = listener.local_addr().unwrap().port();
        let served = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut received = Vec::new();
            let mut chunk = [0; 4096];
            while !received.ends_with(b"0\r\n\r\n") {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => received.extend_from_slice(&chunk[..read]),
                }
            }
            stream.write_all(b"HTTP/1.0 200 OK\r\n\r\nsix").unwrap();
            received
        });
        let request = format!(
            "POST http://[::1]:{six}?q=1 HTTP/1.1\r\nHost: elsewhere.test\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n0\r\n\r\n"
        );
        assert!(through_proxy(port, request.as_bytes()).ends_with(b"six"));
        assert_eq!(
            served.join().unwrap(),
            format!("POST /?q=1 HTTP/1.1\r\nHost: [::1]:{six}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n2\r\nhi\r\n0\r\n\r\n").into_bytes()
        );
    }

    // Loopback alone: another address of this machine finds no listener.
    #[cfg(target_os = "linux")]
    assert!(std::net::TcpStream::connect(("127.0.0.2", port)).is_err());

    // Nothing it relayed was kept, in the live area or anywhere beside it.
    for secret in [REQUEST_SECRET, RESPONSE_SECRET] {
        assert_eq!(any_file_holds(&world.path(""), secret), None);
    }

    // A tunnel still open when the run is interrupted is closed with it.
    let (held, _served) = origin(b"");
    let mut tunnel = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    tunnel
        .write_all(format!("CONNECT 127.0.0.1:{held} HTTP/1.1\r\n\r\n").as_bytes())
        .unwrap();
    let mut established = [0; 39];
    tunnel.read_exact(&mut established).unwrap();
    tunnel
        .set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .unwrap();
    let asked = Command::new("kill").args(["-INT", &pid]).status().unwrap();
    assert!(asked.success());
    let mut rest = Vec::new();
    let closed_by = std::time::Instant::now();
    let _ = tunnel.read_to_end(&mut rest);
    assert!(
        closed_by.elapsed() < std::time::Duration::from_secs(15),
        "the open tunnel outlived the interrupted run"
    );
    exec.wait().unwrap();
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", port)).is_err(),
        "the proxy outlived its interrupted run"
    );
    let stderr = std::fs::read(world.path("run.stderr")).unwrap();
    let stdout = std::fs::read(world.path("run.json")).unwrap();
    for secret in [REQUEST_SECRET, RESPONSE_SECRET] {
        for written in [&stderr, &stdout] {
            assert!(!written.windows(secret.len()).any(|window| window == secret));
        }
        assert_eq!(any_file_holds(&world.path(""), secret), None);
    }
}

/// A run killed outright takes its proxy with it: the proxy lives in the
/// run's own process.
#[cfg(unix)]
#[test]
fn a_killed_runs_open_network_proxy_is_gone_with_it() {
    let world = open_world("proxy-kill");
    let (mut exec, pid, port) = running_open_turn(&world);
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());
    let asked = Command::new("kill").args(["-KILL", &pid]).status().unwrap();
    assert!(asked.success());
    exec.wait().unwrap();
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", port)).is_err(),
        "the proxy outlived its killed run"
    );
}

/// A proxy that cannot start ends the open domain's Claude Code turn
/// `sandbox`, unspawned, and the chain does not fall through to run
/// without it. A network namespace whose loopback is down is a host where
/// no connection to the proxy can be made; there a closed domain's turn,
/// which starts no proxy, runs.
// llmlint: ignore-block[e2e_not_mocked] As in `write_config`: the deterministic gate cannot run the paid, authenticated CLIs, so only the harness subprocess is the repository's mock harness, at each variant's `bin` seam; the built `oneharness`, its config, domain, key and every file are real. The network namespace and its downed loopback are real; the mock is the turn that must never start.
#[cfg(target_os = "linux")]
#[test]
fn an_open_network_proxy_that_cannot_start_ends_the_turn_sandbox_before_any_prompt() {
    let world = open_world("proxy-down");
    let oh = binary("oneharness");
    let config = world.config();
    let run_offline = || {
        let output = world.in_area(
            &[
                "unshare",
                "--user",
                "--map-root-user",
                "--net",
                oh.to_str().unwrap(),
                "run",
                "--config",
                config.to_str().unwrap(),
                "--prompt",
                "synthetic-prompt",
                "--timeout",
                "30",
                "--format",
                "json",
                "--harness",
                "claude-code:api-key",
                "--harness",
                "claude-code:later",
            ],
            &[("MOCK_BILLING_ACCOUNT", VERIFIED_ACCOUNT)],
        );
        report(&output)["results"].clone()
    };
    let results = run_offline();
    assert_eq!(results.as_array().unwrap().len(), 1, "{results}");
    assert_eq!(results[0]["failure_kind"], "sandbox", "{results}");
    assert!(world.records().is_empty(), "a harness was spawned");
    assert!(!world.path("later-spawned").exists());

    let closed = std::fs::read_to_string(&config)
        .unwrap()
        .replacen("network = \"open\"\n", "", 1);
    std::fs::write(&config, closed).unwrap();
    let results = run_offline();
    assert_eq!(results[0]["status"], "ok", "{results}");
    assert_eq!(world.records().len(), 1);
}
// llmlint: ignore-end[e2e_not_mocked]
