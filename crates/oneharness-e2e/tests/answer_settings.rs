//! `answer_settings` in `oneharness config --format json`, driven through the
//! real binary over real config files that inherit through `extends`: which
//! configuration changes move the projection (each setting
//! `docs/contract.md` classifies `answer`, at every scope it has), which
//! leave it alone (routing), and its exact shape and canonical order.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use oneharness_core::io::scratch::ScratchDir;
use serde_json::{json, Value};

/// The `oneharness` binary this crate's `test` target builds beside the test
/// executable (`<target>/<profile>/deps/answer_settings-*`).
fn oneharness_bin() -> PathBuf {
    let test_exe = std::env::current_exe().expect("test executable path");
    let profile_dir = test_exe
        .parent()
        .and_then(Path::parent)
        .expect("test executable under <target>/<profile>/deps");
    let path = profile_dir.join(format!("oneharness{}", std::env::consts::EXE_SUFFIX));
    assert!(
        path.is_file(),
        "{} is not built; run this suite through its Nx target (`just e2e`)",
        path.display()
    );
    path
}

/// The `config` report for a child file extending `parent`, read with only
/// those two files: the user config is pinned to a missing file and every
/// ambient `ONEHARNESS_*` override is cleared, so the host's own config can
/// never reshape an assertion.
fn report(parent: &str, child: &str) -> Value {
    static FIXTURES: AtomicUsize = AtomicUsize::new(0);
    let dir = ScratchDir::new(&format!(
        "answer-settings{}",
        FIXTURES.fetch_add(1, Ordering::Relaxed)
    ))
    .expect("scratch directory");
    std::fs::write(dir.join("parent.toml"), parent).expect("write parent");
    let child_path = dir.join("child.toml");
    std::fs::write(&child_path, format!("extends = \"parent.toml\"\n{child}"))
        .expect("write child");
    let mut cmd = Command::new(oneharness_bin());
    for (key, _) in std::env::vars() {
        if key.starts_with("ONEHARNESS_") {
            cmd.env_remove(key);
        }
    }
    let output = cmd
        .current_dir(&*dir)
        .env("ONEHARNESS_CONFIG", dir.join("no-user-config.toml"))
        .args(["config", "--format", "json", "--config"])
        .arg(&child_path)
        .output()
        .expect("run oneharness config");
    assert!(
        output.status.success(),
        "config refused:\n{child}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("config prints JSON")
}

fn answer_settings(parent: &str, child: &str) -> Value {
    report(parent, child)["answer_settings"].clone()
}

/// What each scenario's parent file supplies: inherited answer and routing
/// settings, so every pair below also proves a value inherited through
/// `extends` is the effective one.
const PARENT: &str = r#"
system = "inherited system"
timeout = 30
[env]
SHARED = "parent"
"#;

/// One child configuration, by section. The chain reaches the codex identity
/// `work` and the claude-code identity `main`, so a harness-scope value
/// reaches a candidate through the variant that does not override it.
#[derive(Clone, Copy, Default)]
struct Child<'a> {
    chain: Option<&'a str>,
    top: &'a str,
    codex: &'a str,
    work: &'a str,
    claude: &'a str,
    main: &'a str,
    extra: &'a str,
}

const CHAIN: &str = r#"["codex:work", "claude-code:main"]"#;

impl Child<'_> {
    fn toml(&self) -> String {
        format!(
            "harnesses = {chain}\n{top}\n\
             [harness.codex]\n{codex}\n\
             [harness.codex.variant.work]\nbilling = \"api-key\"\n\
             env_from = {{ OPENAI_API_KEY = \"WORK_KEY\" }}\n{work}\n\
             [harness.claude-code]\n{claude}\n\
             [harness.claude-code.variant.main]\n{main}\n{extra}\n",
            chain = self.chain.unwrap_or(CHAIN),
            top = self.top,
            codex = self.codex,
            work = self.work,
            claude = self.claude,
            main = self.main,
            extra = self.extra,
        )
    }

    fn answer_settings(&self) -> Value {
        answer_settings(PARENT, &self.toml())
    }
}

