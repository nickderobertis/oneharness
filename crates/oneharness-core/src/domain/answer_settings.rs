//! The settings that can change a run's answer: the `answer_settings`
//! projection of a resolved configuration, reported by `oneharness config`.
//!
//! A tool that fingerprints a judge (llmlint, oneagentgraph) hashes this
//! projection instead of the whole configuration, so a change that only
//! routes a run — credentials, accounts, identities, chain order, retry and
//! timeout policy — keeps its fingerprint. Which settings count is stated once,
//! in `docs/contract.md` (*Answer settings*); this module is its code and the
//! classification test below holds the two together.
//!
//! Pure: it reads a resolved [`FileConfig`] and the static registry.

use std::num::NonZeroU64;

use serde::Serialize;

use crate::domain::config::{FileConfig, HookEntry};
use crate::domain::harness;
use crate::domain::lean::ToolClass;
use crate::domain::mode::PermissionMode;
use crate::domain::report::OutputFormat;

/// `answer_settings`: one entry per distinct candidate the configuration can
/// run, in canonical order.
///
/// [`project`] is the only constructor, and nothing it returns can be changed
/// in place: that is what guarantees each candidate names a registry harness
/// and carries Codex's opt-ins exactly when that harness is `codex`.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
pub struct AnswerSettings {
    candidates: Vec<AnswerCandidate>,
}

impl AnswerSettings {
    #[must_use]
    pub fn candidates(&self) -> &[AnswerCandidate] {
        &self.candidates
    }
}

/// One candidate a run can reach: a harness, the model it is asked with, and
/// every other setting that can change its answer. `model` stands beside
/// `settings` so a consumer can choose whether a model change counts by
/// dropping one field.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
pub struct AnswerCandidate {
    /// The registry id (`codex`, `claude-code`), never a variant's name: an
    /// identity's label is routing. Always a [`harness::HarnessSpec::id`].
    harness: &'static str,
    model: Option<String>,
    settings: CandidateSettings,
}

impl AnswerCandidate {
    /// The registry entry of this candidate's harness.
    #[must_use]
    pub fn harness(&self) -> &'static harness::HarnessSpec {
        harness::by_id(self.harness).expect("project only names registry harnesses")
    }

    /// The effective model, or `None` where none is set.
    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.model.as_deref()
    }

    #[must_use]
    pub fn settings(&self) -> &CandidateSettings {
        &self.settings
    }
}

/// The effective value of each answer-affecting setting for one candidate,
/// with no source.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
#[non_exhaustive]
pub struct CandidateSettings {
    pub allowed_tools: Vec<String>,
    /// `plugins` and `apps`, present exactly when the harness is `codex`.
    #[serde(flatten)]
    pub codex: Option<CodexAnswerSettings>,
    pub args: Vec<String>,
    pub auto_compact_tokens: Option<NonZeroU64>,
    pub load_mcp: bool,
    pub load_skills: bool,
    pub mode: PermissionMode,
    pub output_format: Option<OutputFormat>,
    pub reasoning: Option<String>,
    pub replace_system: bool,
    pub schema_file: Option<String>,
    pub sync: SyncAnswerSettings,
    pub system: Option<String>,
    pub tool_set: Option<Vec<ToolClass>>,
}

/// Codex's launch opt-ins that add tools: its ChatGPT apps (connectors) and
/// its plugins (skills and MCP servers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[non_exhaustive]
pub struct CodexAnswerSettings {
    pub apps: bool,
    pub plugins: bool,
}

/// The `[sync]` policy `oneharness sync` writes for this candidate's harness,
/// which then governs every run of it in the project.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
#[non_exhaustive]
pub struct SyncAnswerSettings {
    pub allowed_tools: Vec<String>,
    pub denied_tools: Vec<String>,
    /// The verbatim `[sync.harness.<id>].hooks` table, if any.
    pub harness_hooks: Option<serde_json::Map<String, serde_json::Value>>,
    /// The `[[sync.hooks]]` entries that reach this harness, in config order,
    /// each without its `harnesses` filter (which only routes it here).
    pub hooks: Vec<HookEntry>,
    /// The verbatim `[sync.harness.<id>].settings` table, if any.
    pub settings: Option<serde_json::Map<String, serde_json::Value>>,
}

