//! The library caller keeps full events while consumers opt into shape.
#![cfg(unix)]
use oneharness_core::domain::{config::FileConfig, events::ActionEvent, shape};
use oneharness_core::io::{
    confidentiality::Domain,
    run::{self, EventSink, RunBegun, RunControls, RunRequest, SinkStep},
    scratch::ScratchDir,
};
use std::path::Path;

struct Sink<'a> {
    events: Vec<ActionEvent>,
    domain: &'a Domain,
    previous: Option<String>,
}
impl EventSink for Sink<'_> {
    fn run_began(&mut self, _: &RunBegun) -> SinkStep {
        if let Some(previous) = &self.previous {
            let reference = format!("hidden:history/{previous}").parse().unwrap();
            let full = self
                .domain
                .store()
                .unwrap()
                .get(&reference, "concurrent-library-reader")
                .unwrap();
            assert!(String::from_utf8(full).unwrap().contains("reply-canary"));
        }
        SinkStep::Continue
    }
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
    use std::os::unix::fs::PermissionsExt;
    let scratch = ScratchDir::new("domain-library").unwrap();
    let root = scratch.join("private");
    let script = scratch.join("harness");
    std::fs::write(&script, "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"text\",\"part\":{\"type\":\"text\",\"text\":\"reply-canary\"}}'\nprintf '%s\\n' 'stderr-canary' >&2\n").unwrap();
    let mut script_text = std::fs::read_to_string(&script).unwrap().replacen("#!/bin/sh\n", "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"step_start\",\"part\":{\"type\":\"step-start\"}}'\n", 1);
    script_text.push_str("printf '%s\\n' '{\"type\":\"tool_use\",\"part\":{\"id\":\"tool-id\",\"type\":\"tool\",\"tool\":\"tool-canary\",\"state\":{\"status\":\"running\",\"input\":{\"value\":\"input-canary\"},\"time\":{\"start\":1}}}}'\n");
    script_text.push_str("printf '%s\\n' '{\"type\":\"tool_use\",\"part\":{\"id\":\"tool-id\",\"type\":\"tool\",\"tool\":\"tool-canary\",\"state\":{\"status\":\"completed\",\"time\":{\"start\":1,\"end\":2},\"input\":{\"value\":\"input-canary\"},\"output\":\"output-canary\"}}}'\n");
    script_text.push_str("printf '%s\\n' '{\"type\":\"step_finish\",\"part\":{\"type\":\"step-finish\",\"reason\":\"stop\",\"tokens\":{\"input\":1,\"output\":1}}}'\n");
    std::fs::write(&script, script_text).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let config = format!("domain = 'hidden'\nharnesses = ['opencode:cleared']\nhistory = true\n[domains.hidden]\nroot = {:?}\nkey = {{file = {:?}}}\nbilling = 'subscription'\n[harness.opencode.variant.cleared]\nbilling = 'subscription'\ncleared_domains = ['hidden']\n",root.to_string_lossy(),root.join("key").to_string_lossy());
    let config_path = scratch.join("oneharness.toml");
    std::fs::write(&config_path, &config).unwrap();
    let parsed: FileConfig = toml::from_str(&config).unwrap();
    let domain = Domain::from_config(&parsed).unwrap().unwrap();
    domain.init().unwrap();
    let live = domain.open_live("inherited").unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args([
        "--exact",
        "library_full_content_and_inherited_live_ledger",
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
        .env("OH_DOMAIN_LIBRARY_CONFIG", &config_path)
        .env("OH_DOMAIN_LIBRARY_BIN", &script)
        .current_dir(&*scratch);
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
    for mode in ["owned", "invalid"] {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child.args([
            "--exact",
            "library_full_content_and_inherited_live_ledger",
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
            .env("OH_DOMAIN_LIBRARY_CONFIG", &config_path)
            .env("OH_DOMAIN_LIBRARY_BIN", &script)
            .env("OH_DOMAIN_LIBRARY_INHERITED_KEY", &inherited_key)
            .current_dir(&*scratch);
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
fn child_journey() {
    let path = std::env::var("OH_DOMAIN_LIBRARY_CONFIG").unwrap();
    let config: FileConfig = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let domain = Domain::from_config(&config).unwrap().unwrap();
    if std::env::var("OH_DOMAIN_LIBRARY_CHILD").unwrap() != "1" {
        let request = RunRequest {
            config: vec![path.clone().into()],
            prompt: vec!["prompt-canary".into()],
            stream: Some(true),
            events: true,
            bin: vec![format!(
                "opencode={}",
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
        struct OwnedSink<'a> {
            domain: &'a Domain,
            observed: bool,
        }
        impl EventSink for OwnedSink<'_> {
            fn run_began(&mut self, _: &RunBegun) -> SinkStep {
                assert_eq!(
                    std::fs::read_dir(self.domain.root().join("live"))
                        .unwrap()
                        .count(),
                    1
                );
                self.observed = true;
                SinkStep::Continue
            }
            fn event(&mut self, _: &str, _: &ActionEvent) -> SinkStep {
                SinkStep::Continue
            }
        }
        let mut sink = OwnedSink {
            domain: &domain,
            observed: false,
        };
        let outcome = run::run(
            &request,
            RunControls {
                events: Some(&mut sink),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(sink.observed);
        assert_eq!(outcome.exit_code, 0);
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
        let mut sink = Sink {
            events: vec![],
            domain: &domain,
            previous: previous.clone(),
        };
        let request = RunRequest {
            config: vec![path.clone().into()],
            prompt: vec!["prompt-canary".into()],
            stream: Some(true),
            events: true,
            bin: vec![format!(
                "opencode={}",
                std::env::var("OH_DOMAIN_LIBRARY_BIN").unwrap()
            )],
            history_dir: Some(live.path().join("shared")),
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
    let store = domain.store().unwrap();
    let writer = HistoryWriter::open_domain(&scratch.join("shared"), "hidden")
        .unwrap()
        .with_domain(store, "hidden".into(), live.clone());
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
    let recovered = HistoryWriter::open_domain(&scratch.join("shared"), "hidden")
        .unwrap()
        .with_domain(domain.store().unwrap(), "hidden".into(), live.clone());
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
