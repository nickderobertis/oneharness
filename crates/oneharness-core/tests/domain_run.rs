//! The library caller keeps full events while consumers opt into shape.
use oneharness_core::domain::{config::FileConfig, events::ActionEvent, shape};
use oneharness_core::io::{
    confidentiality::Domain,
    run::{self, EventSink, RunBegun, RunControls, RunRequest, SinkStep},
    scratch::ScratchDir,
};
use std::path::Path;

/// Native Windows, where a sealed Claude Code turn is refused before spawn
/// (Claude Code has no sandbox there): the library's sealed runs are Codex
/// turns there, its stand-in logging in and answering as Codex does.
const NATIVE_WINDOWS: bool = cfg!(windows);

const HARNESS: &str = if NATIVE_WINDOWS {
    "codex"
} else {
    "claude-code"
};

/// Codex's stand-in: its login, then an `exec --json` turn carrying the same
/// canaries as [`CLAUDE_STAND_IN`]'s (a tool, its input and output, a reply
/// and a stderr line), its prompt read from stdin.
const CODEX_STAND_IN: &str = r#"if [ "$1" = "login" ]; then key=$(cat); printf '{"auth_mode":"apikey","OPENAI_API_KEY":"%s"}' "$key" > "$CODEX_HOME/auth.json"; exit 0; fi
if [ -n "$OH_DOMAIN_SPAWN_MARKER" ]; then : > "$OH_DOMAIN_SPAWN_MARKER"; fi
cat > /dev/null
printf '%s\n' '{"type":"thread.started","thread_id":"01a2467f-f632-79e3-abab-f0cd57d24a7c"}'
printf '%s\n' '{"type":"turn.started"}'
printf '%s\n' '{"type":"item.started","item":{"id":"item_0","type":"command_execution","command":"tool-canary input-canary","aggregated_output":"","exit_code":null,"status":"in_progress"}}'
printf '%s\n' '{"type":"item.completed","item":{"id":"item_0","type":"command_execution","command":"tool-canary input-canary","aggregated_output":"output-canary","exit_code":0,"status":"completed"}}'
printf '%s\n' '{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"reply-canary"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"cached_input_tokens":0,"output_tokens":1,"reasoning_output_tokens":0}}'
printf '%s\n' 'stderr-canary' >&2"#;

/// Claude Code's stand-in: a sealed run starts only on a verified
/// credential, so it answers the `initialize` request before it takes the
/// prompt, and the sealed run's `--version` probe as a release new enough for
/// the sandbox, which no turn's marker records.
const CLAUDE_STAND_IN: &str = r#"if [ "$1" = "--version" ]; then echo "2.1.314 (Claude Code)"; exit 0; fi
if [ -n "$OH_DOMAIN_SPAWN_MARKER" ]; then : > "$OH_DOMAIN_SPAWN_MARKER"; fi
IFS= read -r request
id=$(printf '%s' "$request" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
printf '%s\n' "{\"type\":\"control_response\",\"response\":{\"request_id\":\"$id\",\"subtype\":\"success\",\"response\":{\"account\":{\"apiKeySource\":\"ANTHROPIC_API_KEY\",\"apiProvider\":\"firstParty\",\"tokenSource\":\"none\"}}}}"
IFS= read -r prompt
printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"tool-id","name":"tool-canary","input":{"value":"input-canary"}}]}}'
printf '%s\n' '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tool-id","content":"output-canary"}]}}'
printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"reply-canary"}]}}'
printf '%s\n' '{"type":"result","subtype":"success","result":"reply-canary"}'
printf '%s\n' 'stderr-canary' >&2"#;

