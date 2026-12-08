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
    let mut script_text = std::fs::read_to_string(&script).unwrap();
    script_text.push_str("printf '%s\\n' '{\"type\":\"tool_use\",\"part\":{\"id\":\"tool-id\",\"type\":\"tool\",\"tool\":\"tool-canary\",\"state\":{\"status\":\"completed\",\"input\":{\"value\":\"input-canary\"},\"output\":\"output-canary\"}}}'\n");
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
    live.close().unwrap();
}
fn child_journey() {
    let path = std::env::var("OH_DOMAIN_LIBRARY_CONFIG").unwrap();
    let config: FileConfig = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let domain = Domain::from_config(&config).unwrap().unwrap();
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