/// Project `config` — the merged layers, with any confidentiality domain
/// already resolved — onto the settings that can change a run's answer.
///
/// The candidates are the composed ids the selection reaches, exactly as a run
/// resolves them: `all` (or no selection at all, where the harness is named on
/// the command line and could be any) is every registry harness minus
/// `exclude`; otherwise the `harnesses` chain. A sealed selection resolves to
/// its domain's billing twins first. A `models` list multiplies each harness
/// by every model in it, as a fan-out run does. Candidates are deduplicated on
/// their whole content and sorted by canonical JSON, so chain order, identity
/// labels and duplicates do not change the result.
#[must_use]
pub fn project(config: &FileConfig) -> AnswerSettings {
    let mut candidates: Vec<(String, AnswerCandidate)> = selected_ids(config)
        .iter()
        .flat_map(|id| candidates_for(config, id))
        .map(|candidate| {
            let canonical = serde_json::to_value(&candidate)
                .map(|value| canonical_json(&value))
                .unwrap_or_default();
            (canonical, candidate)
        })
        .collect();
    candidates.sort_by(|a, b| a.0.cmp(&b.0));
    candidates.dedup_by(|a, b| a.0 == b.0);
    AnswerSettings {
        candidates: candidates
            .into_iter()
            .map(|(_, candidate)| candidate)
            .collect(),
    }
}

/// `value` as compact JSON with every object's keys sorted, whatever map
/// order `serde_json` was built with (its `preserve_order` feature keeps
/// insertion order instead).
fn canonical_json(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            let fields: Vec<String> = entries
                .into_iter()
                .map(|(key, value)| {
                    format!(
                        "{}:{}",
                        serde_json::Value::from(key.as_str()),
                        canonical_json(value)
                    )
                })
                .collect();
            format!("{{{}}}", fields.join(","))
        }
        serde_json::Value::Array(items) => {
            let items: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", items.join(","))
        }
        scalar => scalar.to_string(),
    }
}

/// The composed harness ids a run of `config` can reach, before dedup.
fn selected_ids(config: &FileConfig) -> Vec<String> {
    let chain = config.harnesses.clone().unwrap_or_default();
    let ids = if config.all != Some(true) && !chain.is_empty() {
        chain
    } else if config.domain.is_some() {
        // A sealed `all` resolves every registry id, with no exclusion, as
        // `io::run` does.
        registry_ids(&[])
    } else {
        registry_ids(config.exclude.as_deref().unwrap_or_default())
    };
    if config.domain.is_none() {
        return ids;
    }
    let mut sealed = config.clone();
    sealed.harnesses = Some(ids.clone());
    // Resolution that fails is a run refused before it starts; the unresolved
    // ids are then the safe over-approximation.
    match crate::domain::config::resolve_domain(&mut sealed) {
        Ok(_) => sealed.harnesses.unwrap_or(ids),
        Err(_) => ids,
    }
}

fn registry_ids(exclude: &[String]) -> Vec<String> {
    harness::all()
        .iter()
        .filter(|spec| !exclude.iter().any(|id| id == spec.id))
        .map(|spec| spec.id.to_string())
        .collect()
}

/// One candidate per model `id` runs with: each of `models`, else its own.
fn candidates_for(config: &FileConfig, id: &str) -> Vec<AnswerCandidate> {
    let (base, _) = config.split_harness_id(id);
    // Every selected id was checked against the registry when its config was
    // parsed, so this drops nothing a run could reach.
    let Some(spec) = harness::by_id(base) else {
        return Vec::new();
    };
    let settings = settings_for(config, id);
    let models: Vec<Option<String>> = match config.models.as_deref() {
        Some(list) if !list.is_empty() => list.iter().cloned().map(Some).collect(),
        _ => vec![config.model_for(id).map(str::to_string)],
    };
    models
        .into_iter()
        .map(|model| AnswerCandidate {
            harness: spec.id,
            model,
            settings: settings.clone(),
        })
        .collect()
}

fn settings_for(config: &FileConfig, id: &str) -> CandidateSettings {
    let (base, _) = config.split_harness_id(id);
    // Parsing refuses a `hooks` or `settings` that is not a table, so each
    // converts to a JSON object.
    let toml_json = |value: Option<&toml::Value>| {
        value.and_then(toml::Value::as_table).map(|table| {
            table
                .iter()
                .map(|(key, value)| {
                    let value = serde_json::to_value(value).unwrap_or(serde_json::Value::Null);
                    (key.clone(), value)
                })
                .collect()
        })
    };
    CandidateSettings {
        allowed_tools: config.allowed_tools_for(id).to_vec(),
        codex: harness::has_plugins_toggle(base).then(|| CodexAnswerSettings {
            apps: config.apps_for(id),
            plugins: config.plugins_for(id),
        }),
        args: config.args_for(id).to_vec(),
        auto_compact_tokens: config.auto_compact_tokens,
        load_mcp: config.load_mcp.unwrap_or(true),
        load_skills: config.load_skills.unwrap_or(true),
        // The precedence `io::run::resolve_mode` applies, below the CLI.
        mode: config.mode.unwrap_or_else(|| {
            config
                .bypass
                .map_or(PermissionMode::Default, PermissionMode::from_bypass)
        }),
        output_format: config.output_format,
        reasoning: config.reasoning_for(id).map(str::to_string),
        replace_system: config.replace_system.unwrap_or(false),
        schema_file: config.schema_file.clone(),
        sync: SyncAnswerSettings {
            allowed_tools: config.sync.allowed_tools_for(id).to_vec(),
            denied_tools: config.sync.denied_tools_for(id).to_vec(),
            harness_hooks: toml_json(config.sync.hooks_for(id)),
            hooks: config
                .sync
                .hooks
                .iter()
                .flatten()
                .filter(|entry| {
                    entry
                        .harnesses
                        .as_ref()
                        .is_none_or(|ids| ids.iter().any(|h| h == base))
                })
                .map(|entry| HookEntry {
                    harnesses: None,
                    ..entry.clone()
                })
                .collect(),
            settings: toml_json(config.sync.settings_for(id)),
        },
        system: config.system.clone(),
        tool_set: config.tool_set.clone(),
    }
}