/// A local stand-in for the provider's prompt-less key check answering every
/// request 200, for as long as the test process lives: a sealed Codex run's
/// login is checked there before its turn.
fn key_check_always_200() -> String {
    use std::io::{Read, Write};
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

struct Sink {
    events: Vec<ActionEvent>,
}
impl EventSink for Sink {
    fn event(&mut self, _: &str, event: &ActionEvent) -> SinkStep {
        let shaped = shape::event(event);
        assert_eq!(shaped.kind, event.kind);
        assert_eq!(shaped.index, event.index);
        assert_eq!(shaped.status, event.status);
        assert_eq!(shaped.duration_ms, event.duration_ms);
        assert_eq!(shaped.started_at, event.started_at);
        assert_eq!(shaped.finished_at, event.finished_at);
        assert!(shaped.chars.is_some());
        if event.is_tool_activity() {
            assert!(shaped.category.is_some());
        }
        self.events.push(event.clone());
        assert!(!serde_json::to_string(&shape::event(event))
            .unwrap()
            .contains("canary"));
        SinkStep::Continue
    }
}
#[test]
fn library_full_content_and_inherited_live_ledger() {
    if std::env::var_os("OH_DOMAIN_LIBRARY_CHILD").is_some() {
        child_journey();
        return;
    }
    // Under `/tmp` on Unix: Claude Code's sandbox binds a unix socket under
    // the live area's `tmp`, and macOS's own temp directory is too deep for it.
    let short = if cfg!(unix) {
        std::path::PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    };
    let scratch = ScratchDir::under(&short, "domain-library").unwrap();
    let root = scratch.join("private");
    let script = scratch.join("harness");
    let script = sh_fixture(
        &script,
        if NATIVE_WINDOWS {
            CODEX_STAND_IN
        } else {
            CLAUDE_STAND_IN
        },
    );
    let config = format!("domain = 'hidden'\nharnesses = ['{HARNESS}:cleared']\nhistory = true\n[domains.hidden]\nroot = {:?}\nkey = {{file = {:?}}}\nbilling = 'api-key'\n[harness.{HARNESS}.variant.cleared]\nbilling = 'api-key'\ncleared_domains = ['hidden']\n",root.to_string_lossy(),root.join("key").to_string_lossy());
    let key_check = key_check_always_200();
    let config_path = scratch.join("oneharness.toml");
    std::fs::write(&config_path, &config).unwrap();
    let parsed: FileConfig = toml::from_str(&config).unwrap();
    let domain = Domain::from_config(&parsed).unwrap().unwrap();
    domain.init().unwrap();
    let live = domain.open_live("inherited").unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args([
        "--exact",
        std::thread::current().name().unwrap(),
        "--nocapture",
    ]);
    for (key, _) in std::env::vars() {
        if key.starts_with("ONEHARNESS_") {
            child.env_remove(key);
        }
    }
    child
        .envs(live.child_env())
        .env("OH_DOMAIN_LIBRARY_CHILD", "1")
        .env("ANTHROPIC_API_KEY", "synthetic-key")
        .env("OPENAI_API_KEY", "synthetic-key")
        .env("ONEHARNESS_CODEX_KEY_CHECK_URL", &key_check)
        .env("OH_DOMAIN_LIBRARY_CONFIG", &config_path)
        .env("OH_DOMAIN_LIBRARY_BIN", &script)
        // A sealed run works only from inside the area it inherits.
        .current_dir(live.work_dir());
    let output = child.output().unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(live.path().exists());
    assert_eq!(live.history_ids().unwrap().len(), 2);
    let inherited_key = live.child_env()[1].0.clone();
    live.close().unwrap();
    for mode in [
        "owned",
        "invalid",
        "archive-failure",
        "event-failure",
        "close-failure",
        "ledger-failure",
    ] {
        // Root bypasses this permission fault; geteuid has no safety preconditions.
        #[cfg(unix)]
        if mode == "close-failure" && unsafe { libc::geteuid() } == 0 {
            continue;
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child.args([
            "--exact",
            std::thread::current().name().unwrap(),
            "--nocapture",
        ]);
        for (key, _) in std::env::vars() {
            if key.starts_with("ONEHARNESS_") {
                child.env_remove(key);
            }
        }
        child
            .env_remove(&inherited_key)
            .env("ONEHARNESS_DOMAIN", "hidden")
            .env("OH_DOMAIN_LIBRARY_CHILD", mode)
            .env("ANTHROPIC_API_KEY", "synthetic-key")
            .env("OPENAI_API_KEY", "synthetic-key")
            .env("ONEHARNESS_CODEX_KEY_CHECK_URL", &key_check)
            .env("OH_DOMAIN_LIBRARY_CONFIG", &config_path)
            .env("OH_DOMAIN_LIBRARY_BIN", &script)
            .env("OH_DOMAIN_LIBRARY_INHERITED_KEY", &inherited_key)
            .current_dir(&*scratch)
            .env("OH_DOMAIN_SPAWN_MARKER", scratch.join("spawned"));
        if mode == "invalid" {
            child.env(&inherited_key, scratch.join("outside-canary"));
            std::fs::create_dir(scratch.join("outside-canary")).unwrap();
        }
        let output = child.output().unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            std::fs::read_dir(domain.root().join("live"))
                .unwrap()
                .count(),
            0
        );
    }
}
/// Write an executable fixture at `path` that runs `body` as POSIX `sh`, and
/// return the path to run it by: on Unix `path` itself, a `#!/bin/sh` script
/// only its owner runs; on Windows, which runs no shebang, `<path>.cmd`, an
/// npm-shaped command shim that runs `<path>.sh` with Git for Windows' `sh`
/// (the shape oneharness spawns directly when an argument is multi-line).
fn sh_fixture(path: &Path, body: &str) -> std::path::PathBuf {
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    #[cfg(windows)]
    {
        let program_files =
            std::env::var_os("ProgramFiles").unwrap_or_else(|| "C:\\Program Files".into());
        let sh = Path::new(&program_files).join("Git\\bin\\sh.exe");
        assert!(sh.is_file(), "{} is missing", sh.display());
        std::fs::write(
            path.with_file_name(format!("{name}.sh")),
            format!("export MSYS_NO_PATHCONV=1\n{body}\n"),
        )
        .unwrap();
        let shim = path.with_file_name(format!("{name}.cmd"));
        std::fs::write(
            &shim,
            format!(
                "@ECHO off\r\nSETLOCAL\r\nSET dp0=%~dp0\r\nSET \"_prog={}\"\r\n\
                 \"%_prog%\" \"%dp0%\\{name}.sh\" %*\r\n",
                sh.display()
            ),
        )
        .unwrap();
        shim
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = name;
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
        path.to_path_buf()
    }
}

/// Make the live area under `live` impossible to remove (`block`) or
/// removable again, so closing it fails once its contents are gone: on Unix
/// by making `live` read-only (mode `500`, then `700`); on Windows, where an
/// owner keeps the right to delete what a parent's mode cannot take, by an
/// entry denying everyone `DELETE` on each area and `FILE_DELETE_CHILD` on
/// `live`, removed again to unblock.
fn block_area_removal(live: &Path, block: bool) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if block { 0o500 } else { 0o700 };
        std::fs::set_permissions(live, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    #[cfg(windows)]
    {
        let icacls = |path: &Path, right: &str| {
            let mut command = std::process::Command::new("icacls");
            command.arg(path);
            if block {
                command.args(["/deny", &format!("*S-1-1-0:({right})")]);
            } else {
                command.args(["/remove:d", "*S-1-1-0"]);
            }
            let output = command.output().unwrap();
            assert!(output.status.success(), "{output:?}");
        };
        for area in std::fs::read_dir(live).unwrap() {
            icacls(&area.unwrap().path(), "DE");
        }
        icacls(live, "DC");
    }
}

fn child_journey() {
    let path = std::env::var("OH_DOMAIN_LIBRARY_CONFIG").unwrap();
    let config: FileConfig = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let domain = Domain::from_config(&config).unwrap().unwrap();
    if std::env::var("OH_DOMAIN_LIBRARY_CHILD").unwrap() == "ledger-failure" {
        let live = domain.open_live("ledger-failure").unwrap();
        for (name, value) in live.child_env() {
            std::env::set_var(name, value);
        }
        std::fs::create_dir(live.path().join("history-ids")).unwrap();
        let marker = domain.root().parent().unwrap().join("spawned");
        std::fs::remove_file(&marker).ok();
        let request = RunRequest {
            config: vec![path.into()],
            prompt: vec!["ledger-prompt-canary".into()],
            cwd: Some(live.work_dir()),
            stream: Some(true),
            bin: vec![format!(
                "{HARNESS}={}",
                std::env::var("OH_DOMAIN_LIBRARY_BIN").unwrap()
            )],
            history_dir: Some(domain.root().parent().unwrap().join("shared")),
            ..Default::default()
        };
        let error = match run::run(&request, RunControls::default()) {
            Ok(_) => panic!("ledger failure was ignored"),
            Err(error) => error,
        };
        let text = format!("{error:?} {error}");
        assert!(!text.contains("canary"));
        // The run was inside its area: what refused it was the ledger.
        assert!(!text.contains("outside its live area"), "{text}");
        assert!(
            !marker.exists(),
            "a harness received the prompt after ledger failure"
        );
        assert_eq!(
            std::fs::read_dir(domain.root().join("live"))
                .unwrap()
                .count(),
            1
        );
        live.close().unwrap();
        return;
    }
    if std::env::var("OH_DOMAIN_LIBRARY_CHILD").unwrap() != "1" {
        let request = RunRequest {
            config: vec![path.clone().into()],
            prompt: vec!["prompt-canary".into()],
            stream: Some(true),
            events: true,
            bin: vec![format!(
                "{HARNESS}={}",
                std::env::var("OH_DOMAIN_LIBRARY_BIN").unwrap()
            )],
            history_dir: Some(domain.root().parent().unwrap().join("shared")),
            ..Default::default()
        };
        if std::env::var("OH_DOMAIN_LIBRARY_CHILD").unwrap() == "invalid" {
            let error = match run::run(&request, RunControls::default()) {
                Err(error) => error,
                Ok(_) => panic!("outside-domain inherited area was accepted"),
            };
            assert!(!format!("{error:?} {error}").contains("canary"));
            std::env::remove_var(std::env::var("OH_DOMAIN_LIBRARY_INHERITED_KEY").unwrap());
        }
        let mode = std::env::var("OH_DOMAIN_LIBRARY_CHILD").unwrap();
        if matches!(mode.as_str(), "owned" | "invalid") {
            // A run that opens an area of its own cannot be working inside
            // it, so it is refused before anything spawns, and the area it
            // opened is removed behind the refusal.
            let marker = std::env::var("OH_DOMAIN_SPAWN_MARKER").unwrap();
            std::fs::remove_file(&marker).ok();
            let mut sink = Sink { events: vec![] };
            let error = match run::run(
                &request,
                RunControls {
                    events: Some(&mut sink),
                    ..Default::default()
                },
            ) {
                Err(error) => error,
                Ok(_) => panic!("a run in an area of its own was not refused"),
            };
            let text = format!("{error:?} {error}");
            assert!(
                text.contains("sealed run refused: its working directory is outside its live area"),
                "{text}"
            );
            assert!(!text.contains("canary"), "{text}");
            assert!(sink.events.is_empty());
            assert!(!Path::new(&marker).exists(), "a refused run spawned");
            assert_eq!(
                std::fs::read_dir(domain.root().join("live"))
                    .unwrap()
                    .count(),
                0
            );
            return;
        }
        // Every other mode runs from inside an area this process opens and
        // the run inherits, as `domain exec` would hand it one.
        let live = domain.open_live(&mode).unwrap();
        for (name, value) in live.child_env() {
            std::env::set_var(name, value);
        }
        let request = RunRequest {
            cwd: Some(live.work_dir()),
            ..request
        };
        struct OwnedSink<'a> {
            domain: &'a Domain,
            observed: bool,
            remove_key: bool,
            block_events: bool,
            block_close: bool,
            id: Option<oneharness_core::domain::history::HistoryId>,
        }
        impl EventSink for OwnedSink<'_> {
            fn run_began(&mut self, begun: &RunBegun) -> SinkStep {
                if self.block_events {
                    let file = begun
                        .history_dir
                        .as_path()
                        .join(begun.history_project.as_str())
                        .join(format!("{}.jsonl", begun.history_session));
                    std::fs::remove_file(&file).unwrap();
                    std::fs::create_dir(&file).unwrap();
                }
                assert_eq!(
                    std::fs::read_dir(self.domain.root().join("live"))
                        .unwrap()
                        .count(),
                    1
                );
                self.observed = true;
                self.id = Some(begun.history_id);
                SinkStep::Continue
            }
            fn event(&mut self, _: &str, _: &ActionEvent) -> SinkStep {
                if self.block_close {
                    block_area_removal(&self.domain.root().join("live"), true);
                    self.block_close = false;
                }
                if self.remove_key {
                    std::fs::rename(
                        self.domain.root().join("key"),
                        self.domain.root().join("held-key"),
                    )
                    .unwrap();
                    self.remove_key = false;
                }
                SinkStep::Continue
            }
        }
        let archival_failure =
            std::env::var("OH_DOMAIN_LIBRARY_CHILD").unwrap() == "archive-failure";
        let event_failure = std::env::var("OH_DOMAIN_LIBRARY_CHILD").unwrap() == "event-failure";
        let mut sink = OwnedSink {
            domain: &domain,
            observed: false,
            remove_key: archival_failure,
            block_events: event_failure,
            block_close: std::env::var("OH_DOMAIN_LIBRARY_CHILD").unwrap() == "close-failure",
            id: None,
        };
        let outcome = run::run(
            &request,
            RunControls {
                events: Some(&mut sink),
                ..Default::default()
            },
        );
        assert!(sink.observed);
        if std::env::var("OH_DOMAIN_LIBRARY_CHILD").unwrap() == "close-failure" {
            // The run leaves the area it inherited to its opener, whose close
            // is the one that fails, after the run archived its history.
            assert_eq!(outcome.unwrap().exit_code, 0);
            let error = live.close().unwrap_err();
            assert!(!format!("{error:?} {error}").contains("canary"));
            let reference = format!("hidden:history/{}", sink.id.unwrap())
                .parse()
                .unwrap();
            let archived = domain
                .store()
                .unwrap()
                .get(&reference, "cleanup-test")
                .unwrap();
            assert!(String::from_utf8(archived).unwrap().contains("run-outcome"));
            let parent = domain.root().join("live");
            block_area_removal(&parent, false);
            let area = std::fs::read_dir(&parent)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            let ids = domain.live_at(&area).unwrap().history_ids();
            // close removed contents before the parent denied removal of the area itself.
            assert!(ids.unwrap().is_empty());
            std::fs::remove_dir(&area).unwrap();
            return;
        }
        if archival_failure {
            std::fs::rename(domain.root().join("held-key"), domain.root().join("key")).unwrap();
            assert!(outcome.is_err());
        } else if event_failure {
            assert!(outcome.is_err());
        } else {
            assert_eq!(outcome.unwrap().exit_code, 0);
        }
        // The run left its inherited area in place, and its opener removes it.
        assert!(live.path().exists());
        live.close().unwrap();
        assert_eq!(
            std::fs::read_dir(domain.root().join("live"))
                .unwrap()
                .count(),
            0
        );
        return;
    }
    let live = domain.inherited_live().unwrap().unwrap();
    let mut previous = None;
    for _ in 0..2 {
        let mut sink = Sink { events: vec![] };
        let request = RunRequest {
            config: vec![path.clone().into()],
            prompt: vec!["prompt-canary".into()],
            stream: Some(true),
            events: true,
            bin: vec![format!(
                "{HARNESS}={}",
                std::env::var("OH_DOMAIN_LIBRARY_BIN").unwrap()
            )],
            history_dir: Some(live.path().join("shared")),
            output_dir: Some(live.path().join("public-output")),
            ..Default::default()
        };
        let outcome = run::run(
            &request,
            RunControls {
                events: Some(&mut sink),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!live.path().join("public-output").exists());
        let shared =
            std::fs::read_to_string(outcome.report.history_file.as_ref().unwrap()).unwrap();
        assert!(!shared.contains("canary"));
        assert!(
            shared
                .lines()
                .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                .any(|line| line["type"] == "run"),
            "sealed shared history lacks closing run record"
        );
        let full = serde_json::to_string(&outcome.report).unwrap();
        assert!(full.contains("reply-canary"), "{full}");
        assert!(full.contains("stderr-canary"));
        assert!(full.contains("tool-canary"));
        assert!(full.contains("input-canary"));
        assert!(full.contains("output-canary"));
        let mut result_wire = serde_json::to_value(&outcome.report.results[0]).unwrap();
        assert!(
            serde_json::from_value::<oneharness_core::domain::report::RunResult>(
                result_wire.clone()
            )
            .is_ok()
        );
        result_wire["domain"] = serde_json::json!("invalid/domain");
        assert!(
            serde_json::from_value::<oneharness_core::domain::report::RunResult>(result_wire)
                .is_err()
        );
        assert!(!serde_json::to_string(&shape::report(&outcome.report))
            .unwrap()
            .contains("canary"));
        assert!(sink
            .events
            .iter()
            .any(|e| serde_json::to_string(e).unwrap().contains("reply-canary")));
        let ids = live.history_ids().unwrap();
        assert_eq!(ids.len(), if previous.is_some() { 2 } else { 1 });
        previous = ids.last().cloned();
        assert!(Path::new(live.path()).exists());
    }
}

