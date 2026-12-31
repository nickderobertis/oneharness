//! End-to-end journeys for the run-level allowlist: `allowed_tools` outside
//! `[sync]`, applied by `oneharness run` to that one run and written nowhere
//! that outlives it.
//!
//! Each drives the real `oneharness` binary over a TOML config, with the mock
//! harness standing in for the harness process, and asserts what that process
//! received — its argv, its environment and, for Codex, what its per-run
//! overlay home held while it ran (`MOCK_HOME_SNAPSHOT`) — and what the report
//! and the disk say afterwards.
//!
//! Why the harness process is the mock, stated once for every journey's
//! `e2e_not_mocked` suppression below: the deterministic gate cannot run the
//! paid, authenticated CLIs, so only that process is replaced, at the existing
//! `--bin` seam. What holds the mechanism to the real harnesses is
//! `live/control/run_allowlist_live.py` (`just live-run-allowlist`), which drives
//! the same configs through the installed Claude Code and Codex against a
//! scripted model endpoint and asserts what each CLI's own permission check,
//! sandbox and execution did.
//!
//! Linux and macOS only: these are the journeys of a grant that applies, and
//! on every other platform every harness withholds it
//! (`grant::platform_withheld_reason`), which `run_allowlist_platform.rs`
//! proves on every leg, windows-latest included.
#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use oneharness_core::io::scratch::ScratchDir;
use serde_json::Value;

#[path = "../../../tests/profile-scratch/profile_scratch.rs"]
mod profile_scratch;
use profile_scratch::ProfileScratch;

fn workspace_bin(name: &str) -> PathBuf {
    let test_exe = std::env::current_exe().expect("test executable path");
    let profile_dir = test_exe
        .parent()
        .and_then(Path::parent)
        .expect("test executable under <target>/<profile>/deps");
    let path = profile_dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    assert!(
        path.is_file(),
        "{} is not built; run this suite through its Nx target (`just e2e`)",
        path.display()
    );
    path
}

// llmlint: ignore-block[e2e_not_mocked] These journeys must drive the real built `oneharness` against the repository's mock harness standing in for each harness's process: that is this change's stated acceptance bar, since the paid, authenticated CLIs cannot run in the deterministic gate. Only the harness subprocess is replaced, at the existing `--bin` seam; live/control/run_allowlist_live.py holds the same configs to the real Claude Code and Codex.
fn mock() -> String {
    workspace_bin("oneharness-mock-harness")
        .display()
        .to_string()
}

fn bin(id: &str) -> String {
    format!("{id}={}", mock())
}
// llmlint: ignore-end[e2e_not_mocked]

/// One journey's world: a project directory, a temp dir the binary is pointed
/// at (so the overlays it makes, and must remove, are this journey's alone), a
/// real Codex home, and the granted executable.
struct World {
    dir: ScratchDir,
}

/// The executable every journey grants.
const TOOL: &str = "grant-tool";

impl World {
    fn new(tag: &str) -> World {
        let dir = ScratchDir::new(&format!("run-allowlist-{tag}")).unwrap();
        for sub in [
            "project",
            "tmp",
            "state",
            "home",
            "bin",
            "codex-home/sessions",
            "codex-home/rules",
        ] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        std::fs::write(
            dir.join("codex-home/auth.json"),
            "{\"auth_mode\":\"apikey\"}\n",
        )
        .unwrap();
        std::fs::write(dir.join("codex-home/config.toml"), "model = \"m\"\n").unwrap();
        std::fs::write(
            dir.join("codex-home/rules/user.rules"),
            "prefix_rule(pattern=[\"ls\"], decision=\"allow\")\n",
        )
        .unwrap();
        std::fs::write(dir.join("bin").join(TOOL), "#!/bin/sh\n").unwrap();
        std::fs::write(dir.join("user.toml"), "").unwrap();
        World { dir }
    }

    fn tool(&self) -> String {
        self.dir.join("bin").join(TOOL).display().to_string()
    }

    /// A session store for a `--control` turn. Under `/tmp` with a short tag,
    /// not in the world: the store's control socket is an address, and
    /// macOS's `$TMPDIR` overruns its 104-byte `sun_path` before a name.
    fn session_store(tag: &str) -> ScratchDir {
        ScratchDir::under(Path::new("/tmp"), tag).unwrap()
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.join(rel)
    }

    fn s(&self, rel: &str) -> String {
        self.path(rel).display().to_string()
    }

    fn config(&self, toml: &str) -> PathBuf {
        let path = self.dir.join("oneharness.toml");
        std::fs::write(&path, toml).unwrap();
        path
    }

    /// `oneharness <args>` under `config`, with the world's temp dir, home and
    /// Codex home, and `envs` on the process.
    fn oh(&self, args: &[&str], config: &Path, envs: &[(&str, &str)]) -> Output {
        let profiles = ProfileScratch::new();
        self.command(args, config, envs, &profiles)
            .output()
            .expect("run oneharness")
    }

    /// The `oneharness <args>` [`World::oh`] runs, to spawn instead.
    fn command(
        &self,
        args: &[&str],
        config: &Path,
        envs: &[(&str, &str)],
        profiles: &ProfileScratch,
    ) -> Command {
        self.command_as(args, config, envs, profiles, "json")
    }

    /// [`World::command`], printing as `--format <format>`.
    fn command_as(
        &self,
        args: &[&str],
        config: &Path,
        envs: &[(&str, &str)],
        profiles: &ProfileScratch,
        format: &str,
    ) -> Command {
        let mut cmd = Command::new(workspace_bin("oneharness"));
        for (var, _) in std::env::vars().filter(|(var, _)| {
            var.starts_with("ONEHARNESS_") || var.starts_with("MOCK_") || var == "CODEX_HOME"
        }) {
            cmd.env_remove(var);
        }
        cmd.env("ONEHARNESS_CONFIG", self.path("user.toml"))
            .env("TMPDIR", self.path("tmp"))
            .env("TMP", self.path("tmp"))
            .env("TEMP", self.path("tmp"))
            .env("HOME", self.path("home"))
            .env("XDG_STATE_HOME", self.path("state"))
            .env("CODEX_HOME", self.path("codex-home"));
        let mut argv: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        if args.first() == Some(&"run") {
            argv.extend([
                "--env".into(),
                profiles.as_str().into(),
                "--cwd".into(),
                self.s("project"),
                "--config".into(),
                config.display().to_string(),
            ]);
            for id in [
                "claude-code",
                "codex",
                "opencode",
                "goose",
                "qwen",
                "crush",
                "copilot",
                "cursor",
            ] {
                // llmlint: ignore[e2e_not_mocked] The same `--bin` seam as the block above `mock()`: only each harness's subprocess is the repository's mock harness, the real built `oneharness` runs, and live/control/run_allowlist_live.py holds these configs to the real Claude Code and Codex.
                argv.extend(["--bin".into(), bin(id)]);
            }
        } else if args.first() != Some(&"list") {
            argv.extend(["--config".into(), config.display().to_string()]);
            argv.extend(["--cwd".into(), self.s("project")]);
        }
        argv.extend(["--format".into(), format.into()]);
        cmd.args(&argv);
        for (key, value) in envs {
            cmd.env(key, value);
        }
        cmd
    }

    /// Where the binary makes its run overlays in this world.
    fn overlay_root(&self) -> PathBuf {
        self.path("state/oneharness/run-overlays")
    }

    /// Every run overlay still in the world, wherever one could be made.
    fn overlays(&self) -> Vec<String> {
        [self.path("tmp"), self.overlay_root()]
            .iter()
            .filter_map(|dir| std::fs::read_dir(dir).ok())
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains("run-overlay"))
            .collect()
    }
}

/// The `MOCK_HOME_SNAPSHOT` line a harness took of its run overlay's home (a
/// run's helper app-servers snapshot their own homes beside it).
fn overlay_snapshot(path: &Path) -> Value {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{} was not recorded: {e}", path.display()))
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|snap| {
            snap["home"]
                .as_str()
                .is_some_and(|home| home.contains("run-overlay") && home.ends_with("codex-home"))
        })
        .next_back()
        .unwrap_or_else(|| panic!("{} holds no overlay home's snapshot", path.display()))
}

fn json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|err| {
        panic!(
            "stdout was not JSON ({err}):\n{}\n--- stderr ---\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

fn argv_of(file: &Path) -> Vec<String> {
    std::fs::read_to_string(file)
        .unwrap_or_else(|e| panic!("{} was not recorded: {e}", file.display()))
        .lines()
        .map(str::to_string)
        .collect()
}

fn env_of(file: &Path) -> serde_json::Map<String, Value> {
    let mut env: serde_json::Map<String, Value> =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    // Per-invocation by construction: the coverage profile path.
    env.remove("LLVM_PROFILE_FILE");
    env
}

/// What one granted (or ungranted) run delivered to its harness.
struct Spawn {
    report: Value,
    argv: Vec<String>,
    env: serde_json::Map<String, Value>,
}

fn spawn(world: &World, harness: &str, mode: &str, toml: &str, extra: &[&str]) -> Spawn {
    let config = world.config(toml);
    let argv_file = world.path("argv");
    let env_file = world.path("env.json");
    let _ = std::fs::remove_file(&argv_file);
    let _ = std::fs::remove_file(&env_file);
    let mut args = vec![
        "run",
        "--harness",
        harness,
        "--mode",
        mode,
        "--prompt",
        "judge it",
    ];
    args.extend_from_slice(extra);
    let argv_s = argv_file.display().to_string();
    let env_s = env_file.display().to_string();
    let output = world.oh(
        &args,
        &config,
        &[("MOCK_ARGV_FILE", &argv_s), ("MOCK_ENV_FILE", &env_s)],
    );
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        output.status.code().is_some_and(|c| c == 0 || c == 1),
        "{harness} {mode}: {stderr}"
    );
    if harness == "codex"
        && toml.contains("allowed_tools")
        && world.path("codex-home/state_5.sqlite").exists()
    {
        // The silent helper's warnings, not a failure.
        assert!(
            stderr.contains("could not build the run overlay's Codex thread index"),
            "{stderr}"
        );
        assert!(
            stderr.contains("could not record the granted run's Codex thread"),
            "{stderr}"
        );
    }
    Spawn {
        report: json(&output),
        argv: argv_of(&argv_file),
        env: env_of(&env_file),
    }
}

const READ_TOOLS: [&str; 5] = ["Read", "Grep", "Glob", "WebFetch", "WebSearch"];

/// The flag a Claude Code argv carries and every value after it up to the
/// next flag.
fn flag_values<'a>(argv: &'a [String], flag: &str) -> Vec<&'a str> {
    let Some(at) = argv.iter().position(|a| a == flag) else {
        return Vec::new();
    };
    argv[at + 1..]
        .iter()
        .take_while(|a| !a.starts_with("--"))
        .map(String::as_str)
        .collect()
}

fn flag_value<'a>(argv: &'a [String], flag: &str) -> Option<&'a str> {
    argv.iter()
        .position(|a| a == flag)
        .and_then(|at| argv.get(at + 1))
        .map(String::as_str)
}

#[test]
fn claude_code_gets_the_resolved_grant_on_its_own_flags_and_nothing_written() {
    let world = World::new("claude");
    let tool = world.tool();
    let toml = format!("allowed_tools = [\"Bash($GRANTED)\"]\n[env]\nGRANTED = \"{tool}\"\n");
    let before = tree(&world.path("project"));
    let run = spawn(&world, "claude-code", "read-only", &toml, &[]);
    let argv = &run.argv;
    assert_eq!(
        flag_value(argv, "--permission-mode"),
        Some("dontAsk"),
        "{argv:?}"
    );
    let mut tools = READ_TOOLS.to_vec();
    tools.push("Bash");
    assert_eq!(flag_values(argv, "--tools"), tools);
    let mut allowed = READ_TOOLS.to_vec();
    let rule = format!("Bash({tool}:*)");
    allowed.push(&rule);
    assert_eq!(flag_values(argv, "--allowedTools"), allowed);
    assert!(argv.iter().all(|a| !a.contains("$GRANTED")), "{argv:?}");
    // Claude Code gets its grant on the argv alone: no overlay, no env.
    assert!(!run.env.contains_key("ONEHARNESS_RUN_OVERLAY"));
    assert!(run.report["results"][0].get("overlay_env").is_none());
    assert_eq!(
        tree(&world.path("project")),
        before,
        "the project gained a file"
    );
    assert!(world.overlays().is_empty());
    assert!(
        run.report["results"][0]["diagnostics"]
            .as_array()
            .is_none_or(|d| d.iter().all(|d| d["setting"] != "allowed_tools")),
        "{}",
        run.report
    );
}

#[test]
fn outside_read_only_the_rules_join_claude_codes_allowed_tools() {
    let world = World::new("claude-modes");
    let tool = world.tool();
    let toml = format!("allowed_tools = [\"Bash({tool}:*)\", \"Edit\"]\n");
    for (mode, native) in [
        ("default", "dontAsk"),
        ("plan", "plan"),
        ("auto", "auto"),
        ("bypass", "bypassPermissions"),
    ] {
        let run = spawn(&world, "claude-code", mode, &toml, &[]);
        assert_eq!(
            flag_value(&run.argv, "--permission-mode"),
            Some(native),
            "{mode}"
        );
        assert_eq!(
            flag_values(&run.argv, "--allowedTools"),
            [format!("Bash({tool}:*)").as_str(), "Edit"],
            "{mode}"
        );
        assert!(
            flag_values(&run.argv, "--tools").is_empty(),
            "{mode}: {:?}",
            run.argv
        );
    }
}

/// Every entry under `dir`, with its bytes (or link target), for a
/// before/after comparison.
fn tree(dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let rel = path.strip_prefix(root).unwrap().display().to_string();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.file_type().is_symlink() {
                out.push((
                    rel,
                    format!("-> {}", std::fs::read_link(&path).unwrap().display()),
                ));
            } else if meta.is_dir() {
                out.push((rel.clone(), "/".into()));
                walk(root, &path, out);
            } else {
                out.push((
                    rel,
                    String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned(),
                ));
            }
        }
    }
    walk(dir, dir, &mut out);
    out.sort();
    out
}