/// The one candidate in `settings` for `harness`.
fn candidate<'v>(settings: &'v Value, harness: &str) -> &'v Value {
    let found: Vec<&Value> = settings["candidates"]
        .as_array()
        .expect("candidates is an array")
        .iter()
        .filter(|c| c["harness"] == harness)
        .collect();
    assert_eq!(found.len(), 1, "one {harness} candidate in {settings:#}");
    found[0]
}

#[test]
fn routing_changes_leave_answer_settings_unchanged() {
    let base = Child::default();
    let expected = base.answer_settings();
    assert_eq!(
        expected["candidates"].as_array().map(Vec::len),
        Some(2),
        "{expected:#}"
    );
    let cases: &[(&str, Child)] = &[
        (
            "added unset_env entries",
            Child {
                work: "unset_env = [\"ANTHROPIC_API_KEY\", \"OPENAI_BASE_URL\"]",
                ..base
            },
        ),
        (
            "a changed billing",
            Child {
                main: "billing = \"subscription\"",
                ..base
            },
        ),
        (
            "a changed env",
            Child {
                codex: "[harness.codex.env]\nCODEX_EXTRA = \"1\"",
                extra: "[env]\nSHARED = \"child\"",
                ..base
            },
        ),
        (
            "a changed env_from",
            Child {
                main: "env_from = { ANTHROPIC_API_KEY = \"MAIN_KEY\" }",
                ..base
            },
        ),
        (
            "a variant the chain does not reach",
            Child {
                extra: "[harness.codex.variant.spare]\nmodel = \"other\"\n\
                        args = [\"--other\"]\nallowed_tools = [\"Bash\"]",
                ..base
            },
        ),
        (
            "a reordered chain",
            Child {
                chain: Some(r#"["claude-code:main", "codex:work"]"#),
                ..base
            },
        ),
        (
            "a duplicated chain entry",
            Child {
                chain: Some(r#"["codex:work", "claude-code:main", "codex:work"]"#),
                ..base
            },
        ),
        (
            "timeout, retry and fallback policy, history and bin",
            Child {
                top: "timeout = 99\nrun_mode = \"parallel\"\nschema_max_retries = 5\n\
                      history = true\nhistory_labels = { team = \"x\" }",
                claude: "bin = \"/opt/claude\"",
                codex: "skip_git_repo_check = true\nanalytics = true",
                ..base
            },
        ),
    ];
    for (label, child) in cases {
        assert_eq!(
            child.answer_settings(),
            expected,
            "{label} changed answer_settings"
        );
    }

    // A renamed identity: every table and the chain say `team` for `work`.
    let renamed = Child::default()
        .toml()
        .replace("codex:work", "codex:team")
        .replace("variant.work", "variant.team");
    assert_eq!(
        answer_settings(PARENT, &renamed),
        expected,
        "a renamed identity changed answer_settings"
    );
}

/// The settings `docs/contract.md`'s classification table marks `answer`, from
/// its rows `| \`path\` | answer | why |`.
fn documented_answer_settings() -> Vec<String> {
    include_str!("../../../docs/contract.md")
        .split_once("## Answer settings")
        .expect("docs/contract.md has an `## Answer settings` section")
        .1
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            (cells.len() >= 4 && cells[2] == "answer")
                .then(|| cells[1].trim_matches('`').to_string())
        })
        .collect()
}

/// One answer-affecting change: the setting it changes, as `docs/contract.md`'s
/// classification names it, the configuration before and after, and where the
/// changed value lands for one candidate (a JSON pointer under it).
struct Change<'a> {
    label: &'a str,
    before: Child<'a>,
    after: Child<'a>,
    harness: &'a str,
    pointer: &'a str,
    value: Value,
}

fn change<'a>(
    label: &'a str,
    before: Child<'a>,
    after: Child<'a>,
    harness: &'a str,
    pointer: &'a str,
    value: Value,
) -> Change<'a> {
    Change {
        label,
        before,
        after,
        harness,
        pointer,
        value,
    }
}

