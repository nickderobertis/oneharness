//! The outward representation of a sealed run. Construct it here before any
//! shared persistence or presentation; in-domain library callers retain originals.

use super::events::{ActionEvent, ToolCategory};
use super::report::{CodexReindex, RunReport, RunResult};

pub fn event(full: &ActionEvent) -> ActionEvent {
    let mut shaped = full.clone();
    shaped.category = full.category.or_else(|| {
        full.is_tool_activity().then(|| {
            match full
                .name
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str()
            {
                "bash" | "shell" | "exec_command" | "command_execution" => ToolCategory::Shell,
                "read" | "read_file" => ToolCategory::Read,
                "edit" | "write" | "apply_patch" | "write_file" => ToolCategory::Edit,
                "grep" | "glob" | "search" => ToolCategory::Search,
                "web" | "webfetch" | "websearch" => ToolCategory::Web,
                "task" | "agent" | "spawn_agent" => ToolCategory::Agent,
                _ => ToolCategory::Other,
            }
        })
    });
    shaped.chars = Some(full.chars.unwrap_or_else(|| {
        full.name.as_ref().map_or(0, |v| v.chars().count() as u64)
            + full
                .input
                .as_ref()
                .map_or(0, |v| v.to_string().chars().count() as u64)
            + full.output.as_ref().map_or(0, |v| v.chars().count() as u64)
    }));
    shaped.name = None;
    shaped.input = None;
    shaped.output = None;
    shaped.tool_call_id = None;
    shaped
}

/// The helper's own words are dropped; why and how large name nothing a domain
/// holds.
pub fn codex_reindex(full: &CodexReindex) -> CodexReindex {
    CodexReindex {
        detail: None,
        ..full.clone()
    }
}

pub fn result(full: &RunResult) -> RunResult {
    let mut shaped = full.clone();
    shaped.text_chars = Some(
        full.text_chars
            .unwrap_or_else(|| full.text.as_ref().map_or(0, |v| v.chars().count() as u64)),
    );
    shaped.text = None;
    shaped.prompt = None;
    shaped.bin.clear();
    shaped.command.clear();
    shaped.stdout.clear();
    shaped.stderr.clear();
    // An `error` oneharness writes itself for a credential check (a
    // `billing` ending, or a check that could not complete) names the harness
    // and what was found, never a credential or what was said, and is the
    // only word a sealed caller gets of why its turn stopped. It is kept only
    // when it is one of those messages word for word.
    shaped.error = full
        .error
        .clone()
        .filter(|error| super::billing::authored_error(&full.harness, error));
    shaped.schema_error = None;
    shaped.structured = None;
    shaped.session_id = None;
    shaped.overlay_env.clear();
    shaped.codex_reindex = full.codex_reindex.as_ref().map(codex_reindex);
    shaped.diagnostics.clear();
    shaped.skills.clear();
    shaped.skills_invoked = None;
    shaped.events = full
        .events
        .as_ref()
        .map(|events| events.iter().map(event).collect());
    shaped
}

pub fn report(full: &RunReport) -> RunReport {
    let mut shaped = full.clone();
    shaped.prompt.clear();
    shaped.schema = None;
    shaped.resume = None;
    shaped.session = None;
    shaped.mock_rules = None;
    shaped.spy_file = None;
    shaped.config_files.clear();
    shaped.history_file = None;
    shaped.control = None;
    if let Some(fallback) = &mut shaped.fallback {
        for entry in &mut fallback.fell_through {
            entry.detail = None;
        }
    }
    shaped.results = full.results.iter().map(result).collect();
    shaped
}

/// Shape the hook recorder's terminal history line through the same boundary.
pub(crate) fn history_run(
    full: &super::history::HistoryRunRecord,
    domain: &super::config::DomainName,
) -> super::history::HistoryRunRecord {
    let mut shaped = full.clone();
    shaped.domain = Some(domain.to_string());
    shaped.schema_version = super::history::FIRST_DOMAIN_SCHEMA_VERSION.into();
    shaped.text_chars = Some(full.text_chars.unwrap_or_else(|| {
        full.text
            .as_ref()
            .map_or(0, |text| text.chars().count() as u64)
    }));
    shaped.prompt.clear();
    shaped.text = None;
    shaped.error = None;
    shaped.session_id = None;
    shaped.skills.clear();
    shaped.project = std::path::Path::new(&full.project)
        .ancestors()
        .last()
        .map(|root| root.display().to_string())
        .unwrap_or_default();
    shaped
}