#[cfg(unix)]
#[test]
fn codex_runs_on_an_overlay_home_linking_the_real_one_with_one_rules_file_of_its_own() {
    let world = World::new("codex");
    let tool = world.tool();
    let toml = format!("allowed_tools = [\"Bash($GRANTED:*)\"]\n[env]\nGRANTED = \"{tool}\"\n");
    let config = world.config(&toml);
    let snapshot = world.path("snapshot.json");
    let env_file = world.path("env.json");
    let real_before = tree(&world.path("codex-home"));
    let project_before = tree(&world.path("project"));
    let output = world.oh(
        &[
            "run",
            "--harness",
            "codex",
            "--mode",
            "read-only",
            "--prompt",
            "judge it",
        ],
        &config,
        &[
            ("MOCK_HOME_SNAPSHOT", snapshot.to_str().unwrap()),
            ("MOCK_ENV_FILE", env_file.to_str().unwrap()),
        ],
    );
    let report = json(&output);
    let result = &report["results"][0];
    let env = env_of(&env_file);
    let home = env["CODEX_HOME"].as_str().unwrap();
    assert_eq!(result["overlay_env"]["CODEX_HOME"], home);
    for phase in ["build_ms", "teardown_ms"] {
        assert!(
            result["overlay_timings"][phase].is_u64(),
            "{phase}: {result}"
        );
    }
    // The overlay home is the run's own: under oneharness's state dir,
    // outside the project, the real home and the temp dir.
    assert!(
        home.starts_with(&world.overlay_root().display().to_string()),
        "{home}"
    );
    assert!(home.contains("run-overlay"), "{home}");
    assert!(env["ONEHARNESS_RUN_OVERLAY"]
        .as_str()
        .is_some_and(|m| home.contains(m)));
    let snap = overlay_snapshot(&snapshot);
    let entries = &snap["entries"];
    // A link names the real home's entry by its canonical path, so compare
    // canonical paths: the scratch root may itself sit behind a symlink.
    let canon = |rel: &str| {
        std::fs::canonicalize(world.path(rel))
            .unwrap()
            .display()
            .to_string()
    };
    for name in ["auth.json", "config.toml", "sessions"] {
        assert_eq!(
            entries[name]["link"],
            canon(&format!("codex-home/{name}")),
            "{name}: {entries}"
        );
    }
    let rules = &entries["rules"]["dir"];
    assert_eq!(
        rules["user.rules"]["link"],
        canon("codex-home/rules/user.rules")
    );
    let run_rules = rules["oneharness-run.rules"]["file"].as_str().unwrap();
    assert!(
        run_rules.contains(&format!(
            "prefix_rule(pattern=[\"{tool}\"], decision=\"allow\")"
        )),
        "{run_rules}"
    );
    assert!(
        !run_rules.contains('$'),
        "a rule names a variable: {run_rules}"
    );
    // Today's sandbox is unchanged: the grant rides the rules file alone.
    let argv: Vec<&str> = result["command"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    assert!(
        argv.windows(2).any(|w| w == ["--sandbox", "read-only"]),
        "{argv:?}"
    );
    // Nothing outlives the run, and nothing reached the project or the home.
    assert!(world.overlays().is_empty(), "{:?}", world.overlays());
    assert!(!Path::new(home).exists());
    assert!(
        !world.overlay_root().exists(),
        "the emptied overlay root outlived the run"
    );
    assert_eq!(tree(&world.path("codex-home")), real_before);
    assert_eq!(tree(&world.path("project")), project_before);
}

#[cfg(unix)]
#[test]
fn outside_read_only_codex_takes_its_rules_through_the_same_overlay() {
    let world = World::new("codex-modes");
    let tool = world.tool();
    let toml = format!("allowed_tools = [\"Bash({tool}:*)\", \"Edit\"]\n");
    let config = world.config(&toml);
    for mode in ["default", "auto", "bypass"] {
        let snapshot = world.path(&format!("snapshot-{mode}.json"));
        let output = world.oh(
            &[
                "run",
                "--harness",
                "codex",
                "--mode",
                mode,
                "--prompt",
                "judge it",
            ],
            &config,
            &[("MOCK_HOME_SNAPSHOT", snapshot.to_str().unwrap())],
        );
        let report = json(&output);
        if report["results"][0]["status"] == "error" || !snapshot.exists() {
            // `auto` is not a mode codex supports: refused before spawning.
            assert_eq!(output.status.code(), Some(2), "{mode}: {report}");
            continue;
        }
        let snap = overlay_snapshot(&snapshot);
        let run_rules = snap["entries"]["rules"]["dir"]["oneharness-run.rules"]["file"]
            .as_str()
            .unwrap_or_else(|| panic!("{mode}: {snap}"));
        assert!(
            run_rules.contains(&format!("pattern=[\"{tool}\"]")),
            "{mode}: {run_rules}"
        );
        let diagnostics = report["results"][0]["diagnostics"].as_array().unwrap();
        assert!(
            diagnostics.iter().any(|d| d["setting"] == "allowed_tools"
                && d["message"].as_str().unwrap().contains("`Edit`")),
            "{mode}: {diagnostics:?}"
        );
    }
    assert!(world.overlays().is_empty());
}

#[test]
fn the_grant_layers_as_allowed_tools_always_has() {
    let world = World::new("layering");
    let tool = world.tool();
    let parent = world.path("parent.toml");
    std::fs::write(
        &parent,
        format!(
            "model = \"inherited-model\"\nallowed_tools = [\"Bash({tool}-parent)\"]\n\
             [sync]\nallowed_tools = [\"Bash(git status:*)\"]\n"
        ),
    )
    .unwrap();
    let rules_of = |toml: &str, harness: &str| -> (Vec<String>, Vec<String>) {
        let run = spawn(&world, harness, "read-only", toml, &[]);
        let allowed = flag_values(&run.argv, "--allowedTools")
            .into_iter()
            .filter(|r| r.starts_with("Bash("))
            .map(str::to_string)
            .collect();
        (allowed, run.argv.clone())
    };
    // A child that sets only its grant keeps every key it inherits.
    let child = format!("extends = \"{}\"\n", parent.display());
    let (allowed, argv) = rules_of(&child, "claude-code");
    assert_eq!(allowed, [format!("Bash({tool}-parent:*)")]);
    assert_eq!(flag_value(&argv, "--model"), Some("inherited-model"));
    let child = format!(
        "extends = \"{}\"\nallowed_tools = [\"Bash({tool})\"]\n",
        parent.display()
    );
    let (allowed, argv) = rules_of(&child, "claude-code");
    assert_eq!(allowed, [format!("Bash({tool}:*)")]);
    assert_eq!(flag_value(&argv, "--model"), Some("inherited-model"));
    // `[harness.<id>]` beats top level, and a variant beats its harness.
    let toml = format!(
        "allowed_tools = [\"Bash({tool}-top)\"]\n\
         [harness.claude-code]\nallowed_tools = [\"Bash({tool}-harness)\"]\n\
         [harness.claude-code.variant.work]\nallowed_tools = [\"Bash({tool}-variant)\"]\n"
    );
    assert_eq!(
        rules_of(&toml, "claude-code").0,
        [format!("Bash({tool}-harness:*)")]
    );
    assert_eq!(
        rules_of(&toml, "claude-code:work").0,
        [format!("Bash({tool}-variant:*)")]
    );
    let toml = format!(
        "allowed_tools = [\"Bash({tool}-top)\"]\n[harness.claude-code.variant.work]\nmodel = \"w\"\n"
    );
    assert_eq!(
        rules_of(&toml, "claude-code:work").0,
        [format!("Bash({tool}-top:*)")]
    );
}

#[test]
fn a_variable_resolves_from_the_runs_own_environment() {
    let world = World::new("resolve");
    let a = world.s("bin/from-env-table");
    let b = world.s("bin/from-flag");
    let c = world.s("bin/from-env-from");
    // An absolute `env_from` value names an identity home, which must exist.
    std::fs::write(&c, "").unwrap();
    let allowed = |run: &Spawn| -> Vec<String> {
        flag_values(&run.argv, "--allowedTools")
            .into_iter()
            .filter(|r| r.starts_with("Bash("))
            .map(str::to_string)
            .collect()
    };
    let toml = format!("allowed_tools = [\"Bash($GRANTED)\"]\n[env]\nGRANTED = \"{a}\"\n");
    let run = spawn(&world, "claude-code", "read-only", &toml, &[]);
    assert_eq!(allowed(&run), [format!("Bash({a}:*)")]);
    // `--env` wins over `[env]`, as it does for the spawn.
    let flag = format!("GRANTED={b}");
    let run = spawn(&world, "claude-code", "read-only", &toml, &["--env", &flag]);
    assert_eq!(allowed(&run), [format!("Bash({b}:*)")]);
    // A variant's `env_from` maps the name from another parent variable.
    let toml = String::from(
        "[harness.claude-code.variant.work]\nallowed_tools = [\"Bash($GRANTED)\"]\n\
         env_from = { GRANTED = \"SOURCE_OF_GRANT\" }\n",
    );
    let config = world.config(&toml);
    let argv_file = world.path("argv-env-from");
    let output = world.oh(
        &[
            "run",
            "--harness",
            "claude-code:work",
            "--mode",
            "read-only",
            "--prompt",
            "p",
        ],
        &config,
        &[
            ("SOURCE_OF_GRANT", &c),
            ("MOCK_ARGV_FILE", argv_file.to_str().unwrap()),
        ],
    );
    assert!(
        output.status.code().is_some_and(|code| code < 2),
        "{output:?}"
    );
    let argv = argv_of(&argv_file);
    assert!(flag_values(&argv, "--allowedTools").contains(&format!("Bash({c}:*)").as_str()));
    // `unset_env` removes the name the rule reads, which is then unset.
    let toml = format!(
        "allowed_tools = [\"Bash($GRANTED)\"]\n[env]\nGRANTED = \"{a}\"\n\
         [harness.claude-code.variant.bare]\nunset_env = [\"GRANTED\"]\n"
    );
    let config = world.config(&toml);
    let output = world.oh(
        &[
            "run",
            "--harness",
            "claude-code:bare",
            "--mode",
            "read-only",
            "--prompt",
            "p",
        ],
        &config,
        &[],
    );
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("`$GRANTED` is unset or empty"));
}

#[test]
fn an_unusable_rule_is_refused_before_anything_spawns() {
    let world = World::new("refusals");
    let argv_file = world.path("argv");
    let check = |toml: &str, mode: &str, envs: &[(&str, &str)], wants: &[&str]| {
        let config = world.config(toml);
        let mut envs = envs.to_vec();
        let argv_s = argv_file.display().to_string();
        envs.push(("MOCK_ARGV_FILE", &argv_s));
        for harness in ["claude-code", "codex", "opencode"] {
            let output = world.oh(
                &["run", "--harness", harness, "--mode", mode, "--prompt", "p"],
                &config,
                &envs,
            );
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(2), "{harness} {toml}: {stderr}");
            for want in wants {
                assert!(
                    stderr.contains(want),
                    "{harness} {toml}: {want:?} not in {stderr}"
                );
            }
            assert!(stderr.contains("Nothing was spawned"), "{stderr}");
            assert!(
                !argv_file.exists(),
                "{harness} {toml}: a harness was spawned"
            );
            assert!(output.stdout.is_empty());
        }
    };
    check(
        "allowed_tools = [\"Bash(${GRANTED}:*)\"]\n",
        "default",
        &[],
        &["rule `Bash(${GRANTED}:*)`", "is not a variable name"],
    );
    check(
        "allowed_tools = [\"Bash($NOT_SET_ANYWHERE)\"]\n",
        "default",
        &[],
        &[
            "rule `Bash($NOT_SET_ANYWHERE)`",
            "`$NOT_SET_ANYWHERE` is unset or empty",
        ],
    );
    check(
        "allowed_tools = [\"Bash($GRANTED:*)\"]\n",
        "read-only",
        &[("GRANTED", "")],
        &["rule `Bash($GRANTED:*)`", "`$GRANTED` is unset or empty"],
    );
    check(
        "allowed_tools = [\"Bash($GRANTED)\"]\n",
        "default",
        &[("GRANTED", "bin/decline")],
        &[
            "rule `Bash($GRANTED)`",
            "holds `bin/decline`, which is not one absolute path",
        ],
    );
    for (rule, why) in [
        ("Bash(decline:*)", "not an absolute path"),
        ("Edit", "not a `Bash(...)` rule"),
        ("Write", "not a `Bash(...)` rule"),
        ("Read", "not a `Bash(...)` rule"),
        ("Bash(/usr/bin/*)", "wildcard"),
        ("Bash(/usr/bin/git status:*)", "several words"),
        ("Bash", "the whole shell"),
        ("Bash(:*)", "names no command"),
        ("Bash(/usr/bin/a;b)", "shell syntax"),
    ] {
        check(
            &format!("allowed_tools = [\"{rule}\"]\n"),
            "read-only",
            &[],
            &[&format!("rule `{rule}`"), "under `--mode read-only`", why],
        );
    }
}

#[test]
fn the_turn_is_told_the_granted_path_only_where_the_grant_applies() {
    let world = World::new("statement");
    let tool = world.tool();
    let toml = format!("allowed_tools = [\"Bash({tool})\"]\nsystem = \"be a judge\"\n");
    // Claude Code: the native system file carries the statement.
    let record = world.path("system.json");
    let config = world.config(&toml);
    let output = world.oh(
        &[
            "run",
            "--harness",
            "claude-code",
            "--mode",
            "read-only",
            "--prompt",
            "p",
        ],
        &config,
        &[("MOCK_SYSTEM_FILE_RECORD", record.to_str().unwrap())],
    );
    assert!(output.status.code().is_some_and(|c| c < 2), "{output:?}");
    let system: Value = serde_json::from_str(&std::fs::read_to_string(&record).unwrap()).unwrap();
    let contents = system["contents"].as_str().unwrap();
    assert!(contents.starts_with("be a judge"), "{contents}");
    assert!(contents.contains(&format!("`{tool}`")), "{contents}");
    // Codex: the statement is folded into the turn it is sent.
    let input = world.path("input.json");
    let output = world.oh(
        &[
            "run",
            "--harness",
            "codex",
            "--mode",
            "read-only",
            "--prompt",
            "p",
        ],
        &config,
        &[("MOCK_INPUT_FILE", input.to_str().unwrap())],
    );
    assert!(output.status.code().is_some_and(|c| c < 2), "{output:?}");
    let sent = std::fs::read_to_string(&input).unwrap();
    assert!(sent.contains(&format!("`{tool}`")), "{sent}");
    // A withheld grant, and a run with none, add nothing.
    for (harness, toml) in [
        ("opencode", toml.as_str()),
        ("claude-code", "system = \"be a judge\"\n"),
    ] {
        let config = world.config(toml);
        let _ = std::fs::remove_file(&input);
        let output = world.oh(
            &[
                "run",
                "--harness",
                harness,
                "--mode",
                "read-only",
                "--prompt",
                "p",
            ],
            &config,
            &[("MOCK_INPUT_FILE", input.to_str().unwrap())],
        );
        assert!(output.status.code().is_some_and(|c| c < 2), "{output:?}");
        let sent = std::fs::read_to_string(&input).unwrap();
        assert!(!sent.contains(&tool), "{harness}: {sent}");
        assert!(!sent.contains("This run may execute"), "{harness}: {sent}");
    }
}