/// Each setting `docs/contract.md` classifies `answer`, at each scope it is
/// configured at: the projection carries its exact effective value, and a
/// change to it alone changes the projection.
#[test]
fn every_answer_setting_changes_answer_settings_at_every_scope() {
    let c = Child::default();
    let top = |top| Child { top, ..c };
    let codex = |codex| Child { codex, ..c };
    let work = |work| Child { work, ..c };
    let claude = |claude| Child { claude, ..c };
    let main = |main| Child { main, ..c };
    let extra = |extra| Child { extra, ..c };
    let cases = [
        change(
            "model",
            top("model = \"a\""),
            top("model = \"b\""),
            "claude-code",
            "/model",
            json!("b"),
        ),
        change(
            "harness.<id>.model",
            codex("model = \"a\""),
            codex("model = \"b\""),
            "codex",
            "/model",
            json!("b"),
        ),
        change(
            "harness.<id>.variant.<name>.model",
            work("model = \"a\""),
            work("model = \"b\""),
            "codex",
            "/model",
            json!("b"),
        ),
        change(
            "reasoning",
            top("reasoning = \"low\""),
            top("reasoning = \"high\""),
            "claude-code",
            "/settings/reasoning",
            json!("high"),
        ),
        change(
            "harness.<id>.reasoning",
            claude("reasoning = \"low\""),
            claude("reasoning = \"high\""),
            "claude-code",
            "/settings/reasoning",
            json!("high"),
        ),
        change(
            "harness.<id>.variant.<name>.reasoning",
            work("reasoning = \"low\""),
            work("reasoning = \"high\""),
            "codex",
            "/settings/reasoning",
            json!("high"),
        ),
        change(
            "allowed_tools",
            top("allowed_tools = [\"Read\"]"),
            top("allowed_tools = [\"Bash\"]"),
            "claude-code",
            "/settings/allowed_tools",
            json!(["Bash"]),
        ),
        change(
            "harness.<id>.allowed_tools",
            claude("allowed_tools = [\"Read\"]"),
            claude("allowed_tools = [\"Bash\"]"),
            "claude-code",
            "/settings/allowed_tools",
            json!(["Bash"]),
        ),
        change(
            "harness.<id>.variant.<name>.allowed_tools",
            work("allowed_tools = [\"Read\"]"),
            work("allowed_tools = [\"Bash\"]"),
            "codex",
            "/settings/allowed_tools",
            json!(["Bash"]),
        ),
        change(
            "mode",
            top("mode = \"plan\""),
            top("mode = \"edit\""),
            "codex",
            "/settings/mode",
            json!("edit"),
        ),
        change(
            "bypass",
            top("bypass = false"),
            top("bypass = true"),
            "codex",
            "/settings/mode",
            json!("bypass"),
        ),
        // `mode` beats `bypass` when both are set.
        change(
            "mode",
            top("bypass = true"),
            top("bypass = true\nmode = \"plan\""),
            "codex",
            "/settings/mode",
            json!("plan"),
        ),
        change(
            "harness.<id>.args",
            codex("args = [\"-c\", \"a=1\"]"),
            codex("args = [\"-c\", \"a=2\"]"),
            "codex",
            "/settings/args",
            json!(["-c", "a=2"]),
        ),
        change(
            "harness.<id>.variant.<name>.args",
            main("args = [\"--a\"]"),
            main("args = [\"--b\"]"),
            "claude-code",
            "/settings/args",
            json!(["--b"]),
        ),
        change(
            "system",
            top("system = \"one\""),
            top("system = \"two\""),
            "codex",
            "/settings/system",
            json!("two"),
        ),
        change(
            "replace_system",
            top("system = \"text\""),
            top("system = \"text\"\nreplace_system = true"),
            "codex",
            "/settings/replace_system",
            json!(true),
        ),
        change(
            "auto_compact_tokens",
            top("auto_compact_tokens = 90000"),
            top("auto_compact_tokens = 120000"),
            "codex",
            "/settings/auto_compact_tokens",
            json!(120_000),
        ),
        change(
            "tool_set",
            top("tool_set = [\"read\"]"),
            top("tool_set = [\"read\", \"shell\"]"),
            "codex",
            "/settings/tool_set",
            json!(["read", "shell"]),
        ),
        change(
            "load_skills",
            c,
            top("load_skills = false"),
            "codex",
            "/settings/load_skills",
            json!(false),
        ),
        change(
            "load_mcp",
            c,
            top("load_mcp = false"),
            "codex",
            "/settings/load_mcp",
            json!(false),
        ),
        change(
            "output_format",
            c,
            top("output_format = \"text\""),
            "claude-code",
            "/settings/output_format",
            json!("text"),
        ),
        change(
            "schema_file",
            top("schema_file = \"a.json\""),
            top("schema_file = \"b.json\""),
            "codex",
            "/settings/schema_file",
            json!("b.json"),
        ),
        change(
            "models",
            top("models = [\"a\"]"),
            top("models = [\"b\"]"),
            "codex",
            "/model",
            json!("b"),
        ),
        change(
            "harness.<id>.plugins",
            c,
            codex("plugins = true"),
            "codex",
            "/settings/plugins",
            json!(true),
        ),
        change(
            "harness.<id>.variant.<name>.plugins",
            c,
            work("plugins = true"),
            "codex",
            "/settings/plugins",
            json!(true),
        ),
        change(
            "harness.<id>.apps",
            c,
            codex("apps = true"),
            "codex",
            "/settings/apps",
            json!(true),
        ),
        change(
            "harness.<id>.variant.<name>.apps",
            c,
            work("apps = true"),
            "codex",
            "/settings/apps",
            json!(true),
        ),
        change(
            "sync.allowed_tools",
            c,
            extra("[sync]\nallowed_tools = [\"Read\"]"),
            "claude-code",
            "/settings/sync/allowed_tools",
            json!(["Read"]),
        ),
        change(
            "sync.denied_tools",
            c,
            extra("[sync]\ndenied_tools = [\"Bash\"]"),
            "claude-code",
            "/settings/sync/denied_tools",
            json!(["Bash"]),
        ),
        change(
            "sync.hooks",
            c,
            extra("[[sync.hooks]]\ncommand = \"gate {harness}\""),
            "claude-code",
            "/settings/sync/hooks",
            json!([{"command": "gate {harness}", "harnesses": null, "matcher": null, "timeout": null, "plugin_name": null}]),
        ),
        change(
            "sync.harness.<id>.allowed_tools",
            c,
            extra("[sync.harness.claude-code]\nallowed_tools = [\"Read\"]"),
            "claude-code",
            "/settings/sync/allowed_tools",
            json!(["Read"]),
        ),
        change(
            "sync.harness.<id>.denied_tools",
            c,
            extra("[sync.harness.claude-code]\ndenied_tools = [\"Bash\"]"),
            "claude-code",
            "/settings/sync/denied_tools",
            json!(["Bash"]),
        ),
        change(
            "sync.harness.<id>.hooks",
            c,
            extra("[sync.harness.claude-code.hooks]\nStop = []"),
            "claude-code",
            "/settings/sync/harness_hooks",
            json!({"Stop": []}),
        ),
        change(
            "sync.harness.<id>.settings",
            c,
            extra("[sync.harness.claude-code.settings]\nmodel = \"x\""),
            "claude-code",
            "/settings/sync/settings",
            json!({"model": "x"}),
        ),
        change(
            "sync.harness.<id>.variant.<name>.allowed_tools",
            c,
            extra("[sync.harness.claude-code.variant.main]\nallowed_tools = [\"Read\"]"),
            "claude-code",
            "/settings/sync/allowed_tools",
            json!(["Read"]),
        ),
        change(
            "sync.harness.<id>.variant.<name>.denied_tools",
            c,
            extra("[sync.harness.claude-code.variant.main]\ndenied_tools = [\"Bash\"]"),
            "claude-code",
            "/settings/sync/denied_tools",
            json!(["Bash"]),
        ),
        change(
            "sync.harness.<id>.variant.<name>.hooks",
            c,
            extra("[sync.harness.claude-code.variant.main.hooks]\nStop = []"),
            "claude-code",
            "/settings/sync/harness_hooks",
            json!({"Stop": []}),
        ),
        change(
            "sync.harness.<id>.variant.<name>.settings",
            c,
            extra("[sync.harness.claude-code.variant.main.settings]\nmodel = \"x\""),
            "claude-code",
            "/settings/sync/settings",
            json!({"model": "x"}),
        ),
    ];
    let covered: BTreeSet<&str> = cases.iter().map(|case| case.label).collect();
    assert_eq!(
        covered,
        documented_answer_settings()
            .iter()
            .map(String::as_str)
            .collect(),
        "every setting docs/contract.md classifies `answer`, and only those, has a case here"
    );
    for case in cases {
        let before = case.before.answer_settings();
        let after = case.after.answer_settings();
        assert_ne!(
            before, after,
            "{} left answer_settings unchanged",
            case.label
        );
        assert_eq!(
            candidate(&after, case.harness).pointer(case.pointer),
            Some(&case.value),
            "{}: the effective value in {after:#}",
            case.label
        );
    }
}

