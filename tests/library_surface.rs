//! The library face of every verb that is not `run`: what a Rust consumer gets
//! **without** spawning the `oneharness` binary and parsing its stdout.
//!
//! Each test drives one engine entry point in this process, the way a consumer
//! would — a real config file on disk, real PATH resolution, real probes — and
//! asserts the value it returns is the whole of what the CLI verb prints. That
//! is the parity claim: `oneagentgraph`'s `Command::new(oneharness_bin)` for
//! provider health has a typed replacement, and so does every other query verb.
//!
//! The capability manifest names these entry points, and
//! `scripts/check-capability-surface.sh` holds this file to it: a capability
//! whose `rust` path is not exercised by a `// capability: <method>` marker here
//! fails the gate, so the manifest cannot claim a Rust surface this file does
//! not actually call.
//!
//! Hermeticity is the same rule the rest of the suite follows: every request
//! sets `no_config` or names an explicit `config` file, so the developer's own
//! `oneharness.toml` and `ONEHARNESS_*` overrides can never reshape an
//! assertion.

use std::path::PathBuf;

use oneharness_core::domain::{config, report};
use oneharness_core::errors::OneharnessError;
use oneharness_core::io::detect::{self, DetectRequest};
use oneharness_core::io::init::{self, InitRequest};
use oneharness_core::io::registry::{self, ListRequest};
use oneharness_core::io::scratch::ScratchDir;
use oneharness_core::io::sync::{self, SyncMode, SyncRequest, SyncStatus};
use oneharness_core::io::usage::{self, UsageRequest};

#[path = "common/library_fixture.rs"]
mod fixture;

/// A private directory for one test's files, cleared on the way in so a rerun
/// starts clean and removed when the test ends.
fn scratch(tag: &str) -> ScratchDir {
    ScratchDir::new(&format!("library-surface-{tag}")).unwrap()
}

/// Make this test process hermetic for the calls that DO read configuration.
///
/// `no_config` is not available to them — the whole point is to exercise the
/// layering — so the two things that would otherwise leak in are neutralized
/// once, for the whole binary: the user layer is pinned to a planted empty file
/// (as `ONEHARNESS_CONFIG` does for the CLI suite), and every ambient
/// `ONEHARNESS_*` override is removed. A host that runs its agents through
/// oneharness carries several of those, and a leaked `ONEHARNESS_HARNESSES`
/// silently reselects the harnesses a sync assertion is about.
///
/// Idempotent and behind a `OnceLock`, so the parallel test threads that all
/// call it agree on one environment rather than racing to different ones.
fn hermetic_environment() {
    static ONCE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    ONCE.get_or_init(|| {
        for (name, _) in std::env::vars() {
            if name.starts_with("ONEHARNESS_") {
                std::env::remove_var(name);
            }
        }
        // The one file here that cannot be owned by a scope: it has to outlive
        // every test in this process, so it goes in Cargo's per-target temp
        // directory rather than the host's, where nothing would ever remove it.
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("library-surface");
        std::fs::create_dir_all(&root).expect("a place for the user layer");
        let empty = root.join("user.toml");
        std::fs::write(&empty, "").expect("an empty user layer");
        std::env::set_var("ONEHARNESS_CONFIG", empty);
    });
}

/// A scratch project carrying `contents` as its `oneharness.toml`, discovered
/// upward from the returned directory exactly as a run from there would.
fn project(tag: &str, contents: &str) -> ScratchDir {
    hermetic_environment();
    let dir = scratch(tag);
    std::fs::write(dir.join("oneharness.toml"), contents).expect("project config");
    dir
}

/// A completed harness result — the terminal line a run appends to history when
/// it ends, which is what turns an in-flight run into a listable session.
fn finished_result() -> report::RunResult {
    report::RunResult {
        domain: None,
        text_chars: None,
        harness: "claude-code".to_string(),
        variant: None,
        harness_id: "claude-code".to_string(),
        bin: "claude".to_string(),
        available: true,
        status: report::Status::Ok,
        prompt: None,
        model: None,
        observed_model: None,
        exit_code: Some(0),
        duration_ms: Some(10),
        telemetry: None,
        command: vec!["claude".to_string()],
        output_format: report::OutputFormat::Json,
        text: Some("done".to_string()),
        text_source: Some("raw".to_string()),
        usage: oneharness_core::domain::signals::Usage::default(),
        usage_source: None,
        calls: None,
        diagnostics: Vec::new(),
        overlay_env: std::collections::BTreeMap::new(),
        overlay_timings: None,
        codex_reindex: None,
        startup: None,
        skills: Vec::new(),
        session_id: None,
        events: None,
        events_source: None,
        skills_invoked: None,
        structured: None,
        schema_valid: None,
        schema_attempts: None,
        schema_error: None,
        failure_kind: None,
        work: None,
        failure_kind_source: None,
        stdout: "done".to_string(),
        stderr: String::new(),
        error: None,
    }
}

// capability: list
#[test]
fn a_consumer_reads_the_whole_registry_without_spawning_the_cli() {
    // What `oneharness list` prints, as a value: every harness, each with the
    // argv oneharness would build for it. A consumer choosing a harness reads
    // this instead of shelling out and parsing.
    let report = registry::list(&ListRequest {
        no_config: true,
        ..ListRequest::default()
    })
    .expect("the registry describes itself without configuration");

    assert!(
        report.harnesses.len() >= 8,
        "expected the whole fleet, got {}",
        report.harnesses.len()
    );
    let claude = report
        .harnesses
        .iter()
        .find(|h| h.id == "claude-code")
        .expect("claude-code is in the registry");
    assert_eq!(claude.default_bin, "claude");
    assert!(
        claude.example_command.iter().any(|arg| arg == "<PROMPT>"),
        "the example argv should show where the prompt goes: {:?}",
        claude.example_command
    );
    assert!(
        claude.modes.iter().any(|m| m.mode.as_str() == "bypass"),
        "every harness declares bypass"
    );
}