#[test]
fn a_harness_that_withholds_runs_as_it_would_with_none_and_says_so() {
    let world = World::new("withheld");
    let tool = world.tool();
    // Read-only where the harness has it; the three that do not are held to
    // the same withholding under the mode they share with every harness.
    for (harness, mode) in [
        ("opencode", "read-only"),
        ("copilot", "read-only"),
        ("cursor", "read-only"),
        ("qwen", "read-only"),
        ("goose", "bypass"),
        ("crush", "bypass"),
    ] {
        let without = spawn(&world, harness, mode, "", &[]);
        let with = spawn(
            &world,
            harness,
            mode,
            &format!("allowed_tools = [\"Bash({tool})\"]\n"),
            &[],
        );
        assert_eq!(with.argv, without.argv, "{harness}");
        assert_eq!(with.env, without.env, "{harness}");
        let diagnostics = with.report["results"][0]["diagnostics"].as_array().unwrap();
        let withheld: Vec<&Value> = diagnostics
            .iter()
            .filter(|d| d["setting"] == "allowed_tools")
            .collect();
        assert_eq!(withheld.len(), 1, "{harness}: {diagnostics:?}");
        let message = withheld[0]["message"].as_str().unwrap();
        assert!(message.contains(&format!("`Bash({tool})`")), "{message}");
        assert!(
            message.contains(&format!("withheld on `{harness}`")),
            "{message}"
        );
        assert_eq!(withheld[0]["harness"], harness);
        assert!(without.report["results"][0]
            .get("diagnostics")
            .is_none_or(|d| {
                d.as_array()
                    .unwrap()
                    .iter()
                    .all(|d| d["setting"] != "allowed_tools")
            }));
    }
}

#[cfg(unix)]
#[test]
fn a_codex_login_in_the_keyring_withholds_the_grant() {
    let world = World::new("keyring");
    std::fs::write(
        world.path("codex-home/config.toml"),
        "cli_auth_credentials_store = \"keyring\"\n",
    )
    .unwrap();
    let tool = world.tool();
    let without = spawn(&world, "codex", "read-only", "", &[]);
    let with = spawn(
        &world,
        "codex",
        "read-only",
        &format!("allowed_tools = [\"Bash({tool})\"]\n"),
        &[],
    );
    assert_eq!(with.argv, without.argv);
    assert_eq!(with.env, without.env);
    assert_eq!(with.env["CODEX_HOME"], world.s("codex-home"));
    let message = with.report["results"][0]["diagnostics"][0]["message"]
        .as_str()
        .unwrap();
    assert!(message.contains("keyring"), "{message}");
    assert!(world.overlays().is_empty());
}

#[test]
fn with_no_run_level_allowlist_a_sync_section_changes_nothing_a_run_spawns() {
    let world = World::new("byte-identical");
    let tool = world.tool();
    let sync = format!("[sync]\nallowed_tools = [\"Bash({tool}:*)\", \"Bash(touch:*)\"]\n");
    for (harness, modes) in [
        (
            "claude-code",
            &["read-only", "default", "plan", "auto", "bypass"][..],
        ),
        ("codex", &["read-only", "default", "bypass"][..]),
    ] {
        for mode in modes {
            let project_before = tree(&world.path("project"));
            let bare = spawn(&world, harness, mode, "", &[]);
            let synced = spawn(&world, harness, mode, &sync, &[]);
            assert_eq!(synced.argv, bare.argv, "{harness} {mode}");
            assert_eq!(synced.env, bare.env, "{harness} {mode}");
            assert_eq!(
                tree(&world.path("project")),
                project_before,
                "{harness} {mode}"
            );
            assert!(synced.report["results"][0].get("overlay_env").is_none());
            assert!(world.overlays().is_empty());
        }
    }
}

#[test]
fn sync_writes_only_the_sync_section_and_run_applies_only_the_run_level_grant() {
    let world = World::new("both");
    let tool = world.tool();
    let toml = format!(
        "allowed_tools = [\"Bash({tool})\"]\n[sync]\nallowed_tools = [\"Bash(touch:*)\"]\n"
    );
    let config = world.config(&toml);
    let synced = world.oh(&["sync", "--harness", "claude-code,codex"], &config, &[]);
    assert!(synced.status.success(), "{synced:?}");
    let settings = std::fs::read_to_string(world.path("project/.claude/settings.json")).unwrap();
    let settings: Value = serde_json::from_str(&settings).unwrap();
    assert_eq!(
        settings["permissions"]["allow"],
        serde_json::json!(["Bash(touch:*)"])
    );
    let rules =
        std::fs::read_to_string(world.path("project/.codex/rules/oneharness.rules")).unwrap();
    assert!(rules.contains("pattern=[\"touch\"]"), "{rules}");
    assert!(!rules.contains(&tool), "{rules}");

    let run = spawn(&world, "claude-code", "read-only", &toml, &[]);
    let allowed = flag_values(&run.argv, "--allowedTools");
    assert!(
        allowed.contains(&format!("Bash({tool}:*)").as_str()),
        "{allowed:?}"
    );
    assert!(!allowed.iter().any(|r| r.contains("touch")), "{allowed:?}");
    #[cfg(unix)]
    {
        let snapshot = world.path("snapshot.json");
        let output = world.oh(
            &[
                "run",
                "--harness",
                "codex",
                "--mode",
                "read-only",
                "--prompt",
                "p",
            ],
            &config,
            &[("MOCK_HOME_SNAPSHOT", snapshot.to_str().unwrap())],
        );
        assert!(output.status.code().is_some_and(|c| c < 2));
        let snap = overlay_snapshot(&snapshot);
        let run_rules = snap["entries"]["rules"]["dir"]["oneharness-run.rules"]["file"]
            .as_str()
            .unwrap();
        assert!(
            run_rules.contains(&tool) && !run_rules.contains("touch"),
            "{run_rules}"
        );
    }
}

#[test]
fn print_command_shows_the_overlaid_spawn_and_creates_nothing() {
    let world = World::new("print");
    let tool = world.tool();
    let config = world.config(&format!("allowed_tools = [\"Bash({tool})\"]\n"));
    let tmp_before = tree(&world.path("tmp"));
    let state_before = tree(&world.path("state"));
    let home_before = tree(&world.path("codex-home"));
    let output = world.oh(
        &[
            "run",
            "--harness",
            "claude-code,codex",
            "--mode",
            "read-only",
            "--prompt",
            "p",
            "--print-command",
        ],
        &config,
        &[],
    );
    assert!(output.status.success(), "{output:?}");
    let report = json(&output);
    let claude: Vec<String> = report["results"][0]["command"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_string())
        .collect();
    assert!(flag_values(&claude, "--allowedTools").contains(&format!("Bash({tool}:*)").as_str()));
    assert_eq!(flag_value(&claude, "--permission-mode"), Some("dontAsk"));
    if cfg!(unix) {
        assert_eq!(
            report["results"][1]["overlay_env"]["CODEX_HOME"],
            "<run-overlay>/codex-home"
        );
    }
    assert_eq!(
        tree(&world.path("tmp")),
        tmp_before,
        "a dry run wrote under the temp dir"
    );
    assert_eq!(
        tree(&world.path("state")),
        state_before,
        "a dry run made an overlay"
    );
    assert_eq!(tree(&world.path("codex-home")), home_before);
}