#[test]
fn infallible_sealed_opening_still_mints_an_id_and_keeps_the_failure() {
    // `begin_harness_run` cannot return an error, so a sealed opening that
    // fails must stay visible through `check_error`: the caller gets an id to
    // carry on with, and the writer stays failed until a new one is opened.
    use oneharness_core::io::history::HistoryWriter;
    let scratch = ScratchDir::new("domain-history-infallible").unwrap();
    let root = scratch.join("root-canary");
    let config: FileConfig = toml::from_str(&format!(
        "domain = 'hidden'\n[domains.hidden]\nroot = {:?}\nkey = {{file = {:?}}}\n",
        root.to_string_lossy(),
        root.join("key").to_string_lossy()
    ))
    .unwrap();
    let domain = Domain::from_config(&config).unwrap().unwrap();
    domain.init().unwrap();
    let live = domain.open_live("turn").unwrap();
    let shared = scratch.join("shared");
    let writer = HistoryWriter::open_domain(&shared, &domain, live.clone()).unwrap();
    assert!(writer.check_error().is_ok());
    std::fs::remove_dir(root.join("history")).unwrap();
    std::fs::write(root.join("history"), "blocked").unwrap();
    let harness = "opencode".parse().unwrap();
    let first = writer.begin_harness_run(&harness, "prompt-canary");
    assert!(writer.check_error().is_err());
    std::fs::remove_file(root.join("history")).unwrap();
    // The store is writable again, and the failure is still the writer's.
    let second = writer.begin_harness_run(&harness, "prompt-canary");
    assert_ne!(first, second);
    assert!(writer.check_error().is_err());
    for id in [first, second] {
        let reference = format!("hidden:history/{id}").parse().unwrap();
        assert!(domain.store().unwrap().get(&reference, "test").is_err());
    }
    fn holds(dir: &Path, needle: &str) -> bool {
        std::fs::read_dir(dir).unwrap().any(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                holds(&path, needle)
            } else {
                String::from_utf8_lossy(&std::fs::read(&path).unwrap()).contains(needle)
            }
        })
    }
    assert!(!shared.exists() || !holds(&shared, "prompt-canary"));
    let recovered = HistoryWriter::open_domain(&shared, &domain, live.clone()).unwrap();
    let id = recovered.begin_harness_run(&harness, "prompt-canary");
    assert!(recovered.check_error().is_ok());
    let reference = format!("hidden:history/{id}").parse().unwrap();
    assert!(
        String::from_utf8(domain.store().unwrap().get(&reference, "test").unwrap())
            .unwrap()
            .contains("prompt-canary")
    );
    live.close().unwrap();
}