// capability: list
#[test]
fn a_configured_variant_reaches_the_consumer_as_a_described_identity() {
    // The one part of the description that reads configuration. A consumer
    // asking "which identities are configured here?" gets them resolved, not a
    // raw config file to interpret.
    let dir = project(
        "list-variant",
        "[harness.claude-code.variant.work]\nmodel = \"claude-opus-4-8\"\n",
    );
    let report = registry::list(&ListRequest {
        cwd: Some(dir.to_path_buf()),
        ..ListRequest::default()
    })
    .expect("a project config with a variant describes cleanly");

    let claude = report
        .harnesses
        .iter()
        .find(|h| h.id == "claude-code")
        .expect("claude-code is in the registry");
    let variant = claude
        .variants
        .iter()
        .find(|v| v.name == "work")
        .expect("the declared variant is described");
    assert_eq!(variant.harness_id, "claude-code:work");
    assert_eq!(variant.model.as_deref(), Some("claude-opus-4-8"));
    let _ = std::fs::remove_dir_all(&dir);
}

// capability: detect
#[test]
fn a_consumer_probes_one_harness_binary_and_reads_its_version() {
    // Pointed at the mock fixture, which is a real executable on disk, so this
    // exercises the same resolve-and-probe path a real harness takes.
    let report = detect::detect(&DetectRequest {
        harness: vec!["opencode".to_string()],
        bin: vec![fixture::bin_override("opencode")],
        no_config: true,
        ..DetectRequest::default()
    })
    .expect("probing a named harness needs no configuration");

    assert_eq!(report.detected.len(), 1);
    let probed = &report.detected[0];
    assert_eq!(probed.id, "opencode");
    assert!(probed.available, "the mock fixture is on disk: {probed:?}");
    assert!(!report.any_missing());
}

// capability: detect
#[test]
fn exclude_narrows_a_sweep_and_never_requests_one() {
    // Both halves of what `exclude` means, because the name alone suggests only
    // the first: it drops an id from a sweep, and on its own it selects nothing
    // rather than implying the sweep — the same loud usage error the CLI raises.
    let swept = detect::detect(&DetectRequest {
        all: true,
        exclude: vec!["codex".to_string()],
        no_config: true,
        ..DetectRequest::default()
    })
    .expect("an all-harness sweep minus one is a selection");

    let ids: Vec<&str> = swept.detected.iter().map(|d| d.id.as_str()).collect();
    assert!(ids.len() > 1, "the sweep is the rest of the fleet: {ids:?}");
    assert!(!ids.contains(&"codex"), "excluded, yet probed: {ids:?}");

    let error = detect::detect(&DetectRequest {
        exclude: vec!["codex".to_string()],
        no_config: true,
        ..DetectRequest::default()
    })
    .expect_err("exclude alone selects nothing");
    assert!(matches!(error, OneharnessError::NoSelection));
}

// capability: detect
#[test]
fn a_configured_binary_is_probed_without_the_caller_naming_it() {
    // `bin` overrides are what the other two tests use, so this is the half they
    // cannot see: a consumer that has a project config asks for the harness and
    // the configured binary is what gets probed. Nothing here names a path, so
    // an unread `[harness.<id>] bin` (or an unread `cwd`) reports the harness as
    // missing and fails.
    let dir = project(
        "detect-configured-bin",
        &format!(
            "[harness.opencode]\nbin = {}\n",
            serde_json::to_string(&fixture::mock_bin().display().to_string())
                .expect("a path is a JSON string")
        ),
    );

    let report = detect::detect(&DetectRequest {
        harness: vec!["opencode".to_string()],
        cwd: Some(dir.to_path_buf()),
        ..DetectRequest::default()
    })
    .expect("a project config selects the binary to probe");

    assert_eq!(report.detected[0].id, "opencode");
    assert!(
        report.detected[0].available,
        "the configured bin is the one probed: {:?}",
        report.detected[0]
    );
    assert!(!report.any_missing());
    let _ = std::fs::remove_dir_all(&dir);
}

// capability: detect
#[test]
fn a_harness_that_is_not_installed_is_data_rather_than_an_error() {
    // The recovery path: a consumer must be able to ask about a harness that is
    // absent and get an answer, not an exception.
    let report = detect::detect(&DetectRequest {
        harness: vec!["goose".to_string()],
        bin: vec!["goose=/nonexistent/oneharness-not-a-real-binary".to_string()],
        no_config: true,
        ..DetectRequest::default()
    })
    .expect("an absent harness is reported, never raised");

    assert!(!report.detected[0].available);
    assert_eq!(report.detected[0].version, None);
    assert!(
        report.any_missing(),
        "the flag the CLI turns into --require-available's exit code"
    );
}

// capability: detect
#[test]
fn an_unknown_harness_id_is_a_loud_error_for_a_library_caller_too() {
    let error = detect::detect(&DetectRequest {
        harness: vec!["not-a-harness".to_string()],
        no_config: true,
        ..DetectRequest::default()
    })
    .expect_err("an unknown id is a usage error, not an empty report");
    assert!(matches!(error, OneharnessError::UnknownHarness { .. }));
}