#[cfg(unix)]
#[test]
fn a_granted_controlled_codex_turn_runs_its_own_app_server_and_records_its_thread() {
    let world = World::new("control");
    let tool = world.tool();
    // A home Codex has indexed: the overlay seeds its own index and, after the
    // turn, has the real home read the thread.
    index_the_home(&world);
    let config = world.config(&format!("allowed_tools = [\"Bash({tool})\"]\n"));
    let log = world.path("app-server.log");
    let env_file = world.path("env.json");
    let snapshot = world.path("snapshot.jsonl");
    let store = World::session_store("rac");
    let output = world.oh(
        &[
            "run",
            "--harness",
            "codex",
            "--mode",
            "read-only",
            "--prompt",
            "judge it",
            "--control",
            "--session",
            "granted",
            "--session-dir",
            &store.join("s").display().to_string(),
        ],
        &config,
        &[
            ("MOCK_CODEX_APP_SERVER_LOG", log.to_str().unwrap()),
            ("MOCK_CODEX_COMPLETE_TURN", "1"),
            ("MOCK_CODEX_INDEX", "1"),
            ("MOCK_ENV_FILE", env_file.to_str().unwrap()),
            ("MOCK_HOME_SNAPSHOT", snapshot.to_str().unwrap()),
        ],
    );
    let report = json(&output);
    assert!(
        output.status.success(),
        "{report}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result = &report["results"][0];
    // Not the pooled server: a pooled turn's app-server listens on a socket,
    // and its `app_server` report says `shared`.
    assert_ne!(
        report["control"]["app_server"]["mode"], "shared",
        "{report}"
    );
    let frames: Vec<Value> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let methods: Vec<&str> = frames.iter().filter_map(|f| f["method"].as_str()).collect();
    assert!(
        methods.contains(&"thread/list"),
        "the index seed ran: {methods:?}"
    );
    assert!(methods.contains(&"turn/start"), "{methods:?}");
    let read = frames
        .iter()
        .find(|f| f["method"] == "thread/read")
        .unwrap_or_else(|| panic!("the real home never read the thread: {methods:?}"));
    assert_eq!(read["params"]["threadId"], result["session_id"]);
    // The turn's Codex started on an index the overlay seeded from the one
    // its helper built over an empty home — not the real home's, and not one
    // it had to build (and backfill) itself.
    let index = &overlay_snapshot(&snapshot)["entries"]["state_5.sqlite"];
    assert_eq!(
        index["file"], "mock codex thread index built in thread-index-seed",
        "{index}"
    );
    assert!(world.overlays().is_empty());
    assert_eq!(
        std::fs::read_to_string(world.path("codex-home/state_5.sqlite")).unwrap(),
        "mock codex thread index built in codex-home",
        "the real index is Codex's to change, never the overlay's"
    );
}

#[test]
fn list_says_which_harnesses_apply_a_run_level_allowlist() {
    let world = World::new("list");
    let config = world.config("");
    let output = world.oh(&["list"], &config, &[]);
    assert!(output.status.success(), "{output:?}");
    let listed = json(&output);
    for h in listed["harnesses"].as_array().unwrap() {
        let id = h["id"].as_str().unwrap();
        let applied = id == "claude-code" || (id == "codex" && cfg!(unix));
        assert_eq!(h["supports_run_allowed_tools"], applied, "{id}");
    }
}

#[cfg(unix)]
#[test]
fn codex_withholds_over_a_missing_home_or_a_keyring_store_named_in_its_args() {
    let world = World::new("codex-withheld");
    let tool = world.tool();
    let rule = format!("allowed_tools = [\"Bash({tool})\"]\n");
    // A keyring (or auto) store set by the identity's own args, not its file.
    let toml =
        format!("{rule}[harness.codex]\nargs = [\"-c\", \"cli_auth_credentials_store=auto\"]\n");
    let run = spawn(&world, "codex", "read-only", &toml, &[]);
    let message = run.report["results"][0]["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(message.contains("\"auto\""), "{message}");
    assert_eq!(run.env["CODEX_HOME"], world.s("codex-home"));
    // A home that does not exist has no login or sessions to link.
    let gone = world.s("no-such-home");
    let run = spawn(
        &world,
        "codex",
        "read-only",
        &rule,
        &["--env", &format!("CODEX_HOME={gone}")],
    );
    let message = run.report["results"][0]["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(message.contains("does not exist"), "{message}");
    assert!(world.overlays().is_empty());
}

/// Where a Codex login is stored is decided by the last word on it: the
/// identity's own args override the home's config, the caller's passthrough
/// (riding last) overrides those, and within one argv the later spelling wins.
/// A grant is applied exactly when that last word is the file store.
#[test]
fn the_last_credential_store_override_decides_whether_codex_withholds() {
    let world = World::new("codex-store-precedence");
    let tool = world.tool();
    let rule = format!("allowed_tools = [\"Bash({tool})\"]\n");
    std::fs::write(
        world.path("codex-home/config.toml"),
        "model = \"m\"\ncli_auth_credentials_store = \"keyring\"\n",
    )
    .unwrap();
    let identity = |args: &str| format!("{rule}[harness.codex]\nargs = [{args}]\n");
    let withheld_by = |report: &Value| -> Vec<String> {
        report["results"][0]["diagnostics"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| d["setting"] == "allowed_tools")
            .map(|d| d["message"].as_str().unwrap_or_default().to_string())
            .collect()
    };
    let applied = |report: &Value| {
        withheld_by(report).is_empty()
            && report["results"][0]["overlay_env"]["CODEX_HOME"].is_string()
    };

    // The home's keyring, put back on the file store by the identity: applied.
    let file = identity(r#""-c", "cli_auth_credentials_store=file""#);
    let run = spawn(&world, "codex", "read-only", &file, &[]);
    assert!(applied(&run.report), "{}", run.report);

    // Within one argv the later spelling wins, either way round.
    let later_file = identity(
        r#""-c", "cli_auth_credentials_store=keyring", "--config=cli_auth_credentials_store=file""#,
    );
    let run = spawn(&world, "codex", "read-only", &later_file, &[]);
    assert!(applied(&run.report), "{}", run.report);
    let later_keyring = identity(
        r#""--config", "cli_auth_credentials_store=file", "-ccli_auth_credentials_store=keyring""#,
    );
    let run = spawn(&world, "codex", "read-only", &later_keyring, &[]);
    let messages = withheld_by(&run.report);
    assert!(
        messages.len() == 1 && messages[0].contains("\"keyring\""),
        "{messages:?}"
    );

    // The caller's passthrough rides after the identity's args and overrides them.
    let config = world.config(&file);
    let profiles = ProfileScratch::new();
    let output = world
        .command(
            &[
                "run",
                "--harness",
                "codex",
                "--mode",
                "read-only",
                "--prompt",
                "judge it",
            ],
            &config,
            &[],
            &profiles,
        )
        .args(["--", "-c", "cli_auth_credentials_store=keyring"])
        .output()
        .expect("run oneharness");
    let report = json(&output);
    let messages = withheld_by(&report);
    assert!(
        messages.len() == 1 && messages[0].contains("\"keyring\""),
        "{messages:?}"
    );
    assert!(world.overlays().is_empty());
}

/// With no per-user state directory (neither `XDG_STATE_HOME` nor `HOME`)
/// there is nowhere of oneharness's own to make an overlay: Codex withholds
/// the grant by name rather than making one in the host temp dir, whose mode
/// it leaves as it was. Claude Code, which needs no overlay, still applies it.
#[test]
fn with_no_state_directory_codex_withholds_and_the_temp_dir_is_left_alone() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new("no-state-dir");
    let tool = world.tool();
    let rule = format!("allowed_tools = [\"Bash({tool})\"]\n");
    let tmp = world.path("tmp");
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
    let config = world.config(&rule);
    let argv_s = world.s("argv");
    let env_s = world.s("env.json");
    let no_state = [
        ("HOME", ""),
        ("XDG_STATE_HOME", ""),
        ("MOCK_ARGV_FILE", argv_s.as_str()),
        ("MOCK_ENV_FILE", env_s.as_str()),
    ];
    let run = |harness: &str| {
        let output = world.oh(
            &[
                "run",
                "--harness",
                harness,
                "--mode",
                "read-only",
                "--prompt",
                "judge it",
            ],
            &config,
            &no_state,
        );
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(
            output.status.code().is_some_and(|c| c == 0 || c == 1),
            "{harness}: {stderr}"
        );
        json(&output)
    };

    let grant_messages = |report: &Value| -> Vec<String> {
        report["results"][0]["diagnostics"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| d["setting"] == "allowed_tools")
            .map(|d| d["message"].as_str().unwrap_or_default().to_string())
            .collect()
    };
    let report = run("codex");
    let messages = grant_messages(&report);
    assert!(
        messages.len() == 1
            && messages[0].contains("withheld on `codex`")
            && messages[0].contains("no per-user state directory"),
        "{messages:?}"
    );
    assert!(report["results"][0]["overlay_env"].is_null(), "{report}");
    assert_eq!(
        env_of(&world.path("env.json"))["CODEX_HOME"],
        world.s("codex-home")
    );
    assert!(world.overlays().is_empty());
    assert_eq!(
        std::fs::metadata(&tmp).unwrap().permissions().mode() & 0o777,
        0o755,
        "the host temp dir's mode was changed"
    );

    // A relative state directory is no place of oneharness's own either: it
    // would land under whatever directory the run started in.
    let started_in = world.path("project");
    let profiles = ProfileScratch::new();
    let output = world
        .command(
            &[
                "run",
                "--harness",
                "codex",
                "--mode",
                "read-only",
                "--prompt",
                "judge it",
            ],
            &config,
            &[("HOME", "home-rel"), ("XDG_STATE_HOME", "state-rel")],
            &profiles,
        )
        .current_dir(&started_in)
        .output()
        .expect("run oneharness");
    let messages = grant_messages(&json(&output));
    assert!(
        messages.len() == 1 && messages[0].contains("no per-user state directory"),
        "{messages:?}"
    );
    assert!(!started_in.join("state-rel").exists() && !started_in.join("home-rel").exists());

    let report = run("claude-code");
    assert!(grant_messages(&report).is_empty(), "{report}");
    let argv = argv_of(&world.path("argv"));
    assert!(
        flag_values(&argv, "--allowedTools").contains(&format!("Bash({tool}:*)").as_str()),
        "{argv:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_helper_app_server_that_never_answers_leaves_the_run_whole() {
    // An indexed home makes the overlay seed its own index and, for the thread
    // the run continues, repair the real one, both through a Codex app-server. Here the "app-server" is a harness
    // double that answers no JSON-RPC: the run still completes, says why on
    // stderr, and leaves nothing behind.
    let world = World::new("helpers-silent");
    index_the_home(&world);
    let tool = world.tool();
    let run = spawn(
        &world,
        "codex",
        "read-only",
        &format!("allowed_tools = [\"Bash({tool})\"]\n"),
        &["--resume", "thread-continued"],
    );
    assert_eq!(run.report["results"][0]["status"], "ok", "{}", run.report);
    assert!(world.overlays().is_empty(), "{:?}", world.overlays());
    assert_eq!(
        std::fs::read_to_string(world.path("codex-home/state_5.sqlite")).unwrap(),
        "mock codex thread index built in codex-home"
    );
}

/// Have the Codex double run once, ungranted, in the world's real home, as a
/// home Codex has used is: its first run opens the thread index.
fn index_the_home(world: &World) {
    index_the_home_with(world, &[]);
}

/// [`index_the_home`], with `extra` in that Codex's environment.
fn index_the_home_with(world: &World, extra: &[(&str, &str)]) {
    let config = world.config("");
    let mut envs = vec![("MOCK_CODEX_INDEX", "1")];
    envs.extend_from_slice(extra);
    let output = world.oh(
        &[
            "run",
            "--harness",
            "codex",
            "--mode",
            "read-only",
            "--prompt",
            "p",
        ],
        &config,
        &envs,
    );
    assert!(output.status.code().is_some_and(|c| c < 2), "{output:?}");
    assert!(world.path("codex-home/state_5.sqlite").is_file());
}

/// Poll `until` for up to ten seconds.
fn eventually(what: &str, until: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !until() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// The processes of this user carrying `marker` as their run overlay
/// (Linux, where `/proc` holds each process's environment).
#[cfg(target_os = "linux")]
fn marked(marker: &str) -> Vec<String> {
    let needle = format!("ONEHARNESS_RUN_OVERLAY={marker}\0");
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .chars()
                .all(|c| c.is_ascii_digit())
        })
        .filter(|e| {
            std::fs::read(e.path().join("environ"))
                .is_ok_and(|env| String::from_utf8_lossy(&env).contains(&needle))
        })
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

#[cfg(unix)]
#[test]
fn a_killed_granted_run_is_reclaimed_by_the_next_run_and_a_live_one_beside_it_completes() {
    let world = World::new("killed");
    let tool = world.tool();
    let config = world.config(&format!("allowed_tools = [\"Bash({tool})\"]\n"));
    let granted = [
        "run",
        "--harness",
        "codex",
        "--mode",
        "read-only",
        "--prompt",
        "p",
    ];
    let profiles = ProfileScratch::new();
    // The killed run's Codex creates a top-level file, then waits forever.
    let gate_killed = world.s("gate-killed");
    let mut killed = world
        .command(
            &granted,
            &config,
            &[
                ("MOCK_OUTPUT_GATE", gate_killed.as_str()),
                ("MOCK_HOME_WRITE", "session_index.jsonl={}"),
            ],
            &profiles,
        )
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    eventually("the killed run's overlay", || {
        world.overlays().len() == 1
            && std::fs::read_dir(world.overlay_root())
                .unwrap()
                .flatten()
                .any(|e| e.path().join("codex-home/session_index.jsonl").is_file())
    });
    let killed_overlay = world.overlays().pop().unwrap();
    let gate_live = world.s("gate-live");
    let live = world
        .command(
            &granted,
            &config,
            &[("MOCK_OUTPUT_GATE", gate_live.as_str())],
            &profiles,
        )
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    eventually("the live run's overlay", || world.overlays().len() == 2);
    killed.kill().unwrap();
    killed.wait().unwrap();
    // SIGKILL ran no cleanup: the killed run's overlay is still there.
    assert!(world.overlays().contains(&killed_overlay));

    let next = world.oh(
        &["run", "--harness", "claude-code", "--prompt", "p"],
        &config,
        &[],
    );
    assert!(next.status.code().is_some_and(|c| c < 2), "{next:?}");
    let left = world.overlays();
    assert!(
        !left.contains(&killed_overlay),
        "the killed run's overlay survived: {left:?}"
    );
    assert_eq!(
        left.len(),
        1,
        "the live run's overlay was reclaimed: {left:?}"
    );
    #[cfg(target_os = "linux")]
    assert!(
        marked(&killed_overlay).is_empty(),
        "the killed run's Codex outlived the reclaim"
    );
    // What the killed run's Codex created is in the real home.
    assert_eq!(
        std::fs::read_to_string(world.path("codex-home/session_index.jsonl")).unwrap(),
        "{}"
    );

    std::fs::write(&gate_live, "").unwrap();
    let live = live.wait_with_output().unwrap();
    let report = json(&live);
    assert_eq!(report["results"][0]["status"], "ok", "{report}");
    assert!(world.overlays().is_empty());
}

#[test]
fn a_grant_under_read_only_keeps_a_lean_tool_set_narrowed() {
    let world = World::new("tool-set");
    let tool = world.tool();
    let rule = format!("Bash({tool}:*)");
    for (tool_set, tools, allowed) in [
        // Shell is not a read-only tool, so a lean set naming it loads only
        // what reads — and the grant adds `Bash` for its rule alone.
        (
            "[\"shell\", \"read\"]",
            vec!["Read", "Bash"],
            vec!["Read", rule.as_str()],
        ),
        ("[\"shell\"]", vec!["Bash"], vec![rule.as_str()]),
    ] {
        let toml = format!("allowed_tools = [\"Bash({tool})\"]\ntool_set = {tool_set}\n");
        let run = spawn(&world, "claude-code", "read-only", &toml, &[]);
        assert_eq!(flag_values(&run.argv, "--tools"), tools, "{tool_set}");
        assert_eq!(
            flag_values(&run.argv, "--allowedTools"),
            allowed,
            "{tool_set}"
        );
        assert_eq!(flag_value(&run.argv, "--permission-mode"), Some("dontAsk"));
    }
}

#[test]
fn codex_with_only_rules_it_cannot_express_runs_as_without_and_names_them() {
    let world = World::new("codex-unexpressible");
    let toml = "allowed_tools = [\"Edit\", \"Bash(git status)\"]\n";
    let without = spawn(&world, "codex", "default", "", &[]);
    let with = spawn(&world, "codex", "default", toml, &[]);
    assert_eq!(with.argv, without.argv);
    assert_eq!(with.env, without.env);
    let result = &with.report["results"][0];
    assert!(result.get("overlay_env").is_none());
    let message = result["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["setting"] == "allowed_tools")
        .unwrap()["message"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(message.contains("`Edit`, `Bash(git status)`"), "{message}");
    assert!(message.contains("nothing was applied"), "{message}");
    assert!(world.overlays().is_empty());
}

/// The siblings Codex writes beside a nested entry that cannot be returned,
/// enough of them that a merge stopping at the blocked one would strand some
/// whichever order the filesystem lists them in.
const NESTED_SIBLINGS: [&str; 6] = ["b", "c", "d", "e", "f", "g"];

// llmlint: ignore-block[e2e_not_mocked] The same `--bin` seam as the block above `mock()`: the real built `oneharness` runs and merges the overlay home back; only codex is the repository's mock harness, scripting its home writes (MOCK_HOME_WRITE) because a real Codex cannot be made to replace a linked directory with a file on demand, and live/control/run_allowlist_live.py holds the overlay to the real Codex.
/// A granted run whose Codex creates a directory, replaces a linked file and
/// replaces a linked directory with a file: the first two reach the real home,
/// the third is refused naming both paths, and the run is whole. The same
/// refusal nested inside a directory Codex replaced does not stop the merge:
/// every sibling beside it still reaches the real home.
#[cfg(unix)]
fn assert_teardown_returns_what_codex_wrote(world: &World, state: &Path) {
    std::fs::create_dir_all(world.path("codex-home/blocked")).unwrap();
    std::fs::write(world.path("codex-home/blocked/kept"), "k").unwrap();
    std::fs::create_dir_all(world.path("codex-home/nested/a-dir")).unwrap();
    std::fs::write(world.path("codex-home/nested/a-dir/kept"), "k").unwrap();
    let nested: String = std::iter::once("nested/a-dir=file;".to_string())
        .chain(NESTED_SIBLINGS.iter().map(|n| format!("nested/{n}={n};")))
        .collect();
    let tool = world.tool();
    let config = world.config(&format!("allowed_tools = [\"Bash({tool})\"]\n"));
    let state = state.display().to_string();
    let output = world.oh(
        &[
            "run",
            "--harness",
            "codex",
            "--mode",
            "read-only",
            "--prompt",
            "p",
        ],
        &config,
        &[
            ("XDG_STATE_HOME", state.as_str()),
            (
                "MOCK_HOME_WRITE",
                &format!(
                    "made/deep/f=c;config.toml=model = \"n\"\n;blocked=file;{nested}\
                     rules/default.rules=prefix_rule(pattern=[\"ls\"], decision=\"allow\")\n"
                ),
            ),
        ],
    );
    let report = json(&output);
    assert_eq!(report["results"][0]["status"], "ok", "{report}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("could not return") && stderr.contains("a directory is in the way"),
        "{stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(world.path("codex-home/made/deep/f")).unwrap(),
        "c"
    );
    assert_eq!(
        std::fs::read_to_string(world.path("codex-home/config.toml")).unwrap(),
        "model = \"n\"\n"
    );
    assert!(
        !std::fs::symlink_metadata(world.path("codex-home/config.toml"))
            .unwrap()
            .is_symlink()
    );
    assert_eq!(
        std::fs::read_to_string(world.path("codex-home/blocked/kept")).unwrap(),
        "k"
    );
    assert_eq!(
        std::fs::read_to_string(world.path("codex-home/nested/a-dir/kept")).unwrap(),
        "k"
    );
    for n in NESTED_SIBLINGS {
        assert_eq!(
            std::fs::read_to_string(world.path(&format!("codex-home/nested/{n}"))).ok(),
            Some(n.to_string()),
            "a sibling of the blocked entry was stranded in the overlay"
        );
    }
    // A rules file Codex wrote (an approval it saved) is the user's now; the
    // run's own rules file never leaves the overlay.
    assert_eq!(
        std::fs::read_to_string(world.path("codex-home/rules/default.rules")).unwrap(),
        "prefix_rule(pattern=[\"ls\"], decision=\"allow\")\n"
    );
    assert!(!world.path("codex-home/rules/oneharness-run.rules").exists());
    let root = Path::new(&state).join("oneharness/run-overlays");
    assert!(
        !root.exists(),
        "the overlay outlived the run under {}",
        root.display()
    );
}
// llmlint: ignore-end[e2e_not_mocked]

#[cfg(unix)]
#[test]
fn teardown_returns_what_codex_wrote_to_the_real_home() {
    let world = World::new("teardown");
    assert_teardown_returns_what_codex_wrote(&world, &world.path("state"));
}

/// The same across filesystems: an overlay under a tmpfs (`/dev/shm`) over a
/// real home on disk, where a rename cannot move a file and teardown copies.
#[cfg(target_os = "linux")]
#[test]
fn teardown_returns_what_codex_wrote_across_filesystems() {
    let shm = Path::new("/dev/shm");
    if !shm.is_dir() {
        eprintln!("no /dev/shm on this host: the cross-filesystem teardown is covered elsewhere");
        return;
    }
    let world = World::new("teardown-xfs");
    let state = ScratchDir::under(shm, "run-allowlist-xfs").unwrap();
    assert_teardown_returns_what_codex_wrote(&world, state.path());
}

#[cfg(unix)]
#[test]
fn a_codex_config_that_cannot_be_read_withholds_the_grant() {
    let world = World::new("codex-bad-config");
    std::fs::write(
        world.path("codex-home/config.toml"),
        "this is = = not toml\n",
    )
    .unwrap();
    let tool = world.tool();
    let run = spawn(
        &world,
        "codex",
        "read-only",
        &format!("allowed_tools = [\"Bash({tool})\"]\n"),
        &[],
    );
    let message = run.report["results"][0]["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(message.contains("is not valid TOML"), "{message}");
    assert_eq!(run.env["CODEX_HOME"], world.s("codex-home"));
    assert!(world.overlays().is_empty());
}

#[cfg(unix)]
#[test]
fn every_prompt_of_a_granted_batch_runs_on_an_overlay_of_its_own() {
    let world = World::new("batch");
    let tool = world.tool();
    let config = world.config(&format!("allowed_tools = [\"Bash({tool})\"]\n"));
    let output = world.oh(
        &[
            "run",
            "--harness",
            "codex",
            "--mode",
            "read-only",
            "--prompt",
            "one",
            "--prompt",
            "two",
        ],
        &config,
        &[],
    );
    let report = json(&output);
    let results = report["results"].as_array().unwrap();
    assert_eq!(results.len(), 2, "{report}");
    let homes: Vec<&str> = results
        .iter()
        .map(|r| r["overlay_env"]["CODEX_HOME"].as_str().unwrap())
        .collect();
    assert_ne!(homes[0], homes[1], "two prompts shared one overlay");
    for result in results {
        assert!(
            result["overlay_timings"]["teardown_ms"].is_u64(),
            "{result}"
        );
    }
    assert!(world.overlays().is_empty(), "{:?}", world.overlays());
}

#[cfg(unix)]
#[test]
fn a_fallback_chain_applies_the_grant_to_the_candidate_that_serves() {
    // The first candidate's identity has no home: its grant is withheld and
    // it is skipped (`auth`), so the chain falls through to Claude Code, which
    // runs granted.
    let world = World::new("fallback");
    let tool = world.tool();
    let gone = world.s("no-such-codex-home");
    let config = world.config(&format!(
        "allowed_tools = [\"Bash({tool})\"]\n\
         [harness.codex.variant.gone.env_from]\nCODEX_HOME = \"OH_GONE_CODEX_HOME\"\n"
    ));
    let argv_file = world.path("argv");
    let output = world.oh(
        &[
            "run",
            "--harness",
            "codex:gone,claude-code",
            "--mode",
            "read-only",
            "--prompt",
            "p",
        ],
        &config,
        &[
            ("MOCK_ARGV_FILE", argv_file.to_str().unwrap()),
            ("OH_GONE_CODEX_HOME", gone.as_str()),
        ],
    );
    let report = json(&output);
    assert_eq!(report["fallback"]["ran"], "claude-code", "{report}");
    let results = report["results"].as_array().unwrap();
    assert_eq!(results[0]["status"], "skipped");
    assert!(results[0].get("overlay_env").is_none());
    let argv = argv_of(&argv_file);
    assert!(flag_values(&argv, "--allowedTools").contains(&format!("Bash({tool}:*)").as_str()));
    assert!(world.overlays().is_empty());
}

#[cfg(unix)]
#[test]
fn a_granted_run_keeps_one_overlay_across_its_schema_retries() {
    let world = World::new("schema-retry");
    let tool = world.tool();
    let config = world.config(&format!("allowed_tools = [\"Bash({tool})\"]\n"));
    let attempts = world.path("attempts.log");
    let schema = world.path("schema.json");
    std::fs::write(&schema, r#"{"type":"object","required":["a"]}"#).unwrap();
    let schema = schema.display().to_string();
    let output = world.oh(
        &[
            "run",
            "--harness",
            "codex",
            "--mode",
            "read-only",
            "--prompt",
            "p",
            "--schema",
            &schema,
            "--schema-max-retries",
            "2",
        ],
        &config,
        &[
            ("MOCK_HOME_WRITE", "seen=x"),
            ("MOCK_ATTEMPT_FILE", attempts.to_str().unwrap()),
        ],
    );
    let report = json(&output);
    let result = &report["results"][0];
    assert_eq!(result["schema_attempts"], 3, "{result}");
    assert!(result["overlay_env"]["CODEX_HOME"].is_string(), "{result}");
    assert!(world.overlays().is_empty(), "{:?}", world.overlays());
    // Each attempt wrote through the one overlay home, returned at the end.
    assert_eq!(
        std::fs::read_to_string(world.path("codex-home/seen")).unwrap(),
        "x"
    );
}

#[cfg(unix)]
#[test]
fn a_codex_store_that_cannot_be_determined_withholds_the_grant() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new("codex-unknown-store");
    let tool = world.tool();
    let rule = format!("allowed_tools = [\"Bash({tool})\"]\n");
    let config = world.path("codex-home/config.toml");
    let message = |run: &Spawn| {
        run.report["results"][0]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["setting"] == "allowed_tools")
            .unwrap()["message"]
            .as_str()
            .unwrap()
            .to_string()
    };
    // A store named as no string.
    std::fs::write(&config, "cli_auth_credentials_store = 5\n").unwrap();
    let run = spawn(&world, "codex", "read-only", &rule, &[]);
    assert!(message(&run).contains("not a store"), "{}", message(&run));
    // A store this release does not know.
    std::fs::write(&config, "cli_auth_credentials_store = \"vault\"\n").unwrap();
    let run = spawn(&world, "codex", "read-only", &rule, &[]);
    assert!(
        message(&run).contains("not one an overlay is known to reach"),
        "{}",
        message(&run)
    );
    assert_eq!(run.env["CODEX_HOME"], world.s("codex-home"));
    // A config the run cannot read (skipped where permissions do not bind,
    // as for root).
    std::fs::write(&config, "model = \"m\"\n").unwrap();
    std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&config).is_err() {
        let run = spawn(&world, "codex", "read-only", &rule, &[]);
        assert!(
            message(&run).contains("could not be read"),
            "{}",
            message(&run)
        );
        assert!(run.report["results"][0].get("overlay_env").is_none());
    }
    std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(world.overlays().is_empty());
}

#[cfg(unix)]
#[test]
fn a_helper_that_refuses_answers_badly_or_never_answers_leaves_the_turn_whole() {
    // Only the helper that never answers runs under a short deadline: a loaded
    // machine can miss that one before the others give their answer.
    for (reply, limits, says) in [
        ("error", &[][..], "the mock refuses thread/list"),
        ("no-result", &[], "answered with no result object"),
        (
            "silent",
            &[("MOCK_CODEX_SEED_DEADLINE_MS", "300")],
            "within 300ms",
        ),
    ] {
        let world = World::new(&format!("h-{reply}"));
        let store = World::session_store("rah");
        index_the_home(&world);
        let tool = world.tool();
        let config = world.config(&format!("allowed_tools = [\"Bash({tool})\"]\n"));
        let log = world.path("app-server.log");
        let mut envs = vec![
            ("MOCK_CODEX_APP_SERVER_LOG", log.to_str().unwrap()),
            ("MOCK_CODEX_COMPLETE_TURN", "1"),
            ("MOCK_CODEX_HELPER_REPLY", reply),
        ];
        envs.extend_from_slice(limits);
        let output = world.oh(
            &[
                "run",
                "--harness",
                "codex",
                "--mode",
                "read-only",
                "--prompt",
                "judge it",
                "--control",
                "--session",
                "granted",
                "--session-dir",
                &store.join("s").display().to_string(),
            ],
            &config,
            &envs,
        );
        let report = json(&output);
        assert_eq!(report["results"][0]["status"], "ok", "{reply}: {report}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("could not build the run overlay's Codex thread index")
                && stderr.contains(says),
            "{reply}: {stderr}"
        );
        assert!(
            stderr.contains("could not record the granted run's Codex thread"),
            "{reply}: {stderr}"
        );
        assert!(
            world.overlays().is_empty(),
            "{reply}: {:?}",
            world.overlays()
        );
    }
}

/// Index the home as [`index_the_home`] does, its Codex also leaving a WAL
/// beside the database and an older version's larger index, which is not what a
/// reindex rebuilds. Answers the bytes the current index holds.
fn sized_index(world: &World) -> u64 {
    let older = "x".repeat(9999);
    let written = format!("state_5.sqlite-wal=pages;state_4.sqlite={older}");
    index_the_home_with(world, &[("MOCK_HOME_WRITE", &written)]);
    ["state_5.sqlite", "state_5.sqlite-wal"]
        .iter()
        .map(|name| {
            std::fs::metadata(world.path("codex-home").join(name))
                .unwrap()
                .len()
        })
        .sum()
}

/// The arguments of one granted Codex turn, streamed or not.
fn granted_codex(stream: bool) -> Vec<&'static str> {
    let mut args = vec![
        "run",
        "--harness",
        "codex",
        "--mode",
        "read-only",
        "--prompt",
        "judge it",
    ];
    if stream {
        args.push("--stream");
    }
    args
}

/// A Codex turn's own JSONL: one tool call, then its answer.
const CODEX_TURN: &str = concat!(
    r#"{"type":"thread.started","thread_id":"th-seed"}"#,
    "\n",
    r#"{"type":"item.completed","item":{"id":"i1","type":"command_execution","command":"ls","aggregated_output":"a","exit_code":0,"status":"completed"}}"#,
    "\n",
    r#"{"type":"item.completed","item":{"id":"i2","type":"agent_message","text":"judged"}}"#,
    "\n",
);

/// A world whose seeding helpers answer as `replies` scripts, and the
/// environment of a run in it.
struct Seeding {
    world: World,
    config: PathBuf,
    log: String,
    snapshot: PathBuf,
    /// What the real home's current index holds.
    index_bytes: u64,
}

impl Seeding {
    fn new(tag: &str) -> Seeding {
        let world = World::new(tag);
        let index_bytes = sized_index(&world);
        let config = world.config(&format!("allowed_tools = [\"Bash({})\"]\n", world.tool()));
        Seeding {
            log: world.s("app-server.log"),
            snapshot: world.path("snapshot.jsonl"),
            config,
            index_bytes,
            world,
        }
    }

    fn envs<'a>(&'a self, extra: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
        let mut envs = vec![
            ("MOCK_CODEX_APP_SERVER_LOG", self.log.as_str()),
            ("MOCK_CODEX_INDEX", "1"),
            ("MOCK_HOME_SNAPSHOT", self.snapshot.to_str().unwrap()),
            ("MOCK_STDOUT", CODEX_TURN),
        ];
        envs.extend_from_slice(extra);
        envs
    }

    fn run(&self, stream: bool, extra: &[(&str, &str)]) -> Output {
        self.world
            .oh(&granted_codex(stream), &self.config, &self.envs(extra))
    }

    /// The home whose Codex built the index the turn ran on.
    fn index_built_in(&self) -> String {
        let index = &overlay_snapshot(&self.snapshot)["entries"]["state_5.sqlite"]["file"];
        index
            .as_str()
            .and_then(|text| text.strip_prefix("mock codex thread index built in "))
            .unwrap_or_else(|| panic!("the turn ran on no index of the mock's: {index}"))
            .to_string()
    }

    fn seeds_asked_for(&self) -> usize {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains("\"thread/list\""))
            .count()
    }
}

