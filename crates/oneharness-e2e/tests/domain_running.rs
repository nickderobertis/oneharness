// llmlint: ignore-file[e2e_not_mocked] Every journey here asserts the history CLI reading a sealed session while it is still running, which needs a turn held open on demand: the paid, authenticated Claude Code and Codex CLIs cannot run in the deterministic gate, so only that harness subprocess is replaced, at the variant `bin` / `--bin` seam, while the built `oneharness`, the domain store, its encryption and every file are real; on Windows a POSIX-shell stand-in plays Codex's login and `exec --json` stream, as the real CLI is proved by `just skill-isolation`.
//! Library runs stay active while the real CLI decrypts their growing history.

use oneharness_core::domain::{config::FileConfig, events::ActionEvent};
use oneharness_core::io::{
    confidentiality::Domain,
    run::{self, EventSink, RunBegun, RunControls, RunRequest, SinkStep},
    scratch::ScratchDir,
};
use std::path::Path;

/// Native Windows, where a sealed Claude Code turn is refused before spawn
/// (Claude Code has no sandbox there): the running sessions are sealed Codex
/// turns there.
const NATIVE_WINDOWS: bool = cfg!(windows);

/// Codex's stand-in: its login, then an `exec --json` turn whose command's
/// output is the canary, its prompt read from stdin, then held running until
/// the journey cancels it.
const CODEX_STAND_IN: &str = r#"if [ "$1" = "login" ]; then key=$(cat); printf '{"auth_mode":"apikey","OPENAI_API_KEY":"%s"}' "$key" > "$CODEX_HOME/auth.json"; exit 0; fi
cat > /dev/null
printf '%s\n' '{"type":"thread.started","thread_id":"01a2467f-f632-79e3-abab-f0cd57d24a7c"}'
printf '%s\n' '{"type":"turn.started"}'
printf '%s\n' '{"type":"item.started","item":{"id":"item_0","type":"command_execution","command":"cat notes","aggregated_output":"","exit_code":null,"status":"in_progress"}}'
printf '%s\n' '{"type":"item.completed","item":{"id":"item_0","type":"command_execution","command":"cat notes","aggregated_output":"running-event-canary","exit_code":0,"status":"completed"}}'
sleep 60"#;

/// The harness the running sessions are turns of.
const HARNESS: &str = if NATIVE_WINDOWS {
    "codex"
} else {
    "claude-code"
};

/// A local stand-in for a provider's prompt-less key check answering every
/// request 200, for as long as the test process lives.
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

#[test]
fn history_cli_reads_a_running_session_in_a_shared_live_area() {
    let profile = std::env::current_exe().unwrap();
    let profile = profile.parent().unwrap().parent().unwrap();
    running_history_cli_journey(
        &profile.join(format!("oneharness{}", std::env::consts::EXE_SUFFIX)),
        &profile.join(format!(
            "oneharness-mock-harness{}",
            std::env::consts::EXE_SUFFIX
        )),
        std::thread::current().name().unwrap(),
    );
}