/// The exact projection: `model` beside `settings`, an `extends`-inherited
/// value and a variant's override each at its effective value, every unset
/// setting at its built-in effect, and the candidates deduplicated and in
/// canonical order whatever the chain's order.
#[test]
fn answer_settings_reports_each_candidate_s_effective_values_in_canonical_order() {
    let parent = r#"
        system = "inherited system"
        mode = "plan"
        [harness.codex]
        model = "gpt-parent"
        args = ["-c", "from=parent"]
        [harness.codex.variant.work]
        billing = "api-key"
        [harness.codex.variant.home]
        billing = "subscription"
        [harness.codex.variant.spare]
        billing = "api-key"
    "#;
    let child = r#"
        harnesses = ["codex:work", "claude-code", "codex:home", "codex:spare", "claude-code"]
        [harness.codex.variant.work]
        model = "gpt-work"
        reasoning = "high"
        [harness.codex.variant.home]
        env = { HOME_ONLY = "1" }
    "#;
    let settings = |args: Value, reasoning: Value, plugins: bool| {
        let mut settings = json!({
            "allowed_tools": [],
            "args": args,
            "auto_compact_tokens": null,
            "load_mcp": true,
            "load_skills": true,
            "mode": "plan",
            "output_format": null,
            "reasoning": reasoning,
            "replace_system": false,
            "schema_file": null,
            "sync": {
                "allowed_tools": [],
                "denied_tools": [],
                "harness_hooks": null,
                "hooks": [],
                "settings": null,
            },
            "system": "inherited system",
            "tool_set": null,
        });
        if plugins {
            settings["apps"] = json!(false);
            settings["plugins"] = json!(false);
        }
        settings
    };
    let codex_args = json!(["-c", "from=parent"]);
    assert_eq!(
        answer_settings(parent, child),
        json!({"candidates": [
            {"harness": "claude-code", "model": null, "settings": settings(json!([]), Value::Null, false)},
            // `home` and `spare` differ only by routing: one candidate, with
            // the model and args both inherit from the parent's harness table.
            {"harness": "codex", "model": "gpt-parent", "settings": settings(codex_args.clone(), Value::Null, true)},
            {"harness": "codex", "model": "gpt-work", "settings": settings(codex_args, json!("high"), true)},
        ]})
    );
}