fn lines(output: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}")))
        .collect()
}

/// `output` ran its turn on a seeded index and said nothing of the index.
fn assert_seeded_quietly(output: &Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let lines = lines(output);
    let result = &lines.last().unwrap()["report"]["results"][0];
    assert_eq!(result["status"], "ok", "{result}\n{stderr}");
    assert!(result.get("codex_reindex").is_none(), "{result}");
    assert!(
        lines.iter().all(|line| line["type"] != "codex-reindex"),
        "{lines:?}"
    );
    assert!(!stderr.contains("index"), "{stderr}");
}

#[test]
fn a_seeding_helper_slower_than_five_seconds_still_seeds_the_run() {
    let seeding = Seeding::new("seed-slow");
    let output = seeding.run(true, &[("MOCK_CODEX_SEED_REPLY", "5500")]);
    assert_seeded_quietly(&output);
    assert_eq!(seeding.index_built_in(), "thread-index-seed");
    assert_eq!(seeding.seeds_asked_for(), 1);
}

#[test]
fn a_seeding_helper_that_never_answers_is_replaced_and_the_second_one_seeds_the_run() {
    let seeding = Seeding::new("seed-second");
    let output = seeding.run(
        true,
        &[
            ("MOCK_CODEX_SEED_REPLY", "silent,ok"),
            // Long enough for the second helper's answer on a loaded machine.
            ("MOCK_CODEX_SEED_DEADLINE_MS", "4000"),
        ],
    );
    assert_seeded_quietly(&output);
    assert_eq!(seeding.index_built_in(), "thread-index-seed-2");
    assert_eq!(seeding.seeds_asked_for(), 2);
}

/// Each way a seed is given up: the turn still runs, on an index its own Codex
/// builds, and the stream and the report both say so, why, and how large the
/// real index is. Only a missed deadline is waited for, so every other case
/// runs under the real one, which the time bound shows it never reached.
#[test]
fn a_seed_given_up_is_told_in_the_stream_and_the_report_and_the_turn_still_runs() {
    let missed: &[(&str, &str)] = &[("MOCK_CODEX_SEED_DEADLINE_MS", "300")];
    for (reply, limits, reason, detail) in [
        ("exit", &[][..], "helper_ended", "the helper ended first"),
        ("error", &[], "helper_error", "the mock refuses thread/list"),
        ("no-result", &[], "helper_error", "no result object"),
        ("silent", missed, "helper_timeout", "within 300ms"),
    ] {
        for stream in [true, false] {
            let seeding = Seeding::new(&format!("up-{reply}-{stream}"));
            let mut envs = vec![("MOCK_CODEX_SEED_REPLY", reply)];
            envs.extend_from_slice(limits);
            let started = std::time::Instant::now();
            let output = seeding.run(stream, &envs);
            let waited = started.elapsed();
            assert!(
                waited < std::time::Duration::from_secs(60),
                "{reply}: waited {waited:?}"
            );
            let lines = if stream {
                lines(&output)
            } else {
                vec![serde_json::json!({ "report": json(&output) })]
            };
            let report = &lines.last().unwrap()["report"];
            let result = &report["results"][0];
            assert_eq!(result["status"], "ok", "{reply}: {report}");
            assert_eq!(result["text"], "judged", "{reply}: {report}");
            assert_eq!(seeding.index_built_in(), "codex-home", "{reply}");
            if limits.is_empty() {
                assert_eq!(seeding.seeds_asked_for(), 1, "{reply}");
            } else {
                // Two deadlines, not two requests: a loaded machine can miss
                // one so short before its helper reads the request.
                let both = std::time::Duration::from_millis(600);
                assert!(waited >= both, "{reply}: waited only {waited:?}");
            }

            let told = &result["codex_reindex"];
            assert_eq!(told["reason"], reason, "{reply}: {told}");
            assert_eq!(
                told["real_index_bytes"], seeding.index_bytes,
                "{reply}: {told}"
            );
            assert!(
                told["detail"].as_str().unwrap().contains(detail),
                "{reply}: {told}"
            );
            if stream {
                // Once, before every event of the turn, and the same record.
                let kinds: Vec<&str> = lines.iter().filter_map(|l| l["type"].as_str()).collect();
                assert_eq!(kinds, ["codex-reindex", "event", "event", "result"]);
                assert_eq!(lines[0]["harness_id"], "codex");
                assert_eq!(&lines[0]["reindex"], told);
            }
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("could not build the run overlay's Codex thread index")
                    && stderr.contains(&format!("{} bytes", seeding.index_bytes)),
                "{reply}: {stderr}"
            );
            assert!(seeding.world.overlays().is_empty(), "{reply}");
        }
    }
}