fn running_history_cli_journey(cli: &Path, mock: &Path, test_name: &str) {
    if let Ok(config_path) = std::env::var("OH_DOMAIN_RUNNING_CONFIG") {
        concurrent_runs(&config_path, cli, mock);
        return;
    }
    let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), "dr-hist").unwrap();
    let root = scratch.join("private");
    let config_path = scratch.join("oneharness.toml");
    let config = format!(
        "domain = 'hidden'\nharnesses = ['{HARNESS}:cleared']\nhistory = true\n[domains.hidden]\nroot = {:?}\nkey = {{file = {:?}}}\nbilling = 'api-key'\n[harness.{HARNESS}.variant.cleared]\nbilling = 'api-key'\ncleared_domains = ['hidden']\n",
        root.to_string_lossy(), root.join("key").to_string_lossy()
    );
    std::fs::write(&config_path, &config).unwrap();
    let config: FileConfig = toml::from_str(&config).unwrap();
    let domain = Domain::from_config(&config).unwrap().unwrap();
    domain.init().unwrap();
    let live = domain.open_live("concurrent").unwrap();
    // Codex's stand-in: the mock harness answers a Codex turn only after its
    // hold, so a script answers this one and then stays running.
    let codex = oneharness_e2e::sh_fixture(&scratch.join("codex"), CODEX_STAND_IN);
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("ONEHARNESS_") {
            child.env_remove(key);
        }
    }
    let output = child
        .args(["--exact", test_name, "--nocapture"])
        .envs(live.child_env())
        .env("OH_DOMAIN_RUNNING_CONFIG", &config_path)
        .env("OH_DOMAIN_RUNNING_CODEX", &codex)
        .env("ANTHROPIC_API_KEY", "synthetic-key")
        .env("OPENAI_API_KEY", "synthetic-key")
        .env("ONEHARNESS_CODEX_KEY_CHECK_URL", key_check_always_200())
        .env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION)
        // A sealed run works only from inside the area it inherits.
        .current_dir(live.work_dir())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(live.path().exists());
    let ids = live.history_ids().unwrap();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    assert!(domain
        .store()
        .unwrap()
        .audit()
        .unwrap()
        .iter()
        .any(|entry| entry.reader == "oneharness history show"));
    live.close().unwrap();
}