/// The selection rules: `all = true` and no selection at all both reach every
/// registry harness minus `exclude`, and a `models` list multiplies each
/// harness by every model in it.
#[test]
fn answer_settings_candidates_follow_the_selection_and_the_models_fan_out() {
    let harnesses = |settings: &Value| -> Vec<(String, Value)> {
        settings["candidates"]
            .as_array()
            .expect("candidates")
            .iter()
            .map(|c| {
                (
                    c["harness"].as_str().unwrap().to_string(),
                    c["model"].clone(),
                )
            })
            .collect()
    };
    let registry: Vec<(String, Value)> = [
        "claude-code",
        "codex",
        "copilot",
        "crush",
        "cursor",
        "goose",
        "opencode",
        "qwen",
    ]
    .iter()
    .filter(|id| **id != "goose")
    .map(|id| (id.to_string(), json!("m")))
    .collect();
    for child in [
        "all = true\nexclude = [\"goose\"]\nmodel = \"m\"\n",
        "exclude = [\"goose\"]\nmodel = \"m\"\n",
    ] {
        assert_eq!(harnesses(&answer_settings("", child)), registry, "{child}");
    }

    let fan_out = answer_settings(
        "",
        "harnesses = [\"codex\", \"claude-code\"]\nmodels = [\"b\", \"a\"]\n",
    );
    assert_eq!(
        harnesses(&fan_out),
        vec![
            ("claude-code".to_string(), json!("a")),
            ("claude-code".to_string(), json!("b")),
            ("codex".to_string(), json!("a")),
            ("codex".to_string(), json!("b")),
        ]
    );
}