/// A controlled turn, on an app-server of its own, tells the same: streamed as
/// a chain of one, and buffered in parallel mode, which drives it another way.
#[test]
fn a_controlled_turn_without_a_seed_tells_of_the_reindex() {
    for (tag, how) in [
        ("rsc", &["--stream"][..]),
        ("rsp", &["--run-mode", "parallel"][..]),
    ] {
        let seeding = Seeding::new(tag);
        let store = World::session_store(tag);
        let sessions = store.join("s").display().to_string();
        let mut args = granted_codex(false);
        args.extend(["--control", "--session", "granted", "--session-dir"]);
        args.push(&sessions);
        args.extend_from_slice(how);
        let output = seeding.world.oh(
            &args,
            &seeding.config,
            &[
                ("MOCK_CODEX_APP_SERVER_LOG", seeding.log.as_str()),
                ("MOCK_CODEX_COMPLETE_TURN", "1"),
                ("MOCK_CODEX_SEED_REPLY", "error"),
            ],
        );
        let report = if how == ["--stream"] {
            let lines = lines(&output);
            assert_eq!(lines[0]["type"], "codex-reindex", "{lines:?}");
            lines.last().unwrap()["report"].clone()
        } else {
            json(&output)
        };
        let result = &report["results"][0];
        assert_eq!(result["status"], "ok", "{tag}: {report}");
        let told = &result["codex_reindex"];
        assert_eq!(told["reason"], "helper_error", "{tag}: {report}");
        assert_eq!(told["real_index_bytes"], seeding.index_bytes, "{tag}");
    }
}

/// Each prompt of a batch has an overlay, so a seed, of its own: the one given
/// up is told of on its own result alone.
#[test]
fn a_batch_tells_of_the_reindex_on_the_prompt_whose_seed_was_given_up() {
    let seeding = Seeding::new("seed-batch");
    let mut args = granted_codex(false);
    args.extend(["--prompt", "judge another"]);
    let output = seeding.world.oh(
        &args,
        &seeding.config,
        &seeding.envs(&[("MOCK_CODEX_SEED_REPLY", "error,ok")]),
    );
    let report = json(&output);
    let results = report["results"].as_array().unwrap();
    assert_eq!(results.len(), 2, "{report}");
    assert!(results.iter().all(|r| r["status"] == "ok"), "{report}");
    assert_eq!(results[0]["codex_reindex"]["reason"], "helper_error");
    assert!(results[1].get("codex_reindex").is_none(), "{report}");
}

/// A helper that answers without having built an index seeds nothing, which is
/// told like every other give-up.
#[test]
fn a_helper_that_built_no_index_is_a_seed_given_up() {
    let seeding = Seeding::new("seed-empty");
    let output = seeding.world.oh(
        &granted_codex(false),
        &seeding.config,
        &[("MOCK_CODEX_APP_SERVER_LOG", seeding.log.as_str())],
    );
    let told = json(&output)["results"][0]["codex_reindex"].clone();
    assert_eq!(told["reason"], "seed_unusable", "{told}");
    assert_eq!(told["real_index_bytes"], seeding.index_bytes, "{told}");

    let output = seeding
        .world
        .command_as(
            &granted_codex(false),
            &seeding.config,
            &[("MOCK_CODEX_APP_SERVER_LOG", seeding.log.as_str())],
            &ProfileScratch::new(),
            "text",
        )
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        text.contains("the index the helper Codex built could not be used")
            && text.contains("built no thread index"),
        "{text}"
    );
}

/// A deadline that is not whole milliseconds is said to be ignored, and the
/// real one stands: the slow helper still seeds the run.
#[test]
fn a_test_deadline_that_is_no_number_is_ignored_aloud() {
    let seeding = Seeding::new("seed-bad-limit");
    let output = seeding.run(
        false,
        &[
            ("MOCK_CODEX_SEED_REPLY", "50"),
            ("MOCK_CODEX_SEED_DEADLINE_MS", "soon"),
        ],
    );
    let result = json(&output)["results"][0].clone();
    assert_eq!(result["status"], "ok", "{result}");
    assert!(result.get("codex_reindex").is_none(), "{result}");
    assert_eq!(seeding.index_built_in(), "thread-index-seed");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("ignoring MOCK_CODEX_SEED_DEADLINE_MS=\"soon\""),
        "{stderr}"
    );
}

/// A reader that has closed the output cannot be told, so the run is over
/// before the Codex it would wait hours for starts, in either view.
#[test]
fn a_reader_gone_before_the_announcement_keeps_codex_from_starting() {
    for format in ["json", "text"] {
        let seeding = Seeding::new(&format!("seed-closed-{format}"));
        let turns = seeding.world.path("exec.log");
        let mut run = seeding
            .world
            .command_as(
                &granted_codex(true),
                &seeding.config,
                &seeding.envs(&[
                    // Long enough that the reader is gone before the answer.
                    ("MOCK_CODEX_SEED_REPLY", "silent"),
                    ("MOCK_CODEX_SEED_DEADLINE_MS", "1000"),
                    ("MOCK_LOG_FILE", turns.to_str().unwrap()),
                ]),
                &ProfileScratch::new(),
                format,
            )
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        drop(run.stdout.take().unwrap());
        let output = run.wait_with_output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("could not build the run overlay's Codex thread index"),
            "{format}: the run ended before its announcement: {stderr}"
        );
        assert!(!stderr.contains("panicked"), "{format}: {stderr}");
        assert_ne!(output.status.code(), Some(0), "{format}: {stderr}");
        assert!(!turns.exists(), "{format}: Codex started with no reader");
        assert!(seeding.world.overlays().is_empty(), "{format}");
    }
}

/// With history on, the line that locates the run comes first and the
/// announcement next, both ahead of the turn, and each is a line of the
/// published stream contract.
#[test]
fn the_opening_line_comes_before_the_announcement() {
    use oneharness_core::domain::report::RunStreamEnvelope;
    let seeding = Seeding::new("seed-history");
    let store = seeding.world.s("history");
    let mut args = granted_codex(true);
    args.extend(["--history", "--history-dir", &store]);
    let output = seeding.world.oh(
        &args,
        &seeding.config,
        &seeding.envs(&[("MOCK_CODEX_SEED_REPLY", "error")]),
    );
    let lines = lines(&output);
    let kinds: Vec<&str> = lines.iter().filter_map(|l| l["type"].as_str()).collect();
    assert_eq!(
        kinds,
        ["run-started", "codex-reindex", "event", "event", "result"]
    );
    let told = &lines.last().unwrap()["report"]["results"][0]["codex_reindex"];
    match serde_json::from_value(lines[1].clone()).unwrap() {
        RunStreamEnvelope::CodexReindex(started) => {
            assert_eq!(started.harness_id.to_string(), "codex");
            assert_eq!(&serde_json::to_value(started.reindex).unwrap(), told);
        }
        other => panic!("{other:?}"),
    }
}

/// A chain that falls through to its Codex tells of that Codex's reindex, on
/// its result and not on the one it fell through, streamed or not.
#[test]
fn a_chain_that_falls_through_to_its_codex_tells_of_the_reindex() {
    for stream in [true, false] {
        let seeding = Seeding::new("seed-fell");
        let mut args = granted_codex(stream);
        args.splice(1..1, ["--harness", "claude-code"]);
        let output = seeding
            .world
            .command(
                &args,
                &seeding.config,
                &seeding.envs(&[("MOCK_CODEX_SEED_REPLY", "error")]),
                &ProfileScratch::new(),
            )
            .args(["--bin", "claude-code=/nonexistent/claude"])
            .output()
            .unwrap();
        let report = if stream {
            let lines = lines(&output);
            assert_eq!(lines[0]["type"], "codex-reindex", "{lines:?}");
            assert_eq!(lines[0]["harness_id"], "codex", "{lines:?}");
            lines.last().unwrap()["report"].clone()
        } else {
            json(&output)
        };
        assert_eq!(report["fallback"]["ran"], "codex", "{report}");
        let results = report["results"].as_array().unwrap();
        assert_eq!(results.len(), 2, "{report}");
        assert!(results[0].get("codex_reindex").is_none(), "{report}");
        assert_eq!(results[1]["codex_reindex"]["reason"], "helper_error");
    }
}

/// A Codex whose login fails never starts, so nothing is told of a reindex
/// though its overlay got no seed.
#[test]
fn a_codex_whose_login_fails_tells_of_no_reindex() {
    let seeding = Seeding::new("seed-login");
    let output = seeding.run(
        true,
        &[
            ("OPENAI_API_KEY", "sk-granted"),
            ("CODEX_API_KEY", ""),
            ("MOCK_CODEX_LOGIN_EXIT", "1"),
            ("MOCK_CODEX_SEED_REPLY", "error"),
        ],
    );
    assert_eq!(seeding.seeds_asked_for(), 1, "the overlay was seeded");
    let lines = lines(&output);
    assert!(
        lines.iter().all(|line| line["type"] != "codex-reindex"),
        "{lines:?}"
    );
    let result = &lines.last().unwrap()["report"]["results"][0];
    assert_eq!(result["status"], "nonzero", "{result}");
    assert!(result.get("codex_reindex").is_none(), "{result}");
}

/// The silence the event is for: this Codex has started and holds back every
/// byte of its turn, as one indexing the real sessions does, and the caller
/// already has the whole account.
#[test]
fn the_caller_holds_the_reindex_event_while_codex_is_still_silent() {
    use std::io::{BufRead, BufReader, Read};
    let seeding = Seeding::new("seed-paused");
    let gate = seeding.world.s("gate");
    let started = seeding.world.path("started.log");
    let profiles = ProfileScratch::new();
    let mut run = seeding
        .world
        .command(
            &granted_codex(true),
            &seeding.config,
            &seeding.envs(&[
                ("MOCK_CODEX_SEED_REPLY", "error"),
                ("MOCK_OUTPUT_GATE", &gate),
                ("MOCK_LOG_FILE", started.to_str().unwrap()),
            ]),
            &profiles,
        )
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut stdout = BufReader::new(run.stdout.take().unwrap());
    let mut first = String::new();
    stdout.read_line(&mut first).unwrap();
    // Codex marks its start, then waits at the gate, which is still shut.
    eventually("Codex to start its turn", || started.is_file());
    let log = std::fs::read_to_string(&started).unwrap();
    assert_eq!(log, "S\n", "Codex is past its pause");
    let told: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(told["type"], "codex-reindex", "{told}");
    assert_eq!(told["reindex"]["reason"], "helper_error", "{told}");
    assert_eq!(
        told["reindex"]["real_index_bytes"], seeding.index_bytes,
        "{told}"
    );

    std::fs::write(&gate, "").unwrap();
    let mut rest = String::new();
    stdout.read_to_string(&mut rest).unwrap();
    assert!(run.wait().unwrap().success());
    let last: Value = serde_json::from_str(rest.lines().last().unwrap()).unwrap();
    let result = &last["report"]["results"][0];
    assert_eq!(result["text"], "judged", "{result}");
    assert_eq!(result["codex_reindex"], told["reindex"]);
}

/// A person reading the text view is told on a line of its own, above the turn,
/// with each reason in words.
#[test]
fn the_text_views_say_codex_indexes_the_real_sessions() {
    for (tag, extra, reason, detail) in [
        (
            "error",
            &[("MOCK_CODEX_SEED_REPLY", "error")][..],
            "the helper Codex answered with an error",
            "the mock refuses thread/list",
        ),
        (
            "ended",
            &[("MOCK_CODEX_SEED_REPLY", "exit")],
            "the helper Codex ended before it answered",
            "the helper ended first",
        ),
        (
            "missed",
            &[
                ("MOCK_CODEX_SEED_REPLY", "silent"),
                ("MOCK_CODEX_SEED_DEADLINE_MS", "300"),
            ],
            "two helper Codexes missed their deadline",
            "within 300ms",
        ),
    ] {
        let seeding = Seeding::new(&format!("seed-text-{tag}"));
        let output = seeding
            .world
            .command_as(
                &granted_codex(true),
                &seeding.config,
                &seeding.envs(extra),
                &ProfileScratch::new(),
                "text",
            )
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        let first = text.lines().next().unwrap();
        assert!(
            first.starts_with("Codex is indexing the real sessions itself")
                && first.contains(&format!("{} bytes", seeding.index_bytes))
                && first.contains(reason)
                && first.contains(detail),
            "{tag}: {text}"
        );
        assert!(
            text.contains(&format!("  thread index: {first}\n")),
            "{tag}: {text}"
        );
    }
}

/// A helper's words cannot move the cursor of the terminal the text view or
/// the warnings are read on, nor break the view's one line. Both helpers
/// answer with them: the one that seeds and the one that repairs.
#[test]
fn neither_the_text_views_nor_the_warnings_draw_a_control_character_a_helper_answered() {
    let seeding = Seeding::new("seed-control");
    let output = seeding
        .world
        .command_as(
            &granted_codex(true),
            &seeding.config,
            &seeding.envs(&[
                ("MOCK_CODEX_HELPER_REPLY", "error"),
                // CSI as one C1 character, which JSON text leaves as it is.
                ("MOCK_CODEX_HELPER_ERROR", "refused\u{9b}2Jhere\nand there"),
            ]),
            &ProfileScratch::new(),
            "text",
        )
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    let first = text.lines().next().unwrap();
    assert!(
        first.starts_with("Codex is indexing the real sessions itself")
            && first.contains(r"refused 2Jhere\nand there"),
        "{text:?}"
    );
    assert!(
        text.contains(&format!("  thread index: {first}\n")),
        "{text:?}"
    );
    assert!(!text.contains('\u{9b}'), "{text:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    for warning in [
        "could not build the run overlay's Codex thread index",
        "could not record the granted run's Codex thread",
    ] {
        assert!(
            stderr
                .lines()
                .any(|line| line.contains(warning) && line.contains(r"refused 2Jhere\nand there")),
            "{warning}: {stderr:?}"
        );
    }
    assert!(!stderr.contains('\u{9b}'), "{stderr:?}");
}

/// The size told is the newest index's, by number and not by spelling, however
/// long that number is; a file of it that cannot be read adds nothing.
#[test]
fn the_size_told_is_what_can_be_read_of_the_newest_index() {
    for newest in ["state_10.sqlite", "state_99999999999999999999999.sqlite"] {
        let seeding = Seeding::new("seed-newest");
        let home = seeding.world.path("codex-home");
        std::fs::write(home.join(newest), "x".repeat(321)).unwrap();
        std::os::unix::fs::symlink("nowhere", home.join(format!("{newest}-wal"))).unwrap();
        let output = seeding.run(false, &[("MOCK_CODEX_SEED_REPLY", "error")]);
        let report = json(&output);
        let result = &report["results"][0];
        assert_eq!(result["status"], "ok", "{newest}: {report}");
        assert_eq!(
            result["codex_reindex"]["real_index_bytes"], 321,
            "{newest}: {report}"
        );
        let entries = overlay_snapshot(&seeding.snapshot)["entries"].clone();
        assert!(entries.get(newest).is_none(), "{newest}: {entries}");
    }
}