#[test]
fn sealed_history_opening_refuses_unwritable_store_and_recovers() {
    use oneharness_core::io::history::HistoryWriter;
    let scratch = ScratchDir::new("domain-history-failure").unwrap();
    let root = scratch.join("root-canary");
    let config: FileConfig = toml::from_str(&format!(
        "domain = 'hidden'\n[domains.hidden]\nroot = {:?}\nkey = {{file = {:?}}}\n",
        root.to_string_lossy(),
        root.join("key").to_string_lossy()
    ))
    .unwrap();
    let domain = Domain::from_config(&config).unwrap().unwrap();
    domain.init().unwrap();
    let live = domain.open_live("turn").unwrap();
    let writer =
        HistoryWriter::open_domain(&scratch.join("shared"), &domain, live.clone()).unwrap();
    std::fs::remove_dir(root.join("history")).unwrap();
    std::fs::write(root.join("history"), "blocked").unwrap();
    let error = writer
        .try_begin_harness_run(&"opencode".parse().unwrap(), "prompt-canary")
        .unwrap_err();
    assert!(!error.to_string().contains("canary"));
    assert!(writer.check_error().is_err());
    std::fs::remove_file(root.join("history")).unwrap();
    assert!(writer
        .try_begin_harness_run(&"opencode".parse().unwrap(), "prompt-canary")
        .is_err());
    let recovered =
        HistoryWriter::open_domain(&scratch.join("shared"), &domain, live.clone()).unwrap();
    let id = recovered
        .try_begin_harness_run(&"opencode".parse().unwrap(), "prompt-canary")
        .unwrap();
    assert!(recovered.check_error().is_ok());
    let reference = format!("hidden:history/{id}").parse().unwrap();
    assert!(String::from_utf8(
        domain
            .store()
            .unwrap()
            .get(&reference, "recovered-reader")
            .unwrap()
    )
    .unwrap()
    .contains("prompt-canary"));
    live.close().unwrap();
}