#[cfg(test)]
mod tests {
    use crate::domain::config::{explain_output, parse};
    use std::collections::BTreeSet;

    /// A configuration that populates every table the `config` report has, so
    /// walking its JSON reaches every field a run can be configured with.
    const EVERY_TABLE: &str = r#"
        harnesses = ["codex:work"]
        history_labels = { team = "a" }
        [env]
        K = "v"
        [harness.codex]
        model = "m"
        [harness.codex.env]
        K = "v"
        [harness.codex.variant.work]
        env_from = { OPENAI_API_KEY = "WORK_KEY" }
        [harness.codex.variant.work.env]
        K = "v"
        [sync.harness.claude-code]
        allowed_tools = ["Read"]
        [sync.harness.claude-code.variant.work]
        allowed_tools = ["Read"]
    "#;

    /// The `config` report's fields as generic paths: a `[harness.<id>]` or
    /// variant key becomes `<id>` / `<name>`, and a user-keyed table
    /// (`env`, `env_from`, `history_labels`, `domains`) or the projection
    /// itself is one field.
    fn report_fields() -> BTreeSet<String> {
        fn walk(path: &str, node: &serde_json::Value, out: &mut BTreeSet<String>) {
            let leaf_tables = [
                "env",
                "env_from",
                "history_labels",
                "domains",
                "answer_settings",
            ];
            let last = path.rsplit('.').next().unwrap_or(path);
            let is_field = |map: &serde_json::Map<String, serde_json::Value>| {
                map.len() == 2 && map.contains_key("value") && map.contains_key("source")
            };
            let map = match node.as_object() {
                Some(map) if !leaf_tables.contains(&last) && !is_field(map) => map,
                _ => {
                    out.insert(path.to_string());
                    return;
                }
            };
            for (key, child) in map {
                let key = match last {
                    "harness" => "<id>",
                    "variant" => "<name>",
                    _ => key.as_str(),
                };
                let child_path = if path.is_empty() {
                    key.to_string()
                } else {
                    format!("{path}.{key}")
                };
                walk(&child_path, child, out);
            }
        }
        let config = parse(EVERY_TABLE).expect("the fixture parses");
        let report = explain_output(&[("/p/oneharness.toml".to_string(), config)]);
        let mut fields = BTreeSet::new();
        walk(
            "",
            &serde_json::to_value(&report).expect("serializable"),
            &mut fields,
        );
        fields
    }

    /// The setting paths `docs/contract.md`'s classification table lists in
    /// `class` (`answer` or `routing`), from rows `| \`path\` | class | why |`.
    fn documented(class: &str) -> Vec<String> {
        let contract = include_str!("../../../../docs/contract.md");
        let table = contract
            .split_once("## Answer settings")
            .expect("docs/contract.md has an `## Answer settings` section")
            .1;
        table
            .lines()
            .filter_map(|line| {
                let cells: Vec<&str> = line.split('|').map(str::trim).collect();
                (cells.len() >= 4 && cells[2] == class)
                    .then(|| cells[1].trim_matches('`').to_string())
            })
            .collect()
    }

    #[test]
    fn every_reported_setting_is_classified_exactly_once_as_the_contract_lists_it() {
        let answer = documented("answer");
        let routing = documented("routing");
        assert!(!answer.is_empty() && !routing.is_empty(), "no table parsed");
        let mut classified = BTreeSet::new();
        for path in answer.iter().chain(&routing) {
            assert!(
                classified.insert(path.clone()),
                "`{path}` is classified more than once in docs/contract.md"
            );
        }
        // Report metadata, and the projection itself, are not settings.
        let mut fields = report_fields();
        for metadata in ["schema_version", "config_files", "answer_settings"] {
            assert!(fields.remove(metadata), "the report lost `{metadata}`");
        }
        let unclassified: Vec<_> = fields.difference(&classified).collect();
        assert!(
            unclassified.is_empty(),
            "settings the `config` report carries with no classification in \
             docs/contract.md's Answer settings table: {unclassified:?}"
        );
        let unknown: Vec<_> = classified.difference(&fields).collect();
        assert!(
            unknown.is_empty(),
            "docs/contract.md classifies settings the report does not carry: {unknown:?}"
        );
    }
}