/// Write a launcher in front of the Codex double: a script that `interpreter`
/// runs, which does `prelude` and becomes the double.
fn codex_launcher(seeding: &Seeding, interpreter: &str, prelude: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let launcher = seeding.world.path("codex-launcher");
    let script = format!("#!{interpreter}\n{prelude}\nexec '{}' \"$@\"\n", mock());
    std::fs::write(&launcher, script).unwrap();
    std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();
    launcher
}

/// `oneharness` run on a [`codex_launcher`] that does `prelude`.
fn run_behind_a_launcher(
    seeding: &Seeding,
    prelude: &str,
    stream: bool,
    envs: &[(&str, &str)],
) -> Output {
    let launcher = codex_launcher(seeding, "/bin/sh", prelude);
    seeding
        .world
        .command(
            &granted_codex(stream),
            &seeding.config,
            &seeding.envs(envs),
            &ProfileScratch::new(),
        )
        // llmlint: ignore[e2e_not_mocked] The same `--bin` seam as the block above `mock()`, the last one given winning: the real built `oneharness` runs, and only Codex's process is the repository's mock harness behind a launcher; live/control/run_allowlist_live.py holds this configuration to the real Codex.
        .args(["--bin", &format!("codex={}", launcher.display())])
        .output()
        .unwrap()
}

/// A seed that cannot be built or carried over, though no helper failed: the
/// second attempt's directory cannot be made, or part of what the helper left
/// cannot be copied. Each is told like every other give-up, and the turn runs
/// on an index of its own, with nothing left of the seed's.
#[test]
fn a_seed_that_cannot_be_built_or_copied_is_told_and_the_turn_still_runs() {
    for (tag, helper_does, reply, asked) in [
        // The first helper leaves a file where the second one's home goes.
        ("template", "echo > \"$CODEX_HOME-2\"", "silent,ok", 1),
        // A directory under an index file's name cannot be copied as a file.
        ("copy", "mkdir \"$CODEX_HOME/state_5.sqlite-wal\"", "ok", 1),
    ] {
        let seeding = Seeding::new(&format!("seed-unusable-{tag}"));
        let prelude = format!("case \"$*\" in *app-server*) {helper_does} ;; esac");
        let mut envs = vec![("MOCK_CODEX_SEED_REPLY", reply)];
        if tag == "template" {
            // Long enough for the first helper to leave it on a loaded machine.
            envs.push(("MOCK_CODEX_SEED_DEADLINE_MS", "4000"));
        }
        let output = run_behind_a_launcher(&seeding, &prelude, true, &envs);
        let lines = lines(&output);
        let result = &lines.last().unwrap()["report"]["results"][0];
        assert_eq!(result["status"], "ok", "{tag}: {result}");
        assert_eq!(result["text"], "judged", "{tag}: {result}");
        let told = &result["codex_reindex"];
        assert_eq!(told["reason"], "seed_unusable", "{tag}: {told}");
        assert_eq!(told["real_index_bytes"], seeding.index_bytes, "{tag}");
        assert_eq!(lines[0]["type"], "codex-reindex", "{tag}: {lines:?}");
        assert_eq!(&lines[0]["reindex"], told, "{tag}");
        assert_eq!(seeding.seeds_asked_for(), asked, "{tag}");
        assert_eq!(seeding.index_built_in(), "codex-home", "{tag}");
        let entries = overlay_snapshot(&seeding.snapshot)["entries"].clone();
        assert!(entries.get("state_5.sqlite-wal").is_none(), "{entries}");
        assert!(seeding.world.overlays().is_empty(), "{tag}");
    }
}

/// A helper that answers once and hangs up its input has ended the exchange,
/// though its process lives on: the next request cannot be written, and the
/// seed is given up there and not at the deadline.
#[test]
fn a_helper_that_hangs_up_on_the_next_request_is_a_seed_given_up_at_once() {
    let seeding = Seeding::new("seed-hangup");
    let prelude = "case \"$*\" in *app-server*)\n\
         read -r _; exec 0</dev/null\n\
         echo '{\"jsonrpc\":\"2.0\",\"id\":0,\"result\":{}}'\n\
         exec sleep 90 ;;\n\
         esac";
    let started = std::time::Instant::now();
    let output = run_behind_a_launcher(&seeding, prelude, false, &[]);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(60),
        "waited {:?}",
        started.elapsed()
    );
    let report = json(&output);
    let result = &report["results"][0];
    assert_eq!(result["status"], "ok", "{report}");
    let told = &result["codex_reindex"];
    assert_eq!(told["reason"], "helper_ended", "{report}");
    let detail = told["detail"].as_str().unwrap();
    assert!(detail.contains("Broken pipe"), "{report}");
    assert_eq!(told["real_index_bytes"], seeding.index_bytes, "{report}");
}

/// A repairing helper that ends before it answers costs the run a warning and
/// nothing else, and is no reindex: that one is about the seed.
#[test]
fn a_repairing_helper_that_ends_early_leaves_the_run_whole() {
    let seeding = Seeding::new("repair-ended");
    // Only the repair's app-server is on the real home, which the overlay names
    // with its links resolved.
    let real_home = std::fs::canonicalize(seeding.world.path("codex-home")).unwrap();
    let prelude = format!(
        "case \"$CODEX_HOME $*\" in '{} '*app-server*) exit 3 ;; esac",
        real_home.display()
    );
    let output = run_behind_a_launcher(&seeding, &prelude, true, &[]);
    let lines = lines(&output);
    let result = &lines.last().unwrap()["report"]["results"][0];
    assert_eq!(result["status"], "ok", "{result}");
    assert_eq!(result["text"], "judged", "{result}");
    assert!(result.get("codex_reindex").is_none(), "{result}");
    assert_eq!(seeding.index_built_in(), "thread-index-seed");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("could not record the granted run's Codex thread"),
        "{stderr}"
    );
}

/// A real home that can no longer be listed when the seed is given up has no
/// size to tell, and the turn runs all the same.
#[test]
fn a_real_home_that_cannot_be_listed_is_told_as_no_bytes() {
    use std::os::unix::fs::PermissionsExt;
    let seeding = Seeding::new("seed-unlisted");
    let home = seeding.world.path("codex-home");
    let shut = format!(
        "case \"$*\" in *app-server*) chmod 300 '{}' ;; esac",
        home.display()
    );
    let output = run_behind_a_launcher(
        &seeding,
        &shut,
        false,
        &[("MOCK_CODEX_SEED_REPLY", "error")],
    );
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o755)).unwrap();
    let report = json(&output);
    let result = &report["results"][0];
    assert_eq!(result["status"], "ok", "{report}");
    let told = &result["codex_reindex"];
    assert_eq!(told["reason"], "helper_error", "{report}");
    assert_eq!(told["real_index_bytes"], 0, "{report}");
}

/// A helper that is a launcher can leave a child behind when it is given up.
/// The child is stopped before whatever Codex comes next, the second helper or
/// the turn, so the two never run side by side.
#[test]
fn what_a_failed_seeding_helper_started_is_stopped_before_the_next_codex() {
    for (tag, reply, next) in [
        ("retry", "silent,ok", "app-server"),
        ("turn", "error", "exec"),
    ] {
        let seeding = Seeding::new(&format!("seed-left-{tag}"));
        let left = seeding.world.s("left.pid");
        let seen = seeding.world.s("seen.log");
        // The first helper leaves a child; each Codex after it notes whether
        // that child still runs (a zombie does not).
        let prelude = format!(
            "if [ -f '{left}' ]; then\n\
               case \"$(ps -o stat= -p \"$(cat '{left}')\")\" in\n\
                 ''|Z*) echo \"$1 gone\" >> '{seen}' ;;\n\
                 *) echo \"$1 running\" >> '{seen}' ;;\n\
               esac\n\
             else\n\
               case \"$*\" in *app-server*)\n\
                 env -u MOCK_CODEX_APP_SERVER_LOG MOCK_SLEEP_MS=60000 '{}' left </dev/null >/dev/null 2>&1 &\n\
                 echo $! > '{left}' ;;\n\
               esac\n\
             fi",
            mock()
        );
        let output = run_behind_a_launcher(
            &seeding,
            &prelude,
            false,
            &[
                ("MOCK_CODEX_SEED_REPLY", reply),
                ("MOCK_CODEX_SEED_DEADLINE_MS", "4000"),
            ],
        );
        let report = json(&output);
        assert_eq!(report["results"][0]["status"], "ok", "{tag}: {report}");
        let seen = std::fs::read_to_string(&seen).unwrap();
        assert_eq!(seen.lines().next(), Some(&*format!("{next} gone")), "{tag}");
        assert!(!seen.contains("running"), "{tag}: {seen}");
    }
}

/// A chain that never reaches its Codex starts none, so nothing is told of one.
#[test]
fn a_chain_that_ends_before_its_codex_tells_of_no_reindex() {
    let seeding = Seeding::new("seed-chain");
    let mut args = granted_codex(true);
    args.splice(1..1, ["--harness", "claude-code"]);
    let output = seeding.world.oh(
        &args,
        &seeding.config,
        &[
            ("MOCK_CODEX_APP_SERVER_LOG", seeding.log.as_str()),
            ("MOCK_CODEX_SEED_REPLY", "error"),
        ],
    );
    assert_eq!(seeding.seeds_asked_for(), 1, "the chain's Codex was seeded");
    let lines = lines(&output);
    let report = &lines.last().unwrap()["report"];
    assert_eq!(report["fallback"]["ran"], "claude-code", "{report}");
    assert!(
        lines.iter().all(|line| line["type"] != "codex-reindex"),
        "{lines:?}"
    );
}

/// The wait for a seed answers to a cancelled run, long as it may be: a lone
/// turn, a controlled one before its app-server starts, and every prompt of a
/// batch.
#[test]
fn a_signal_ends_the_wait_for_a_seed_and_no_codex_turn_starts() {
    for (tag, how, units) in [
        ("rsa", &[][..], 1),
        ("rsd", &["--control", "--run-mode", "parallel"][..], 1),
        ("rse", &["--prompt", "judge another"][..], 2),
    ] {
        let seeding = Seeding::new(tag);
        let store = World::session_store(tag);
        let sessions = store.join("s").display().to_string();
        let mut args = granted_codex(false);
        args.extend_from_slice(how);
        if how.contains(&"--control") {
            args.extend(["--session", "granted", "--session-dir", &sessions]);
        }
        let argv = seeding.world.path("exec.log");
        let profiles = ProfileScratch::new();
        let run = seeding
            .world
            .command(
                &args,
                &seeding.config,
                &seeding.envs(&[
                    ("MOCK_CODEX_SEED_REPLY", "silent"),
                    ("MOCK_LOG_FILE", argv.to_str().unwrap()),
                ]),
                &profiles,
            )
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        eventually("the seed to be asked for", || {
            seeding.seeds_asked_for() == 1
        });
        let signalled = std::time::Instant::now();
        assert!(Command::new("kill")
            .args(["-TERM", &run.id().to_string()])
            .status()
            .unwrap()
            .success());
        let output = run.wait_with_output().unwrap();
        assert!(
            signalled.elapsed() < std::time::Duration::from_secs(60),
            "the signalled run kept waiting: {:?}",
            signalled.elapsed()
        );
        let report = json(&output);
        let results = report["results"].as_array().unwrap();
        assert_eq!(results.len(), units, "{tag}: {report}");
        for result in results {
            assert_eq!(result["status"], "cancelled", "{tag}: {result}");
            assert!(result.get("codex_reindex").is_none(), "{tag}: {result}");
        }
        let asked = std::fs::read_to_string(&seeding.log).unwrap();
        assert!(!asked.contains("turn/start"), "{tag}: {asked}");
        assert!(!argv.exists(), "a turn started after the signal");
        assert_eq!(seeding.seeds_asked_for(), 1, "a second helper was started");
        assert!(seeding.world.overlays().is_empty());
    }
}

/// A library run of one granted Codex turn on `codex`, watched by `sink`.
fn run_in_process(
    seeding: &Seeding,
    codex: &Path,
    extra: &[(&str, &str)],
    sink: &mut dyn oneharness_core::io::run::EventSink,
) -> oneharness_core::io::run::RunOutcome {
    use oneharness_core::io::run::RunRequest;
    run_request_in_process(seeding, codex, extra, RunRequest::default(), sink)
}

/// [`run_in_process`], for what `request` asks beyond that: its prompts when it
/// has any, streaming, and history.
fn run_request_in_process(
    seeding: &Seeding,
    codex: &Path,
    extra: &[(&str, &str)],
    request: oneharness_core::io::run::RunRequest,
    sink: &mut dyn oneharness_core::io::run::EventSink,
) -> oneharness_core::io::run::RunOutcome {
    use oneharness_core::io::run::{run, RunControls, RunRequest};
    static STATE_DIR: std::sync::Mutex<()> = std::sync::Mutex::new(());

    let world = &seeding.world;
    // Every binary this suite spawns names its own state directory, so only
    // the runs made here read the process's, one at a time.
    let _state_dir = STATE_DIR
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    std::env::set_var("XDG_STATE_HOME", world.path("state"));
    let profiles = ProfileScratch::new();
    let mut env = vec![
        profiles.as_str().to_string(),
        format!("CODEX_HOME={}", world.s("codex-home")),
    ];
    env.extend(
        seeding
            .envs(extra)
            .iter()
            .map(|(key, value)| format!("{key}={value}")),
    );
    run(
        &RunRequest {
            harness: vec!["codex".to_string()],
            prompt: if request.prompt.is_empty() {
                vec!["judge it".to_string()]
            } else {
                request.prompt
            },
            mode: Some(oneharness_core::domain::mode::PermissionMode::ReadOnly),
            config: vec![seeding.config.clone()],
            cwd: Some(world.path("project")),
            // llmlint: ignore[e2e_not_mocked] The same `--bin` seam as the block above `mock()`: the real engine runs in process and only Codex's process is the repository's mock harness; live/control/run_allowlist_live.py holds this configuration to the real Codex.
            bin: vec![format!("codex={}", codex.display())],
            env,
            ..request
        },
        RunControls {
            events: Some(sink),
            ..RunControls::default()
        },
    )
    .unwrap()
}