#[test]
fn keyring_provider_contract_in_isolated_process() {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "keyring_provider_child"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
#[ignore = "provider override is isolated by keyring_provider_contract_in_isolated_process"]
fn keyring_provider_child() {
    use keyring::credential::{Credential, CredentialApi, CredentialBuilderApi};
    struct Builder;
    impl CredentialBuilderApi for Builder {
        fn build(
            &self,
            _: Option<&str>,
            _: &str,
            account: &str,
        ) -> keyring::Result<Box<Credential>> {
            let mock = keyring::mock::MockCredential::default();
            match account {
                "existing" | "valid" => mock.set_secret(&[9; 32])?,
                "malformed" => mock.set_secret(&[9; 3])?,
                "refused" => {
                    mock.set_error(keyring::Error::Invalid("provider".into(), "refused".into()))
                }
                _ => (),
            }
            Ok(Box::new(mock))
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }
    keyring::set_default_credential_builder(Box::new(Builder));
    let scratch = ScratchDir::new("domain-keyring-provider").unwrap();
    for account in [
        "new",
        "existing",
        "valid",
        "malformed",
        "refused",
        "missing",
    ] {
        let config: FileConfig = toml::from_str(&format!(
            "[domains.hidden]\nroot = {:?}\nkey = {{ keyring = {{ service = 'synthetic-domain-test', account = '{account}' }} }}",
            scratch.join(account).to_string_lossy())).unwrap();
        let domain = Domain::new("hidden".into(), config.domains["hidden"].clone()).unwrap();
        if account == "new" {
            domain.init().unwrap();
        } else if account == "existing" || account == "refused" {
            assert!(domain.init().is_err());
            assert!(!domain.root().exists());
        } else if account == "valid" {
            let store = domain.store().unwrap();
            let reference = store.put("history", "id", b"keyring-content").unwrap();
            assert_eq!(
                domain
                    .store()
                    .unwrap()
                    .get(&reference, "keyring-reader")
                    .unwrap(),
                b"keyring-content"
            );
        } else {
            assert!(domain.store().is_err());
        }
    }
}

/// A domain's declared `key` decides which key store it resolves to: the
/// keyring store for `{ keyring = { service, account } }`, the key-file store
/// for `{ file }` and `{ file_from }`. In its own process, because the keyring
/// crate's provider is process-global.
#[test]
fn key_store_resolution_follows_the_declared_key_in_isolated_process() {
    let scratch = ScratchDir::new("domain-key-store").unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args(["--ignored", "--exact", "key_store_resolution_child"]);
    // The real loader reads the environment too: none of the host's
    // `ONEHARNESS_*` settings may reshape (or switch off) what it loads here.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("ONEHARNESS_") {
            child.env_remove(name);
        }
    }
    let output = child
        .env("SYNTHETIC_KEY_STORE_SCRATCH", &*scratch)
        .env(
            "SYNTHETIC_DOMAIN_KEY_FILE",
            scratch.join("from-variable.key"),
        )
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
#[ignore = "provider override is isolated by key_store_resolution_follows_the_declared_key_in_isolated_process"]
fn key_store_resolution_child() {
    use keyring::credential::{Credential, CredentialApi, CredentialBuilderApi};
    use oneharness_core::io::confidentiality::DomainKey;
    use std::sync::Mutex;

    // Unless a caller swaps the provider, the keyring store is this platform's
    // credential service (Windows' Credential Manager is pinned beside the
    // store, where a non-unix target compiles).
    let native = keyring::default::default_credential_builder();
    #[cfg(target_os = "linux")]
    assert!(native
        .as_any()
        .is::<keyring::secret_service::SsCredentialBuilder>());
    #[cfg(target_os = "macos")]
    assert!(native.as_any().is::<keyring::macos::MacCredentialBuilder>());
    drop(native);

    /// Every `(service, account)` the keyring store was asked for.
    static ASKED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    const KEYRING_KEY: [u8; 32] = [9; 32];
    struct Recorder;
    impl CredentialBuilderApi for Recorder {
        fn build(
            &self,
            _: Option<&str>,
            service: &str,
            account: &str,
        ) -> keyring::Result<Box<Credential>> {
            ASKED
                .lock()
                .unwrap()
                .push((service.to_string(), account.to_string()));
            let mock = keyring::mock::MockCredential::default();
            mock.set_secret(&KEYRING_KEY)?;
            Ok(Box::new(mock))
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }
    keyring::set_default_credential_builder(Box::new(Recorder));

    let scratch =
        std::path::PathBuf::from(std::env::var_os("SYNTHETIC_KEY_STORE_SCRATCH").unwrap());
    let declared_key = scratch.join("declared.key");
    let variable_key =
        std::path::PathBuf::from(std::env::var_os("SYNTHETIC_DOMAIN_KEY_FILE").unwrap());
    let config = scratch.join("oneharness.toml");
    std::fs::write(
        &config,
        format!(
            "[domains.in-keyring]\nroot = '{root}/in-keyring'\n\
             key = {{ keyring = {{ service = 'synthetic-key-service', account = 'synthetic-key-account' }} }}\n\
             [domains.in-file]\nroot = '{root}/in-file'\nkey = {{ file = '{file}' }}\n\
             [domains.in-variable]\nroot = '{root}/in-variable'\n\
             key = {{ file_from = 'SYNTHETIC_DOMAIN_KEY_FILE' }}\n",
            root = scratch.display(),
            file = declared_key.display(),
        ),
    )
    .unwrap();
    let loaded = oneharness_core::io::config::load(&[config], false, &scratch).unwrap();
    let domain =
        |name: &str| Domain::new(name.to_string(), loaded.config.domains[name].clone()).unwrap();
    // What a store sealed reads back under `key`, and under no other.
    let opens_with = |domain: &Domain, key: [u8; 32]| {
        let reference = domain
            .store()
            .unwrap()
            .put("history", "id", b"key-store-content")
            .unwrap();
        let read = |key| {
            domain
                .store_with(DomainKey::from_bytes(key))
                .unwrap()
                .get(&reference, "key-store-reader")
        };
        let mut other = key;
        other[0] ^= 1;
        assert!(read(other).is_err());
        assert_eq!(read(key).unwrap(), b"key-store-content");
    };

    // The keyring declaration: the key is the one the credential service holds
    // under exactly the declared service and account, and no key file exists.
    let keyring = domain("in-keyring");
    keyring.init().unwrap_err(); // an entry already there is never overwritten
    opens_with(&keyring, KEYRING_KEY);
    let asked = std::mem::take(&mut *ASKED.lock().unwrap());
    assert!(!asked.is_empty());
    for pair in asked {
        assert_eq!(
            pair,
            (
                "synthetic-key-service".to_string(),
                "synthetic-key-account".to_string()
            )
        );
    }
    assert!(!declared_key.exists() && !variable_key.exists());

    // The two key-file declarations: `init` writes the key at the declared path
    // (literal, or the one the variable holds), owner-only, the store opens
    // with that file's bytes, and the credential service is never consulted.
    for (name, key_file) in [("in-file", &declared_key), ("in-variable", &variable_key)] {
        let domain = domain(name);
        domain.init().unwrap();
        let key: [u8; 32] = std::fs::read(key_file).unwrap().try_into().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(key_file).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_ne!(key, KEYRING_KEY);
        opens_with(&domain, key);
    }
    assert_eq!(*ASKED.lock().unwrap(), Vec::new());
}

#[test]
fn event_wire_fields_match_schema_and_shape_counts_unicode() {
    use oneharness_core::domain::events::ToolCategory;
    use serde_json::{json, Value};
    let schema = serde_json::to_value(schemars::schema_for!(ActionEvent)).unwrap();
    for (name, category) in [
        ("bash", ToolCategory::Shell),
        ("read_file", ToolCategory::Read),
        ("apply_patch", ToolCategory::Edit),
        ("grep", ToolCategory::Search),
        ("webfetch", ToolCategory::Web),
        ("spawn_agent", ToolCategory::Agent),
        ("custom", ToolCategory::Other),
    ] {
        let mut value = json!({
            "kind":"tool_call", "index":7, "name":name, "input":{"text":"é"},
            "output":"🦀", "tool_call_id":"id", "started_at":null,
            "finished_at":null, "duration_ms":null, "status":null,
            "category":category, "chars":null, "timing_source":null
        });
        let mut event: ActionEvent = serde_json::from_value(value.clone()).unwrap();
        event.chars = Some(99);
        // Populate optional fields to reconcile the complete serializer field set.
        event.timing_source = Some(oneharness_core::domain::events::TimingSource::StdoutObserved);
        let serialized = serde_json::to_value(&event).unwrap();
        let actual: std::collections::BTreeSet<_> =
            serialized.as_object().unwrap().keys().collect();
        let expected: std::collections::BTreeSet<_> =
            schema["properties"].as_object().unwrap().keys().collect();
        assert_eq!(actual, expected);
        value["category"] = Value::Null;
        let event: ActionEvent = serde_json::from_value(value).unwrap();
        let shaped = shape::event(&event);
        assert_eq!(shaped.category, Some(category));
        let expected_chars =
            name.chars().count() + json!({"text":"é"}).to_string().chars().count() + 1;
        assert_eq!(shaped.chars, Some(expected_chars as u64));
        assert_eq!(shape::event(&shaped), shaped);
        let wire = serde_json::to_value(shaped).unwrap();
        for content in ["name", "input", "output", "tool_call_id"] {
            assert!(wire.get(content).is_none());
        }
    }
}

#[test]
fn opening_wire_fields_match_schema_and_sealed_prompt_omission() {
    use oneharness_core::domain::history::HistoryRunStarted;
    use serde_json::json;
    let schema = serde_json::to_value(schemars::schema_for!(HistoryRunStarted)).unwrap();
    let full: HistoryRunStarted = serde_json::from_value(json!({
        "schema_version":oneharness_core::domain::history::FIRST_RUN_STARTED_SCHEMA_VERSION, "history_id":uuid::Uuid::now_v7().to_string(),
        "harness_id":"opencode", "prompt":"opening-content",
        "started":"2026-12-08T00:00:00Z"
    }))
    .unwrap();
    let mut sealed = full.clone();
    sealed.domain = Some("hidden".into());
    sealed.schema_version = oneharness_core::domain::history::RunStartedSchemaVersion::Domain;
    let full_wire = serde_json::to_value(full).unwrap();
    let sealed_wire = serde_json::to_value(sealed).unwrap();
    assert!(full_wire.get("domain").is_none());
    assert_eq!(full_wire["prompt"], "opening-content");
    assert!(sealed_wire.get("prompt").is_none());
    let actual: std::collections::BTreeSet<_> = full_wire
        .as_object()
        .unwrap()
        .keys()
        .chain(sealed_wire.as_object().unwrap().keys())
        .collect();
    let expected: std::collections::BTreeSet<_> =
        schema["properties"].as_object().unwrap().keys().collect();
    assert_eq!(actual, expected);
}

#[test]
fn billing_prepare_validates_selectors_clearance_and_live_ownership() {
    use oneharness_core::domain::{billing::prepare, config::parse};
    let scratch = ScratchDir::new("prepare-boundary").unwrap();
    // Every registered harness but the one whose credential this crate
    // verifies, read from the registry so a new one is refused by default.
    let unverified: Vec<&str> = oneharness_core::domain::harness::all()
        .iter()
        .map(|spec| spec.id)
        .filter(|id| !oneharness_core::io::billing::CREDENTIAL_VERIFIED_HARNESSES.contains(id))
        .collect();
    assert_eq!(
        unverified,
        ["codex", "opencode", "goose", "qwen", "crush", "copilot", "cursor"]
    );
    let config = format!(
        "domain = 'hidden'\n[domains.hidden]\nroot = {:?}\nkey = {{file = {:?}}}\nbilling = 'subscription'\n[harness.claude-code.variant.cleared]\nbilling = 'subscription'\ncleared_domains = ['hidden']\n[harness.claude-code.variant.uncleared]\nbilling = 'subscription'\n{}",
        scratch.join("hidden").to_string_lossy(), scratch.join("key").to_string_lossy(), unverified.iter().map(|id| format!("[harness.{id}.variant.cleared]\nbilling = 'subscription'\ncleared_domains = ['hidden']\n")).collect::<String>());
    let domain = Domain::from_config(&parse(&config).unwrap())
        .unwrap()
        .unwrap();
    let live = domain.open_live("turn").unwrap();
    for selector in [
        "claude-code",
        ":cleared",
        "claude-code:",
        "claude/code:cleared",
        "claude-code:missing",
        "claude-code:uncleared",
    ] {
        assert!(
            prepare(&domain, selector, &live, false).is_err(),
            "{selector}"
        );
    }
    // The config spells each root as its Debug form, whose separators
    // Windows doubles (`C:\\x\\hidden`), so the root is swapped in that form.
    let other_config = config.replace(
        &format!("{:?}", scratch.join("hidden").to_string_lossy()),
        &format!("{:?}", scratch.join("other").to_string_lossy()),
    );
    assert_ne!(
        other_config, config,
        "the other domain must have its own root"
    );
    let other = Domain::from_config(&parse(&other_config).unwrap())
        .unwrap()
        .unwrap();
    let foreign = other.open_live("turn").unwrap();
    assert!(prepare(&domain, "claude-code:cleared", &foreign, false).is_err());
    assert!(prepare(&domain, "claude-code:cleared", &live, false).is_ok());
    // A cleared variant of a harness with no credential verifier is refused
    // whichever way it would be launched, and leaves no directory behind.
    let before = std::fs::read_dir(live.path()).unwrap().count();
    for id in &unverified {
        for interactive in [false, true] {
            assert!(
                prepare(&domain, &format!("{id}:cleared"), &live, interactive).is_err(),
                "{id}"
            );
        }
    }
    assert_eq!(std::fs::read_dir(live.path()).unwrap().count(), before);
    foreign.close().unwrap();
    live.close().unwrap();
}