// capability: config
#[test]
fn a_consumer_reads_the_layered_configuration_with_each_value_attributed() {
    // `oneharness config`'s whole output: the effective value plus the file it
    // came from. Loading the layers and explaining them are both library calls.
    let dir = project("config-explain", "model = \"from-project\"\n");
    let layers = oneharness_core::io::config::load_layers(&[], false, &dir)
        .expect("the planted layers load");
    let report = config::explain(&layers);

    assert_eq!(
        report.model.value.as_deref(),
        Some("from-project"),
        "the project value is the effective one"
    );
    let source = report
        .model
        .source
        .as_deref()
        .expect("an effective value is attributed");
    assert!(
        source.contains("oneharness.toml"),
        "the project file should be named as the source, got {source}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// capability: sync
#[test]
fn a_consumer_syncs_a_policy_into_a_harness_config_and_re_syncs_idempotently() {
    // The happy path and the property that makes `sync` safe to run repeatedly:
    // the second call reports `unchanged` and rewrites nothing.
    let dir = project("sync-apply", "[sync]\nallowed_tools = [\"Bash(echo *)\"]\n");
    let request = SyncRequest {
        cwd: Some(dir.to_path_buf()),
        harness: vec!["claude-code".to_string()],
        ..SyncRequest::default()
    };

    let first = sync::sync(&request).expect("the policy merges into the harness config");
    let result = &first.results[0];
    assert_eq!(result.harness, "claude-code");
    assert_eq!(result.status, SyncStatus::Created);
    let written = std::fs::read_to_string(dir.join(".claude").join("settings.json"))
        .expect("sync wrote the harness's own config file");
    assert!(written.contains("Bash(echo *)"), "got {written}");

    let second = sync::sync(&request).expect("re-syncing is safe");
    assert_eq!(second.results[0].status, SyncStatus::Unchanged);
    assert!(
        !second.changes(),
        "an idempotent re-sync changed nothing, so there is nothing to report"
    );
    assert!(
        first.changes(),
        "the first sync created the file, and a write-mode report must say so rather than denying its own writes"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// capability: sync
#[test]
fn a_check_only_sync_writes_nothing_and_says_a_change_is_pending() {
    // The CI mode a consumer wires into its own gate: it must be able to learn
    // "out of sync" without the call having fixed it.
    let dir = project("sync-check", "[sync]\nallowed_tools = [\"Bash(echo *)\"]\n");
    let report = sync::sync(&SyncRequest {
        cwd: Some(dir.to_path_buf()),
        harness: vec!["claude-code".to_string()],
        check: true,
        ..SyncRequest::default()
    })
    .expect("a check-only sync reports rather than writes");

    assert!(report.check);
    assert!(report.changes(), "the pending change is reported");
    assert!(
        !dir.join(".claude").join("settings.json").exists(),
        "a check must not write the file it describes"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// capability: sync
#[test]
fn an_exact_sync_holds_the_lists_to_the_source_and_writes_codex_rules() {
    // `sync_with` is the entry point that reaches every sync option: in exact
    // mode an entry nobody configured leaves the harness file, and Codex gets
    // its own rules file with the rule it cannot express reported, not written.
    let dir = project(
        "sync-exact",
        "[sync]\nallowed_tools = [\"Bash(git log:*)\", \"Bash(git status*)\"]\n",
    );
    let settings = dir.join(".claude").join("settings.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(
        &settings,
        r#"{"permissions":{"allow":["Bash(curl:*)"]},"env":{"A":"1"}}"#,
    )
    .unwrap();
    let request = SyncRequest {
        cwd: Some(dir.to_path_buf()),
        harness: vec!["claude-code".to_string(), "codex".to_string()],
        ..SyncRequest::default()
    };

    let report = sync::sync_with(&request, SyncMode::Exact).expect("an exact sync applies");
    assert!(report.exact);
    let claude = &report.results[0];
    assert_eq!(claude.status, SyncStatus::Updated);
    assert_eq!(claude.removed_rules[0].rule, "Bash(curl:*)");
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(
        written,
        serde_json::json!({
            "permissions": { "allow": ["Bash(git log:*)", "Bash(git status*)"] },
            "env": { "A": "1" },
        })
    );

    let codex = &report.results[1];
    assert_eq!(codex.harness, "codex");
    assert_eq!(codex.status, SyncStatus::Created);
    assert_eq!(codex.unmapped_rules[0].rule, "Bash(git status*)");
    let rules = std::fs::read_to_string(dir.join(".codex/rules/oneharness.rules")).unwrap();
    assert!(
        rules.contains("prefix_rule(pattern=[\"git\", \"log\"], decision=\"allow\")"),
        "{rules}"
    );

    let again = sync::sync_with(&request, SyncMode::Exact).expect("re-syncing is safe");
    assert!(
        !again.changes(),
        "an exact sync that already holds changes nothing"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// capability: usage
#[test]
fn a_consumer_reads_provider_headroom_for_the_whole_fleet_in_process() {
    // This is the call `oneagentgraph`'s health check spawns the CLI for. It
    // reports every harness — those that cannot say how much headroom they have
    // report *which kind of cannot*, never a fabricated zero.
    let report = usage::report(&UsageRequest {
        all: true,
        // Every probe that spawns a harness resolves to a path that is not
        // there, so nothing here reaches a provider: the assertion is about the
        // report's shape and honesty, not about anyone's real quota.
        bin: oneharness_core::domain::harness::all()
            .iter()
            .map(|spec| format!("{}=/nonexistent/oneharness-not-a-real-binary", spec.id))
            .collect(),
        no_config: true,
        timeout: Some(std::time::Duration::from_secs(5)),
        ..UsageRequest::default()
    })
    .expect("a fleet sweep needs no configuration");

    assert_eq!(
        report.identities.len(),
        oneharness_core::domain::harness::all().len(),
        "the sweep covers the fleet"
    );
    for identity in &report.identities {
        let rendered = serde_json::to_string(identity).expect("an identity serializes");
        assert!(
            !rendered.contains("\"used_percent\":0.0"),
            "an absent figure must never be reported as 0%: {rendered}"
        );
    }
    // And the report round-trips through the public wire contract a consumer
    // would otherwise have parsed off stdout.
    let json = serde_json::to_value(&report).expect("the report serializes");
    assert!(json.get("observed_at").is_some());
    assert!(json.get("schema_version").is_some());
}

// capability: usage
#[test]
fn an_undeclared_variant_is_refused_before_any_probe_runs() {
    // The failure path: a selector naming an identity the config never declared
    // must be a loud error, not a probe silently attributed to the base
    // harness's credentials.
    let error = usage::report(&UsageRequest {
        harness: vec!["claude-code:nope".to_string()],
        no_config: true,
        ..UsageRequest::default()
    })
    .expect_err("an undeclared variant is a usage error");
    assert!(matches!(
        error,
        OneharnessError::UnknownHarnessVariant { .. }
    ));
}

// capability: init
#[test]
fn a_consumer_scaffolds_a_config_that_the_config_parser_accepts() {
    let dir = scratch("init-write");
    let path = dir.join("oneharness.toml");
    let report = init::init(&InitRequest {
        path: Some(path.clone()),
        force: false,
    })
    .expect("a fresh path is written");

    assert_eq!(report.path, path.display().to_string());
    let written = std::fs::read_to_string(&path).expect("the scaffold is on disk");
    // The whole point of the scaffold: what it writes is a config oneharness
    // can read back.
    config::parse(&written).expect("the starter config parses");
    let _ = std::fs::remove_dir_all(&dir);
}

// capability: init
#[test]
fn a_scaffold_never_clobbers_an_existing_config_without_being_told_to() {
    let dir = scratch("init-existing");
    let path = dir.join("oneharness.toml");
    std::fs::write(&path, "harnesses = [\"codex\"]\n").expect("plant a real config");

    let error = init::init(&InitRequest {
        path: Some(path.clone()),
        force: false,
    })
    .expect_err("an existing file is refused");
    assert!(matches!(error, OneharnessError::InitFileExists { .. }));
    assert_eq!(
        std::fs::read_to_string(&path).expect("still there"),
        "harnesses = [\"codex\"]\n",
        "the refusal must leave the original untouched"
    );

    init::init(&InitRequest {
        path: Some(path.clone()),
        force: true,
    })
    .expect("--force overwrites deliberately");
    assert_eq!(
        std::fs::read_to_string(&path).expect("overwritten"),
        init::starter_config()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// capability: gate
#[test]
fn a_consumer_hosting_its_own_hook_runner_renders_a_harness_native_deny() {
    // `oneharness gate` is a stdin/stdout shell over this decision, so a
    // consumer running its own hook host answers the harness directly. The
    // verdict shape is per harness and must stay each one's own.
    use oneharness_core::domain::gate;

    let spec = oneharness_core::domain::harness::by_id("claude-code")
        .expect("claude-code is in the registry");
    let shape = spec
        .gate_deny
        .expect("claude-code expresses a pre-tool deny");
    let verdict: serde_json::Value = serde_json::from_str(&gate::render_deny(shape, "no network"))
        .expect("the verdict is the harness's own JSON");
    assert_eq!(
        verdict["hookSpecificOutput"]["permissionDecision"], "deny",
        "got {verdict}"
    );
    assert_eq!(
        verdict["hookSpecificOutput"]["permissionDecisionReason"],
        "no network"
    );

    // And the decision itself: a call that does not match is allowed through,
    // which is the fall-through the gate emits nothing for.
    assert!(gate::should_deny(
        r#"{"command":"curl example.com"}"#,
        "curl"
    ));
    assert!(!gate::should_deny(r#"{"command":"ls"}"#, "curl"));
}

// capability: mock
#[test]
fn a_consumer_decides_a_tool_call_against_a_ruleset_without_spawning_the_cli() {
    // The read-write sibling of `gate`: the same hook loop, driven by a
    // ruleset. First matching rule wins, and a call nothing matches proceeds.
    use oneharness_core::domain::mock;

    let rules = mock::parse_rules(
        r#"{"rules":[{"match":{"tool":"Bash"},"action":{"deny":{"message":"no shell"}}}]}"#,
    )
    .expect("a well-formed ruleset parses");

    let matched = mock::decide(
        r#"{"tool_name":"Bash","tool_input":{"command":"ls"}}"#,
        &rules,
    );
    assert!(matched.is_some(), "the Bash rule should match");

    assert!(
        mock::decide(r#"{"tool_name":"Read","tool_input":{}}"#, &rules).is_none(),
        "an unmatched call proceeds — the responder emits nothing"
    );

    // The failure path: a ruleset that is not one is refused loudly at parse
    // time rather than silently allowing everything through.
    assert!(mock::parse_rules("{\"rules\":[{\"match\":{}}]}").is_err());
}

// capability: interrupt
#[test]
fn interrupting_a_session_nobody_is_running_is_answered_rather_than_hung() {
    // The recovery path a supervisor hits most: it asks a run to stop and the
    // run is already gone. That must come back as a refusal frame it can read,
    // not a hang or a panic — and `is_ok()` is what the CLI turns into its
    // exit code.
    use oneharness_core::domain::control::ControlRequest;
    use oneharness_core::io::control;

    let dir = scratch("interrupt-absent");
    let socket = dir.join("control").join("nobody.sock");
    let response = control::send(&socket, &ControlRequest::interrupt());

    assert!(
        !response.is_ok(),
        "there is no run behind that socket: {response:?}"
    );
    let rendered = serde_json::to_value(&response).expect("the frame serializes");
    assert!(
        rendered.get("reason").is_some(),
        "a refusal names which refusal it is: {rendered}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// capability: compact
#[test]
fn compacting_answers_for_the_session_the_store_holds_and_refuses_one_it_does_not() {
    // A supervisor compacting between turns: a name the store never bound is
    // its mistake (a usage error, nothing spawned), and a session whose harness
    // has no compaction is an answer it branches on, not a crash.
    use oneharness_core::domain::compact::CompactStatus;
    use oneharness_core::io::compact::{compact_session, CompactRequest};
    use oneharness_core::io::run::RunControls;
    use oneharness_core::io::session as session_io;

    let dir = scratch("compact-surface");
    let request = |name: &str| CompactRequest {
        session_dir: Some(dir.to_path_buf()),
        cwd: Some(dir.to_path_buf()),
        no_config: true,
        ..CompactRequest::new(name.try_into().unwrap())
    };
    let unknown = compact_session(&request("never-run"), RunControls::default(), None);
    assert!(
        matches!(unknown, Err(OneharnessError::CompactSessionUnknown { .. })),
        "{unknown:?}"
    );

    let store = session_io::session_path(&dir, &dir, "kept");
    session_io::write(
        &store,
        &dir,
        &"opencode".parse().unwrap(),
        "kept",
        "ses_1",
        None,
    )
    .expect("a session record");
    let outcome =
        compact_session(&request("kept"), RunControls::default(), None).expect("a valid request");
    assert_eq!(outcome.status, CompactStatus::Unsupported, "{outcome:?}");
    assert_eq!(
        outcome.token.as_deref(),
        Some("ses_1"),
        "the session is untouched"
    );
    assert!(outcome.error.unwrap_or_default().contains("opencode"));
}

// capability: sessionContext
#[test]
fn session_context_answers_from_the_store_and_the_variants_own_config_dir() {
    // A caller deciding whether to resume, compact or start fresh: every fact
    // about the session is an answer, and the variant's configured
    // `CLAUDE_CONFIG_DIR` is where its conversation is looked for.
    use oneharness_core::domain::context::{claude_project_dir_name, ContextStatus};
    use oneharness_core::io::context::{harness_cwd_spellings, session_context, ContextRequest};
    use oneharness_core::io::session as session_io;

    let dir = scratch("session-context");
    // A project path past the length Claude Code keeps verbatim, so its
    // transcripts sit in a cut-and-hashed directory only the prefix predicts
    // (and short enough that the session store's own slug is a file name).
    let pad = 215usize
        .saturating_sub(dir.display().to_string().len())
        .max(1);
    let project = dir.join("p".repeat(pad));
    std::fs::create_dir_all(&project).unwrap();
    let (store, home) = (dir.join("store"), dir.join("home"));
    let config = dir.join("oneharness.toml");
    std::fs::write(
        &config,
        format!(
            "[harness.claude-code.variant.alt.env]\nCLAUDE_CONFIG_DIR = {:?}\n",
            home.display().to_string()
        ),
    )
    .unwrap();
    let ask = |name: &str| {
        session_context(
            &ContextRequest {
                cwd: project.clone(),
                session: name.to_string(),
                session_dir: Some(store.clone()),
            },
            std::slice::from_ref(&config),
            false,
        )
        .expect("a valid request")
    };
    let record = |name: &str, harness: &str, token: &str| {
        let path = session_io::session_path(&store, &project, name);
        session_io::write(
            &path,
            &project,
            &harness.parse().unwrap(),
            name,
            token,
            None,
        )
        .unwrap();
        path
    };

    let none = ask("never-run");
    assert_eq!(none.status, ContextStatus::NotResumable, "{none:?}");
    assert_eq!((none.harness, none.token), (None, None));
    let empty = ask("");
    assert_eq!(empty.status, ContextStatus::NotResumable, "{empty:?}");

    record("kept", "claude-code:alt", "sess-1");
    // Filed under the spelling the harness reports, from the one source the
    // reader uses: on Windows that is the short name as given, which
    // `canonicalize` would have expanded into a directory never looked under.
    let name = claude_project_dir_name(&harness_cwd_spellings(&project)[0].display().to_string());
    assert!(name.len() > 200, "{name}");
    let transcripts = home.join("projects").join(format!("{}-hash", &name[..200]));
    std::fs::create_dir_all(&transcripts).unwrap();
    std::fs::write(
        transcripts.join("sess-1.jsonl"),
        r#"{"type":"assistant","message":{"usage":{"input_tokens":5,"cache_read_input_tokens":7,"cache_creation_input_tokens":11}}}"#,
    )
    .unwrap();
    let kept = ask("kept");
    assert_eq!(kept.status, ContextStatus::Resumable, "{kept:?}");
    assert_eq!(kept.harness.as_deref(), Some("claude-code:alt"));
    assert_eq!(kept.context_tokens, Some(23), "{kept:?}");

    // A variant the configuration no longer declares cannot be located.
    record("orphan", "claude-code:gone", "sess-2");
    let orphan = ask("orphan");
    assert_eq!(orphan.status, ContextStatus::NotResumable, "{orphan:?}");
    assert!(orphan.reason.unwrap_or_default().contains("`gone`"));

    // A record from before variant qualification: `run --session` starts fresh.
    let legacy = record("legacy", "claude-code:alt", "sess-1");
    let text = std::fs::read_to_string(&legacy).unwrap();
    std::fs::write(&legacy, text.replace("\"0.2\"", "\"0.1\"")).unwrap();
    let old = ask("legacy");
    assert_eq!(old.status, ContextStatus::NotResumable, "{old:?}");
    assert!(old.reason.unwrap_or_default().contains("predates"));

    // The failure path: a configuration that does not load is the caller's
    // mistake, not an answer.
    std::fs::write(&config, "not = [toml").unwrap();
    assert!(session_context(
        &ContextRequest {
            cwd: project.clone(),
            session: "kept".to_string(),
            session_dir: Some(store.clone()),
        },
        std::slice::from_ref(&config),
        false,
    )
    .is_err());
}

// capability: historyList
// capability: history
// capability: historyClear
#[test]
fn a_consumer_lists_reads_and_clears_the_run_history_it_recorded() {
    // One journey across three entry points, because they share a store: record
    // a run, list it back, read its records, then delete it. A consumer building
    // its own history view does exactly this.
    use oneharness_core::domain::history::HistoryLabels;
    use oneharness_core::io::history::{self, HistoryWriter};

    hermetic_environment();
    let dir = scratch("history-journey");
    let project = scratch("history-journey-project");
    let writer = HistoryWriter::open(&dir, &project, "a recorded run", HistoryLabels::default())
        .expect("the store opens");
    let run = writer.begin_run();
    writer
        .append_event(
            run,
            "claude-code",
            oneharness_core::domain::events::ActionEvent {
                category: None,
                chars: None,
                kind: "tool_call".to_string(),
                name: Some("Bash".to_string()),
                input: Some(serde_json::json!({"command": "true"})),
                output: None,
                index: 0,
                tool_call_id: Some("tool-1".to_string()),
                started_at: None,
                finished_at: None,
                duration_ms: None,
                status: None,
                timing_source: None,
            },
        )
        .expect("the event is durable");

    // An in-flight run is already a listed session, marked running: only its
    // events have landed, so it has no completed record yet.
    let listed = history::list_sessions(&dir, None, history::HistoryWindow::default())
        .expect("the store lists");
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert!(
        listed[0].running,
        "a run with no terminal record is running"
    );
    assert_eq!(listed[0].record_count, 0);
    assert_eq!(listed[0].name, "a-recorded-run");

    writer
        .append_streamed(
            run,
            oneharness_core::domain::mode::PermissionMode::Default,
            None,
            "do the thing",
            &finished_result(),
            &std::collections::BTreeSet::from([0]),
        )
        .expect("the terminal record is durable");

    let sessions = history::list_sessions(&dir, None, history::HistoryWindow::default())
        .expect("the store lists");
    assert_eq!(sessions.len(), 1, "the completed session is listed");
    // The name is oneharness-derived and slugged, never the harness's — headless
    // harnesses expose only an opaque session id, so there is nothing to take.
    assert_eq!(sessions[0].name, "a-recorded-run");

    let records = history::read_session(std::path::Path::new(&sessions[0].path))
        .expect("the session materializes");
    assert_eq!(records.len(), 1, "one completed run");

    let removed = history::remove_sessions(&dir, None).expect("the store clears");
    assert_eq!(removed.len(), 1, "clearing removed the one session");
    assert!(
        history::list_sessions(&dir, None, history::HistoryWindow::default())
            .expect("the emptied store still lists")
            .is_empty(),
        "nothing is left after a clear"
    );
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&project);
}

/// A tool call carrying the activity metadata (`category`, `chars`) history
/// v1.14 introduced, on a run that is otherwise ordinary: no domain, no
/// `text_chars`.
fn categorized_event(index: usize) -> oneharness_core::domain::events::ActionEvent {
    oneharness_core::domain::events::ActionEvent {
        category: Some(oneharness_core::domain::events::ToolCategory::Shell),
        chars: Some(17),
        kind: "tool_call".to_string(),
        name: Some("Bash".to_string()),
        input: Some(serde_json::json!({"command": "true"})),
        output: None,
        index,
        tool_call_id: Some(format!("tool-{index}")),
        started_at: None,
        finished_at: None,
        duration_ms: None,
        status: None,
        timing_source: None,
    }
}

/// Every line of the one session under `dir`, as the JSON a reader is handed.
fn session_lines(dir: &std::path::Path) -> Vec<serde_json::Value> {
    use oneharness_core::io::history;
    let sessions = history::list_sessions(dir, None, history::HistoryWindow::default())
        .expect("the store lists");
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    std::fs::read_to_string(&sessions[0].path)
        .expect("the session file reads")
        .lines()
        .map(|line| serde_json::from_str(line).expect("a session line is JSON"))
        .collect()
}

/// The one record `dir` holds, read back through the public reader, with the
/// version every one of its lines declares.
fn read_back_categorized(dir: &std::path::Path) -> oneharness_core::domain::history::HistoryRecord {
    use oneharness_core::io::history;
    let lines = session_lines(dir);
    for line in lines
        .iter()
        .filter(|line| line["type"] == "event" || line["type"] == "run")
    {
        assert_eq!(
            line["schema_version"], "1.14",
            "a line of a run whose events carry category or chars declares the version that defines them: {line}"
        );
    }
    let sessions = history::list_sessions(dir, None, history::HistoryWindow::default())
        .expect("the store lists");
    let mut records = history::read_session(std::path::Path::new(&sessions[0].path))
        .expect("the writer's own reader accepts what it wrote");
    assert_eq!(records.len(), 1, "one completed run");
    let record = records.remove(0);
    assert!(record.domain.is_none() && record.text_chars.is_none());
    record
}

#[test]
fn an_ordinary_run_streaming_categorized_events_reads_back_through_its_own_reader() {
    // `category` and `chars` are public fields of `ActionEvent`, so a library
    // caller may put them on a run that names no domain. They are gated to
    // history v1.14 by the reader; the writer has to stamp what the reader
    // demands, both on the streamed event line and on the closing record that
    // is read back with it — here a record whose result no longer carries the
    // event, so nothing but the stream says the gate applies.
    use oneharness_core::domain::events::ToolCategory;
    use oneharness_core::domain::history::HistoryLabels;
    use oneharness_core::io::history::HistoryWriter;

    hermetic_environment();
    let dir = scratch("history-categorized-stream");
    let project = scratch("history-categorized-stream-project");
    let writer = HistoryWriter::open(&dir, &project, "categorized", HistoryLabels::default())
        .expect("the store opens");
    let run = writer.begin_run();
    writer
        .append_event(run, "claude-code", categorized_event(0))
        .expect("the event is durable");
    writer
        .append_streamed(
            run,
            oneharness_core::domain::mode::PermissionMode::Default,
            None,
            "do the thing",
            &finished_result(),
            &std::collections::BTreeSet::from([0]),
        )
        .expect("the terminal record is durable");

    let record = read_back_categorized(&dir);
    let events = record.events.expect("the streamed event is read back");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].category, Some(ToolCategory::Shell));
    assert_eq!(events[0].chars, Some(17));
}

#[test]
fn an_ordinary_run_closing_with_categorized_events_reads_back_through_its_own_reader() {
    // The other producer: nothing was streamed, and the closing append writes
    // the result's events itself, beside the record.
    use oneharness_core::domain::events::ToolCategory;
    use oneharness_core::domain::history::HistoryLabels;
    use oneharness_core::io::history::HistoryWriter;

    hermetic_environment();
    let dir = scratch("history-categorized-close");
    let project = scratch("history-categorized-close-project");
    let writer = HistoryWriter::open(&dir, &project, "categorized", HistoryLabels::default())
        .expect("the store opens");
    let mut result = finished_result();
    result.events = Some(vec![categorized_event(0), categorized_event(1)]);
    writer
        .append(
            oneharness_core::domain::mode::PermissionMode::Default,
            None,
            "do the thing",
            &result,
        )
        .expect("the run is durable");

    let record = read_back_categorized(&dir);
    let events = record.events.expect("the events are read back");
    assert_eq!(events.len(), 2);
    assert!(events
        .iter()
        .all(|event| event.category == Some(ToolCategory::Shell) && event.chars == Some(17)));
}

#[test]
fn an_ordinary_run_with_no_gated_event_keeps_the_version_it_always_declared() {
    // The gate moves only the lines that need it: an event carrying neither
    // field is stamped exactly as before, so older readers still read it.
    use oneharness_core::domain::history::HistoryLabels;
    use oneharness_core::io::history::HistoryWriter;

    hermetic_environment();
    let dir = scratch("history-uncategorized");
    let project = scratch("history-uncategorized-project");
    let writer = HistoryWriter::open(&dir, &project, "plain", HistoryLabels::default())
        .expect("the store opens");
    let run = writer.begin_run();
    let mut event = categorized_event(0);
    event.category = None;
    event.chars = None;
    writer
        .append_event(run, "claude-code", event)
        .expect("the event is durable");
    writer
        .append_streamed(
            run,
            oneharness_core::domain::mode::PermissionMode::Default,
            None,
            "do the thing",
            &finished_result(),
            &std::collections::BTreeSet::from([0]),
        )
        .expect("the terminal record is durable");

    let versions: Vec<_> = session_lines(&dir)
        .into_iter()
        .filter(|line| line["type"] == "event" || line["type"] == "run")
        .map(|line| line["schema_version"].as_str().map(str::to_string))
        .collect();
    assert_eq!(
        versions,
        vec![Some("1.1".to_string()), Some("1.1".to_string())]
    );
}

// capability: historyMigrate
#[test]
fn a_legacy_history_store_migrates_in_process() {
    // The 0.x whole-record stores predate the event-sourced line format, so a
    // consumer inheriting one has to rewrite it before reading. An empty store
    // is the boundary case: nothing to do, and no error.
    use oneharness_core::io::history;

    let dir = scratch("history-migrate");
    let summaries = history::migrate(&dir).expect("an empty store migrates cleanly");
    assert!(summaries.is_empty(), "nothing to rewrite: {summaries:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

// llmlint: ignore[comments_earn_their_place] Not a banner: `scripts/check-capability-surface.sh` reads this `// capability: <method>` marker to prove the capability's Rust entry point is exercised here.
// capability: historyReindex
#[test]
fn a_consumer_reindexes_sessions_copied_in_from_another_store() {
    // Session files copied in from another store are on disk but in no dated
    // segment, so an id lookup cannot see them until `reindex` appends their
    // entries — once: a second reindex adds nothing.
    use oneharness_core::domain::history::HistoryLabels;
    use oneharness_core::io::history::{self, HistoryWindow, HistoryWriter};

    hermetic_environment();
    let source = scratch("history-reindex-source");
    let target = scratch("history-reindex-target");
    let project = scratch("history-reindex-project");
    let writer = HistoryWriter::open(&source, &project, "copied", HistoryLabels::default())
        .expect("the source store opens");
    let run = writer.begin_run();
    writer
        .append_streamed(
            run,
            oneharness_core::domain::mode::PermissionMode::Default,
            None,
            "copied in",
            &finished_result(),
            &std::collections::BTreeSet::new(),
        )
        .expect("the record is durable");
    let slug_dir = writer.path().parent().expect("a project directory");
    let copied = target
        .join(slug_dir.file_name().expect("a slug"))
        .join(writer.path().file_name().expect("a session file"));
    std::fs::create_dir_all(copied.parent().unwrap()).unwrap();
    std::fs::copy(writer.path(), &copied).unwrap();

    assert!(matches!(
        history::find_record_by_id(&target, run),
        Err(OneharnessError::HistoryNotFound { .. })
    ));
    let report = history::reindex(&target).expect("the store reindexes");
    assert_eq!(report.files_read, 1);
    assert_eq!(report.entries_added, 1);
    assert!(report.unreadable.is_empty());
    assert_eq!(
        history::find_record_by_id(&target, run)
            .expect("the copied run is found by id")
            .prompt,
        "copied in"
    );
    assert_eq!(
        history::list_sessions(&target, None, HistoryWindow::default())
            .expect("the store lists")
            .len(),
        1
    );
    assert_eq!(
        history::reindex(&target)
            .expect("a second reindex runs")
            .entries_added,
        0
    );
}

// capability: historyPointers
#[test]
fn a_consumer_reads_a_runs_pointer_file_through_the_crate() {
    // The reader `onepipeline` takes instead of parsing JSONL of its own: a
    // missing file is empty, a torn tail is counted and never fails the read,
    // and the lines come back in the order the runs were begun.
    use oneharness_core::domain::history::HistoryLabels;
    use oneharness_core::io::history::{self, HistoryWriter};

    let dir = scratch("history-pointers");
    let project = scratch("history-pointers-project");
    let pointer_file = dir.join("pointers.jsonl");
    let empty = history::read_pointers(&pointer_file).expect("a missing file reads");
    assert!(empty.pointers.is_empty() && empty.skipped == 0);

    let writer = HistoryWriter::open(&dir, &project, "pointed", HistoryLabels::default())
        .expect("the store opens")
        .with_pointer_file(Some(pointer_file.clone()));
    let first = writer.begin_harness_run(&"claude-code:primary".parse().unwrap(), "test prompt");
    let second = writer.begin_harness_run(&"codex".parse().unwrap(), "test prompt");
    // A writer interrupted mid-line leaves a torn tail.
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(&pointer_file)
        .expect("the pointer file exists")
        .write_all(b"{\"schema_version\":\"1.0\",\"history_id\":\"0192")
        .expect("the tail is written");

    let read = history::read_pointers(&pointer_file).expect("a torn tail does not fail the read");
    assert_eq!(read.skipped, 1);
    assert_eq!(
        read.pointers
            .iter()
            .map(|pointer| pointer.history_id())
            .collect::<Vec<_>>(),
        vec![first, second]
    );

    // A tail that parses on its own is still torn while its newline is
    // missing: a line is a record once its terminator has landed.
    let partial = b"{\"schema_version\":\"1.0\",\"history_id\":\"0192";
    let mut whole = std::fs::read(&pointer_file).expect("the pointer file reads");
    whole.truncate(whole.len() - partial.len());
    whole.extend_from_slice(&serde_json::to_vec(&read.pointers[1]).expect("a pointer serializes"));
    std::fs::write(&pointer_file, &whole).expect("the tail is rewritten");
    let read =
        history::read_pointers(&pointer_file).expect("an unterminated tail does not fail the read");
    assert_eq!(
        read.skipped, 1,
        "the whole-object tail is skipped for want of its newline"
    );
    assert_eq!(
        read.pointers
            .iter()
            .map(|pointer| pointer.history_id())
            .collect::<Vec<_>>(),
        vec![first, second]
    );
    assert_eq!(read.pointers[0].harness_id(), "claude-code:primary");
    assert_eq!(read.pointers[0].variant(), Some("primary"));
    assert_eq!(read.pointers[1].harness_id(), "codex");
    assert_eq!(read.pointers[1].variant(), None);
    assert_eq!(
        read.pointers[0].history_file(),
        writer.path().display().to_string()
    );
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&project);
}

// capability: historyPointers
#[test]
fn a_pointer_path_that_exists_but_cannot_be_read_is_an_error_not_an_empty_read() {
    // Only a missing file reads as empty. A path that is there and is not a
    // readable file — here a directory — is the one thing `read_pointers`
    // refuses, naming the path, so a consumer never mistakes it for "no runs".
    use oneharness_core::io::history;

    let dir = scratch("history-pointers-unreadable");
    let error = history::read_pointers(&dir).expect_err("a directory is not a pointer file");
    match &error {
        OneharnessError::HistoryIo { path, .. } => assert_eq!(path, &dir.display().to_string()),
        other => panic!("expected HistoryIo, got {other:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// capability: historyWatch
#[test]
fn a_consumer_follows_the_history_store_as_records_land() {
    // The streaming view: a watcher opened on a store yields what is already
    // there, so a consumer resuming from a cursor never has to re-scan the tree.
    use oneharness_core::domain::history::HistoryLabels;
    use oneharness_core::io::history::{self, HistoryWriter};

    hermetic_environment();
    let dir = scratch("history-watch");
    let project = scratch("history-watch-project");
    let writer = HistoryWriter::open(&dir, &project, "watched", HistoryLabels::default())
        .expect("the store opens");
    let run = writer.begin_run();
    writer
        .append_event(
            run,
            "opencode",
            oneharness_core::domain::events::ActionEvent {
                category: None,
                chars: None,
                kind: "tool_call".to_string(),
                name: Some("Bash".to_string()),
                input: None,
                output: None,
                index: 0,
                tool_call_id: None,
                started_at: None,
                finished_at: None,
                duration_ms: None,
                status: None,
                timing_source: None,
            },
        )
        .expect("the event is durable");

    let mut watcher =
        history::HistoryWatcher::open(&dir, None, HistoryLabels::default(), None, true)
            .expect("the watcher opens on the store");
    // Opening reconciles the index, so the event this run already appended is
    // pending before anything new lands — which is what makes a resumed watch
    // complete rather than only forward-looking.
    watcher.poll().expect("the watcher reads the store");
    let events = watcher.drain_events();
    assert!(
        events.iter().any(|line| line.harness == "opencode"),
        "the already-recorded event should be waiting for a fresh watcher: {events:?}"
    );

    // The failure path: resuming from a cursor the store has never seen is a
    // loud error, not a silent replay from the beginning.
    let unknown = "01900000-0000-7000-8000-000000000000"
        .parse()
        .expect("a well-formed UUIDv7");
    assert!(
        history::HistoryWatcher::open(&dir, Some(unknown), HistoryLabels::default(), None, true)
            .is_err(),
        "an unknown cursor must be refused"
    );
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&project);
}

// capability: domainPut
#[test]
fn a_consumer_puts_a_file_without_reading_or_replacing_it() {
    use oneharness_core::io::confidentiality::{Domain, PutSource};
    let dir = scratch("domain-put");
    let config = config::parse(&format!(
        "[domains.hidden]\nroot = '{}'\nkey = {{file = '{}'}}\nfiles = ['terms.yaml']\n",
        dir.join("sealed").display(),
        dir.join("key").display()
    ))
    .unwrap();
    let domain = Domain::new("hidden".into(), config.domains["hidden"].clone()).unwrap();
    domain.init().unwrap();
    let source = dir.join("input");
    let bytes = [0, 255, 10, 42];
    std::fs::write(&source, bytes).unwrap();
    domain
        .put_file("terms.yaml", &PutSource::Path(source.clone()))
        .unwrap();
    std::fs::write(&source, "different").unwrap();
    domain
        .put_file("terms.yaml", &PutSource::Path(source.clone()))
        .unwrap();
    let live = domain.open_live("put-reader").unwrap();
    assert_eq!(
        std::fs::read(live.files_dir().join("terms.yaml")).unwrap(),
        bytes
    );
    live.close().unwrap();
    assert!(domain
        .put_file("unknown", &PutSource::Path(source))
        .is_err());
    assert!(domain
        .put_file("terms.yaml", &PutSource::Path(dir.join("missing")))
        .is_err());
    assert!(domain.store().unwrap().audit().unwrap().is_empty());
}

// capability: domainInit
// capability: domainShow
// capability: domainAudit
#[test]
fn domain_administration_uses_the_library_store() {
    use oneharness_core::io::confidentiality::Domain;
    let dir = scratch("domain-administration");
    let root = dir.join("sealed");
    let config = config::parse(&format!(
        "[domains.hidden]\nroot = '{}'\nkey = {{file = '{}'}}\n",
        root.display(),
        dir.join("key").display()
    ))
    .unwrap();
    let domain = Domain::new("hidden".into(), config.domains["hidden"].clone()).unwrap();
    domain.init().unwrap();
    assert_eq!(domain.declaration(), &config.domains["hidden"]);
    assert!(domain.store().unwrap().audit().unwrap().is_empty());
    assert!(domain.init().is_err());
    assert!(domain.store().unwrap().audit().unwrap().is_empty());
}

// capability: domainExport
#[cfg(unix)]
#[test]
fn a_consumer_exports_content_through_a_domains_checks_in_process() {
    use oneharness_core::io::confidentiality::{
        CheckOutcome, Domain, ExportOutcome, ExportRequest,
    };
    let dir = scratch("domain-export");
    let config = config::parse(&format!(
        "[domains.hidden]\nroot = '{}'\nkey = {{file = '{}'}}\n\
         [[domains.hidden.export.note]]\nname = 'reads-stdin'\n\
         command = ['sh', '-c', 'grep -q \"\\\"kind\\\":\\\"note\\\"\"']\n",
        dir.join("sealed").display(),
        dir.join("key").display()
    ))
    .unwrap();
    let domain = Domain::new("hidden".into(), config.domains["hidden"].clone()).unwrap();
    domain.init().unwrap();
    let request = |kind: &str| ExportRequest {
        kind: kind.into(),
        content: serde_json::json!({"text": "fine"}),
        history_ids: Vec::new(),
    };
    // The verdict is the whole of what `domain export --json` prints.
    let passed = domain.export(request("note")).unwrap();
    assert_eq!(passed.verdict, ExportOutcome::Pass);
    assert_eq!(passed.checks.len(), 1);
    assert_eq!(passed.checks[0].name, "reads-stdin");
    assert_eq!(passed.checks[0].verdict, CheckOutcome::Pass);
    let undeclared = domain.export(request("other")).unwrap();
    assert_eq!(undeclared.verdict, ExportOutcome::Fail);
    assert!(undeclared.checks.is_empty());
}