/// An embedder's sink hears of it on a buffered run too, before Codex starts,
/// and may end the run there rather than wait.
#[test]
fn a_library_sink_can_stop_the_run_before_codex_reindexes() {
    use oneharness_core::domain::events::ActionEvent;
    use oneharness_core::domain::report::CodexReindexStarted;
    use oneharness_core::io::run::{EventSink, SinkStep};

    struct StopAtReindex(Vec<CodexReindexStarted>);
    impl EventSink for StopAtReindex {
        fn event(&mut self, _harness_id: &str, _event: &ActionEvent) -> SinkStep {
            SinkStep::Continue
        }
        fn codex_reindex(&mut self, started: &CodexReindexStarted) -> SinkStep {
            self.0.push(started.clone());
            SinkStep::Stop
        }
    }

    let seeding = Seeding::new("seed-library");
    let turns = seeding.world.s("exec.log");
    let mut sink = StopAtReindex(Vec::new());
    let outcome = run_in_process(
        &seeding,
        Path::new(&mock()),
        &[
            ("MOCK_CODEX_SEED_REPLY", "error"),
            ("MOCK_LOG_FILE", &turns),
        ],
        &mut sink,
    );
    assert!(!outcome.streamed);
    assert_eq!(sink.0.len(), 1, "{:?}", sink.0);
    assert_eq!(sink.0[0].harness_id.to_string(), "codex");
    assert_eq!(sink.0[0].reindex.real_index_bytes, seeding.index_bytes);
    let result = &outcome.report.results[0];
    assert_eq!(result.status.as_str(), "cancelled");
    assert!(result.codex_reindex.is_none(), "no Codex was started");
    assert!(!Path::new(&turns).exists(), "Codex started after the stop");
}

/// What a [`Watcher`] was called with, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Heard {
    Opened,
    Reindex,
    Event,
}

/// A sink that notes every call and stops the run at the one numbered `stop_at`.
struct Watcher {
    heard: Vec<Heard>,
    stop_at: Option<usize>,
}

impl Watcher {
    fn hear(&mut self, what: Heard) -> oneharness_core::io::run::SinkStep {
        use oneharness_core::io::run::SinkStep;
        self.heard.push(what);
        if self.stop_at == Some(self.heard.len()) {
            SinkStep::Stop
        } else {
            SinkStep::Continue
        }
    }
}

impl oneharness_core::io::run::EventSink for Watcher {
    fn run_began(
        &mut self,
        _begun: &oneharness_core::io::run::RunBegun,
    ) -> oneharness_core::io::run::SinkStep {
        self.hear(Heard::Opened)
    }
    fn event(
        &mut self,
        _harness_id: &str,
        _event: &oneharness_core::domain::events::ActionEvent,
    ) -> oneharness_core::io::run::SinkStep {
        self.hear(Heard::Event)
    }
    fn codex_reindex(
        &mut self,
        _started: &oneharness_core::domain::report::CodexReindexStarted,
    ) -> oneharness_core::io::run::SinkStep {
        self.hear(Heard::Reindex)
    }
}

/// With history on, however the run is driven — streamed, buffered, or a batch
/// of two prompts — each opening comes before its announcement, and a caller
/// that stops the run at an opening hears of no reindex after it. A stop at a
/// later prompt also takes back what was told of an earlier one: none started.
#[test]
fn a_caller_that_stops_at_the_opening_hears_of_no_reindex() {
    use oneharness_core::io::run::RunRequest;
    use Heard::{Event, Opened, Reindex};
    let batch: &[&str] = &["judge it", "judge another"];
    for (how, prompts, stream, stop_at, heard) in [
        (
            "streamed",
            &[][..],
            true,
            None,
            &[Opened, Reindex, Event, Event][..],
        ),
        ("streamed", &[], true, Some(1), &[Opened]),
        ("buffered", &[], false, None, &[Opened, Reindex]),
        ("buffered", &[], false, Some(1), &[Opened]),
        (
            "batch",
            batch,
            false,
            None,
            &[Opened, Reindex, Opened, Reindex],
        ),
        ("batch", batch, false, Some(1), &[Opened, Opened]),
        ("batch", batch, false, Some(3), &[Opened, Reindex, Opened]),
        (
            "batch",
            batch,
            false,
            Some(4),
            &[Opened, Reindex, Opened, Reindex],
        ),
    ] {
        let case = format!("{how}, stopped at {stop_at:?}");
        let seeding = Seeding::new("seed-opening");
        let turns = seeding.world.s("exec.log");
        let mut sink = Watcher {
            heard: Vec::new(),
            stop_at,
        };
        let outcome = run_request_in_process(
            &seeding,
            Path::new(&mock()),
            &[
                ("MOCK_CODEX_SEED_REPLY", "error"),
                ("MOCK_LOG_FILE", &turns),
            ],
            RunRequest {
                prompt: prompts.iter().map(|p| (*p).to_string()).collect(),
                stream: Some(stream),
                history: Some(true),
                history_dir: Some(seeding.world.path("history")),
                ..RunRequest::default()
            },
            &mut sink,
        );
        assert_eq!(sink.heard, heard, "{case}");
        let results = &outcome.report.results;
        assert_eq!(results.len(), prompts.len().max(1), "{case}");
        for result in results {
            let ran = stop_at.is_none();
            let status = if ran { "ok" } else { "cancelled" };
            assert_eq!(result.status.as_str(), status, "{case}: {result:?}");
            assert_eq!(result.codex_reindex.is_some(), ran, "{case}: {result:?}");
        }
        assert_eq!(Path::new(&turns).exists(), stop_at.is_none(), "{case}");
    }
}

/// An embedder whose sink predates the announcement is not stopped by it.
#[test]
fn a_library_sink_that_ignores_the_announcement_gets_its_run() {
    struct EventsOnly;
    impl oneharness_core::io::run::EventSink for EventsOnly {
        fn event(
            &mut self,
            _harness_id: &str,
            _event: &oneharness_core::domain::events::ActionEvent,
        ) -> oneharness_core::io::run::SinkStep {
            oneharness_core::io::run::SinkStep::Continue
        }
    }
    let seeding = Seeding::new("seed-old-sink");
    let outcome = run_in_process(
        &seeding,
        Path::new(&mock()),
        &[("MOCK_CODEX_SEED_REPLY", "error")],
        &mut EventsOnly,
    );
    let result = &outcome.report.results[0];
    assert_eq!(result.status.as_str(), "ok", "{result:?}");
    assert!(result.codex_reindex.is_some(), "{result:?}");
}

/// A helper that cannot even be started is given up like one that ended. The
/// turn runs the same executable, so it is made startable in between: Codex is
/// a script whose interpreter is missing until the sink, which the engine
/// calls before the turn, puts it there.
#[test]
fn a_seeding_helper_that_cannot_be_started_is_told_and_the_turn_still_runs() {
    use oneharness_core::domain::events::ActionEvent;
    use oneharness_core::domain::report::{CodexReindexReason, CodexReindexStarted};
    use oneharness_core::io::run::{EventSink, SinkStep};

    struct RepairAtReindex {
        interpreter: PathBuf,
        told: Vec<CodexReindexStarted>,
    }
    impl EventSink for RepairAtReindex {
        fn event(&mut self, _harness_id: &str, _event: &ActionEvent) -> SinkStep {
            SinkStep::Continue
        }
        fn codex_reindex(&mut self, started: &CodexReindexStarted) -> SinkStep {
            self.told.push(started.clone());
            std::os::unix::fs::symlink("/bin/sh", &self.interpreter).unwrap();
            SinkStep::Continue
        }
    }

    let seeding = Seeding::new("seed-unstarted");
    let interpreter = seeding.world.path("sh");
    let launcher = codex_launcher(&seeding, &interpreter.display().to_string(), "");
    let mut sink = RepairAtReindex {
        interpreter,
        told: Vec::new(),
    };
    let outcome = run_in_process(&seeding, &launcher, &[], &mut sink);
    let result = &outcome.report.results[0];
    assert_eq!(result.status.as_str(), "ok", "{result:?}");
    assert_eq!(result.text.as_deref(), Some("judged"), "{result:?}");
    assert_eq!(seeding.seeds_asked_for(), 0, "a helper was started");
    assert_eq!(seeding.index_built_in(), "codex-home");
    assert_eq!(sink.told.len(), 1, "{:?}", sink.told);
    let told = &sink.told[0].reindex;
    assert_eq!(told.reason, CodexReindexReason::HelperEnded, "{told:?}");
    assert_eq!(told.real_index_bytes, seeding.index_bytes, "{told:?}");
    assert_eq!(result.codex_reindex.as_ref(), Some(told));
}

#[cfg(unix)]
#[test]
fn an_overlay_that_cannot_be_made_stops_the_run_before_anything_spawns() {
    // The state directory an overlay lives under is a file here, so no
    // overlay can be made: the run stops with a usage error naming why,
    // launches no harness, and leaves no partial overlay behind.
    let world = World::new("no-overlay-root");
    let state = world.path("state-is-a-file");
    std::fs::write(&state, "").unwrap();
    let tool = world.tool();
    // The shared model catalog's own probe of codex runs before an overlay
    // is opened; off here, so the one launch this journey watches for is the
    // turn's.
    let config = world.config(&format!(
        "allowed_tools = [\"Bash({tool})\"]\n[harness.codex]\nshared_model_catalog = false\n"
    ));
    let argv_file = world.path("argv");
    let state_s = state.display().to_string();
    let output = world.oh(
        &[
            "run",
            "--harness",
            "codex",
            "--mode",
            "read-only",
            "--prompt",
            "p",
        ],
        &config,
        &[
            ("XDG_STATE_HOME", state_s.as_str()),
            ("MOCK_ARGV_FILE", argv_file.to_str().unwrap()),
        ],
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr
            .contains("could not create the run overlay a run-level allowlist is applied through"),
        "{stderr}"
    );
    assert!(!argv_file.exists(), "a harness was spawned");
    assert!(output.stdout.is_empty());
    assert_eq!(
        std::fs::read_to_string(&state).unwrap(),
        "",
        "the state file was written"
    );
    assert!(world.overlays().is_empty());
}

/// Run a granted Codex read-only turn over `world` and assert it stopped
/// before anything spawned, with stderr naming the overlay and `says`, and
/// left no overlay behind.
fn assert_overlay_refused(world: &World, says: &str) {
    let tool = world.tool();
    let config = world.config(&format!(
        "allowed_tools = [\"Bash({tool})\"]\n[harness.codex]\nshared_model_catalog = false\n"
    ));
    let argv_file = world.path("argv");
    let output = world.oh(
        &[
            "run",
            "--harness",
            "codex",
            "--mode",
            "read-only",
            "--prompt",
            "p",
        ],
        &config,
        &[("MOCK_ARGV_FILE", argv_file.to_str().unwrap())],
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr
            .contains("could not create the run overlay a run-level allowlist is applied through")
            && stderr.contains(says),
        "{stderr}"
    );
    assert!(!argv_file.exists(), "a harness was spawned");
    assert!(output.stdout.is_empty());
    assert!(world.overlays().is_empty(), "{:?}", world.overlays());
}

#[cfg(unix)]
#[test]
fn a_user_rules_directory_the_overlay_cannot_carry_whole_stops_the_run() {
    // The overlay's `rules/` carries every one of the user's own rule files
    // beside the run's allows. An overlay missing one would lose its
    // `forbidden` rules while gaining the run's allows — so when the real
    // home's `rules/` exists but cannot be read, or holds a file under the
    // run's own rules file name, the run stops before anything spawns.
    use std::os::unix::fs::PermissionsExt;
    let world = World::new("colliding-rules");
    let user_run_rules = world.path("codex-home/rules/oneharness-run.rules");
    std::fs::write(
        &user_run_rules,
        "prefix_rule(pattern=[\"rm\"], decision=\"forbidden\")\n",
    )
    .unwrap();
    assert_overlay_refused(&world, "has the name of the run's rules file");
    assert_eq!(
        std::fs::read_to_string(&user_run_rules).unwrap(),
        "prefix_rule(pattern=[\"rm\"], decision=\"forbidden\")\n",
        "the user's rule file was changed"
    );

    let world = World::new("unreadable-rules");
    let rules = world.path("codex-home/rules");
    std::fs::set_permissions(&rules, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Skipped where permissions do not bind, as for root.
    if std::fs::read_dir(&rules).is_err() {
        assert_overlay_refused(&world, "Permission denied");
    }
    std::fs::set_permissions(&rules, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn every_spelling_of_a_codex_store_override_withholds_the_grant() {
    let world = World::new("codex-store-spellings");
    let tool = world.tool();
    for args in [
        r#"["--config=cli_auth_credentials_store=auto"]"#,
        r#"["-ccli_auth_credentials_store=keyring"]"#,
        r#"["--config", "cli_auth_credentials_store = \"keyring\""]"#,
        r#"["-c", "cli_auth_credentials_store='auto'"]"#,
    ] {
        let toml = format!("allowed_tools = [\"Bash({tool})\"]\n[harness.codex]\nargs = {args}\n");
        let run = spawn(&world, "codex", "read-only", &toml, &[]);
        let message = run.report["results"][0]["diagnostics"][0]["message"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        assert!(message.contains("OS keyring"), "{args}: {message}");
        assert!(
            run.report["results"][0].get("overlay_env").is_none(),
            "{args}"
        );
    }
    assert!(world.overlays().is_empty());
}

// llmlint: ignore-block[e2e_not_mocked] This drives the real oneharness credential and grant orchestration; only the paid Codex subprocess is doubled, as in the module's grant journeys and live/control/run_allowlist_live.py.
#[test]
fn a_codex_api_key_grant_links_the_prepared_identity_into_its_overlay() {
    let world = World::new("api-key-grant");
    let caller_before = tree(&world.path("codex-home"));
    let tool = world.tool();
    let config = world.config(&format!("allowed_tools = [\"Bash({tool})\"]\n"));
    let snapshot = world.path("snapshot.jsonl");
    let login = world.path("login.jsonl");
    let output = world.oh(
        &["run", "--harness", "codex", "--mode", "read-only", "--prompt", "judge it"],
        &config,
        &[
            ("OPENAI_API_KEY", "sk-granted"), ("CODEX_API_KEY", ""),
            ("MOCK_CODEX_REQUIRE_LOGIN", "sk-granted"),
            ("MOCK_CODEX_LOGIN_LOG", login.to_str().unwrap()),
            ("MOCK_HOME_SNAPSHOT", snapshot.to_str().unwrap()),
            ("MOCK_STDOUT", "{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"granted ready\"}}\n"),
        ],
    );
    let report = json(&output);
    assert!(output.status.success(), "{report} {output:?}");
    assert_eq!(report["results"][0]["text"], "granted ready");
    let login: Value = serde_json::from_str(
        std::fs::read_to_string(login)
            .unwrap()
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    let identity = Path::new(login["home"].as_str().unwrap())
        .canonicalize()
        .unwrap();
    let snap = overlay_snapshot(&snapshot);
    assert_eq!(
        snap["entries"]["auth.json"]["link"],
        identity.join("auth.json").display().to_string()
    );
    assert_eq!(tree(&world.path("codex-home")), caller_before);
    assert!(world.overlays().is_empty());
}
// llmlint: ignore-end[e2e_not_mocked]