/// `--format text` is the same view it was before the projection existed.
#[test]
fn the_text_view_does_not_show_answer_settings() {
    let dir = ScratchDir::new("answer-settings-text").expect("scratch directory");
    let config = dir.join("oneharness.toml");
    std::fs::write(&config, "harnesses = [\"codex\"]\nmodel = \"m\"\n").expect("write config");
    let mut cmd = Command::new(oneharness_bin());
    for (key, _) in std::env::vars() {
        if key.starts_with("ONEHARNESS_") {
            cmd.env_remove(key);
        }
    }
    let output = cmd
        .env("ONEHARNESS_CONFIG", dir.join("none.toml"))
        .args(["config", "--format", "text", "--config"])
        .arg(&config)
        .output()
        .expect("run oneharness config");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && text.contains("model: m ("),
        "{text}"
    );
    assert!(
        !text.contains("answer_settings") && !text.contains("candidates"),
        "{text}"
    );
}

/// A sealed selection (`domain`) projects the billing twins it resolves to,
/// not the chain entries as written: the twin's own settings are what a
/// sealed run is asked with.
#[test]
fn a_sealed_selection_projects_the_twins_it_resolves_to() {
    let dir = ScratchDir::new("answer-settings-domain").expect("scratch directory");
    let parent = format!(
        r#"
        harnesses = ["codex:personal"]
        [domains.synthetic]
        root = '{}'
        key = {{ file = '{}' }}
        billing = "api-key"
        [harness.codex]
        model = "m"
        [harness.codex.variant.personal]
        billing = "subscription"
        [harness.codex.variant.cleared]
        billing = "api-key"
        cleared_domains = ["synthetic"]
        reasoning = "high"
        "#,
        dir.join("private").display(),
        dir.join("key").display()
    );
    let unsealed = answer_settings(&parent, "");
    let sealed = answer_settings(&parent, "domain = \"synthetic\"\n");
    assert_eq!(
        candidate(&unsealed, "codex").pointer("/settings/reasoning"),
        Some(&Value::Null)
    );
    assert_eq!(
        candidate(&sealed, "codex").pointer("/settings/reasoning"),
        Some(&json!("high")),
        "{sealed:#}"
    );
}

/// A `[[sync.hooks]]` entry reaches the candidates its `harnesses` filter
/// names (all of them without one), and is reported without the filter,
/// which only routes it.
#[test]
fn a_sync_hook_reaches_only_the_candidates_its_filter_names() {
    let settings = Child {
        extra: "[[sync.hooks]]\ncommand = \"claude-only\"\nharnesses = [\"claude-code\"]\n\
                [[sync.hooks]]\ncommand = \"everywhere\"\n",
        ..Child::default()
    }
    .answer_settings();
    let hook = |command: &str| json!({"command": command, "harnesses": null, "matcher": null, "timeout": null, "plugin_name": null});
    assert_eq!(
        candidate(&settings, "claude-code").pointer("/settings/sync/hooks"),
        Some(&json!([hook("claude-only"), hook("everywhere")]))
    );
    assert_eq!(
        candidate(&settings, "codex").pointer("/settings/sync/hooks"),
        Some(&json!([hook("everywhere")]))
    );
}

/// A sealed `all` reaches every registry harness, `exclude` notwithstanding,
/// as a sealed run does; where the domain has no twin for them, the
/// projection keeps the unresolved candidates rather than dropping any.
#[test]
fn a_sealed_all_keeps_every_registry_harness_it_cannot_resolve() {
    let dir = ScratchDir::new("answer-settings-sealed-all").expect("scratch directory");
    let parent = format!(
        "all = true\nexclude = [\"goose\"]\ndomain = \"synthetic\"\n\
         [domains.synthetic]\nroot = '{}'\nkey = {{ file = '{}' }}\n",
        dir.join("private").display(),
        dir.join("key").display()
    );
    let sealed = answer_settings(&parent, "");
    let harnesses: Vec<&str> = sealed["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .map(|c| c["harness"].as_str().expect("a harness id"))
        .collect();
    assert_eq!(
        harnesses,
        [
            "claude-code",
            "codex",
            "copilot",
            "crush",
            "cursor",
            "goose",
            "opencode",
            "qwen"
        ]
    );
}