fn concurrent_runs(config_path: &str, cli: &Path, mock: &Path) {
    use oneharness_core::io::cancel::CancelToken;
    use std::sync::mpsc;
    use std::time::Duration;

    struct Started {
        id: Option<String>,
        ready: mpsc::Sender<String>,
    }
    impl EventSink for Started {
        fn run_began(&mut self, begun: &RunBegun) -> SinkStep {
            self.id = Some(begun.history_id.to_string());
            SinkStep::Continue
        }
        fn event(&mut self, _: &str, event: &ActionEvent) -> SinkStep {
            if event
                .output
                .as_deref()
                .is_some_and(|text| text.contains("running-event-canary"))
            {
                if let Some(id) = self.id.take() {
                    self.ready.send(id).unwrap();
                }
            }
            SinkStep::Continue
        }
    }
    struct CancelOnDrop(CancelToken);
    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            self.0.cancel();
        }
    }
    let config: FileConfig =
        toml::from_str(&std::fs::read_to_string(config_path).unwrap()).unwrap();
    let domain = Domain::from_config(&config).unwrap().unwrap();
    let live = domain.inherited_live().unwrap().unwrap();
    let cancel = CancelToken::new();
    // Claude Code's stream, since only a verified credential may run sealed:
    // a tool call whose output is the canary. Codex's is its stand-in's own.
    let transcript = concat!(
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"running-tool\",\"name\":\"Read\",\"input\":{}}]}}\n",
        "{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"running-tool\",\"content\":\"running-event-canary\"}]}}"
    );
    let harness = if NATIVE_WINDOWS {
        std::path::PathBuf::from(std::env::var_os("OH_DOMAIN_RUNNING_CODEX").unwrap())
    } else {
        mock.to_path_buf()
    };
    std::thread::scope(|scope| {
        let _guard = CancelOnDrop(cancel.clone());
        let mut handles = Vec::new();
        let mut ids = Vec::new();
        for _ in 0..2 {
            let (ready, observed) = mpsc::channel();
            let request = RunRequest {
                config: vec![config_path.into()],
                prompt: vec!["running-prompt-canary".into()],
                stream: Some(true),
                events: true,
                timeout: Some(10),
                bin: vec![format!("{HARNESS}={}", harness.display())],
                history_dir: Some(live.path().join("shared")),
                env: [
                    // Claude Code's verified `initialize` account; Codex's
                    // login is checked at the key check instead.
                    (!NATIVE_WINDOWS).then(|| {
                        r#"MOCK_BILLING_ACCOUNT={"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#.to_string()
                    }),
                    Some(format!("MOCK_STDOUT={transcript}")),
                    // Held open after its answer until the journey cancels it.
                    Some("MOCK_SLEEP_MS=60000".into()),
                    // Cancelled mid-sleep, it never flushes a coverage profile;
                    // keep the truncated file out of the coverage merge.
                    Some(format!(
                        "LLVM_PROFILE_FILE={}",
                        live.path().join("killed-mock-%p.profraw").display()
                    )),
                ]
                .into_iter()
                .flatten()
                .collect(),
                ..Default::default()
            };
            let token = cancel.clone();
            handles.push(scope.spawn(move || {
                let mut sink = Started { id: None, ready };
                run::run(
                    &request,
                    RunControls {
                        events: Some(&mut sink),
                        cancel: token,
                        ..Default::default()
                    },
                )
                .unwrap()
            }));
            // The sink is notified after history appends the encrypted event.
            ids.push(observed.recv_timeout(Duration::from_secs(5)).unwrap());
        }
        assert_ne!(ids[0], ids[1]);
        let ledger = live.history_ids().unwrap();
        assert_eq!(ledger.len(), 2);
        for id in &ids {
            assert_eq!(ledger.iter().filter(|entry| *entry == id).count(), 1);
        }
        assert!(handles.iter().all(|handle| !handle.is_finished()));
        let output = std::process::Command::new(cli)
            .args([
                "history",
                "show",
                "--domain",
                "hidden",
                &ids[0],
                "--config",
                config_path,
            ])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let full = String::from_utf8(output.stdout).unwrap();
        assert!(full.contains("running-event-canary"), "{full}");
        assert!(full.contains("running-prompt-canary"), "{full}");
        let lines: Vec<serde_json::Value> = full
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert!(lines.iter().any(|line| line["type"] == "event"));
        assert!(!lines.iter().any(|line| line["type"] == "run"));
        let snapshot = live.path().join("reindex-snapshot");
        let sessions = snapshot.join("domain-hidden");
        std::fs::create_dir_all(&sessions).unwrap();
        let mut copied = 0;
        for entry in std::fs::read_dir(live.path().join("shared/domain-hidden")).unwrap() {
            let entry = entry.unwrap();
            if entry.path().extension().is_some_and(|ext| ext == "jsonl") {
                std::fs::copy(entry.path(), sessions.join(entry.file_name())).unwrap();
                copied += 1;
            }
        }
        assert_eq!(copied, 2);
        let reindexed = std::process::Command::new(cli)
            .args(["history", "reindex", "--no-config", "--history-dir"])
            .arg(&snapshot)
            .output()
            .unwrap();
        assert!(reindexed.status.success(), "{reindexed:?}");
        fn event_domains(path: &Path) -> usize {
            let mut events = 0;
            for entry in std::fs::read_dir(path).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    events += event_domains(&path);
                } else if path.extension().is_some_and(|ext| ext == "ndjson") {
                    for line in std::fs::read_to_string(&path).unwrap().lines() {
                        let entry: serde_json::Value = serde_json::from_str(line).unwrap();
                        if entry["kind"] == "event" {
                            assert_eq!(entry["domain"], "hidden", "{entry}");
                            events += 1;
                        }
                        assert_ne!(entry["kind"], "run", "running session unexpectedly closed");
                    }
                }
            }
            events
        }
        assert!(event_domains(&snapshot.join(".index.d")) >= 2);
        assert!(handles.iter().all(|handle| !handle.is_finished()));
        cancel.cancel();
        for handle in handles {
            let outcome = handle.join().unwrap();
            assert_eq!(
                outcome.report.results[0].status,
                oneharness_core::domain::report::Status::Cancelled
            );
        }
        for id in &ids {
            let reference = format!("hidden:history/{id}").parse().unwrap();
            let bytes = domain
                .store()
                .unwrap()
                .get(&reference, "completed-journey")
                .unwrap();
            let text = String::from_utf8(bytes).unwrap();
            let outcomes = text
                .lines()
                .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                .filter(|line| line["type"] == "run-outcome")
                .count();
            assert_eq!(outcomes, 1, "each history id gets only its own run outcome");
        }
        assert_eq!(live.history_ids().unwrap(), ledger);
        assert!(live.path().exists());
    });
}
