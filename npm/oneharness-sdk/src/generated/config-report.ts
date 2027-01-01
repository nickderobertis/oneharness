/* Generated from oneharness-core. Do not edit. */

/**
 * The unified approval mode, from least to most autonomy. A harness may not
 * support every value (see [`crate::domain::harness::HarnessSpec::mode`]); the
 * command layer refuses an unsupported one before spawning, never silently
 * downgrading it.
 */
export type PermissionMode = "read-only" | "plan" | "default" | "edit" | "auto" | "bypass";
/**
 * How a harness emits its result, which decides how `text` is extracted.
 *
 * Also accepted as a CLI value (`--output-format`, parsed in the `oneharness`
 * binary) and a config-file value (`output_format`, via `Deserialize`). The
 * CLI parsing lives in the binary so this core crate stays free of `clap`.
 */
export type OutputFormat = "text" | "json" | "stream-json";
/**
 * The lifecycle event a normalized hook fires on — the `event` of a
 * `[[sync.hooks]]` entry.
 */
export type HookEvent = "pre-tool" | "post-tool" | "user-prompt" | "user-answer" | "turn-end";
/**
 * A harness-agnostic class of built-in tool a turn may load (`tool_set`).
 */
export type ToolClass = "shell" | "read";
/**
 * Billing identity required by a confidentiality policy.
 */
export type Billing = "api-key" | "subscription";
export type CacheInput =
  | string
  | {
      path_from: string;
    };
export type DomainKeyDeclaration =
  | {
      keyring: KeyringDeclaration;
    }
  | {
      file: string;
    }
  | {
      file_from: string;
    };
/**
 * A domain's `network` setting.
 */
export type DomainNetwork = "none" | "open";
/**
 * Where a controlled (`--control`) Codex dispatch's turn runs: the
 * `app_server` key of `[harness.codex]` and `[harness.codex.variant.<name>]`.
 *
 * Resolved variant, then harness, then [`AppServerMode::Shared`] on every
 * platform, apart from `args` exactly as `plugins` is
 * ([`FileConfig::app_server_for`]). Accepted only for `codex`.
 */
export type AppServerMode = "shared" | "per-dispatch";
/**
 * How the selected harnesses are run. Accepted as a CLI value (`--run-mode`,
 * parsed in the `oneharness` binary) and a config-file value (`run_mode`, via
 * `Deserialize`); the CLI parsing lives in the binary so this core crate stays
 * free of `clap`.
 */
export type RunMode = "parallel" | "fallback";

/**
 * The `oneharness config` report as printed: the fully layered configuration
 * with the provenance of every value, and beside it `answer_settings`, the
 * settings that can change each reachable candidate's answer.
 */
export interface ConfigReport {
  all: Field2;
  allowed_tools: Field3;
  answer_settings: AnswerSettings;
  auto_compact_tokens: Field5;
  bypass: Field2;
  /**
   * The files consulted, in layering order (user first, project last).
   */
  config_files: string[];
  domain: Field;
  domain_replacements: DomainReplacement[];
  domains: {
    [k: string]: DomainDeclaration;
  };
  /**
   * Per-key provenance for the top-level `[env]`.
   */
  env: {
    [k: string]: Field;
  };
  exclude: Field3;
  /**
   * Per-harness overrides, with per-field provenance.
   */
  harness: {
    [k: string]: HarnessReport;
  };
  harnesses: Field3;
  history: Field2;
  history_dir: Field;
  history_file_changes: Field2;
  /**
   * Per-key provenance for history labels.
   */
  history_labels: {
    [k: string]: Field;
  };
  history_pointer_file: Field;
  load_mcp: Field2;
  load_skills: Field2;
  max_parallel: Field9;
  mode: Field4;
  model: Field;
  models: Field31;
  output_format: Field7;
  reasoning: Field1;
  replace_system: Field2;
  require_available: Field2;
  run_mode: Field10;
  schema_file: Field;
  schema_max_retries: Field8;
  schema_version: string;
  server_overloaded_max_retries: Field8;
  stream: Field21;
  sync: SyncPolicyReport;
  system: Field;
  timeout: Field5;
  tool_set: Field6;
  [k: string]: unknown;
}
/**
 * One resolved field in the `oneharness config` report: the effective value
 * plus where it came from (a config file path, or [`DEFAULT_SOURCE`]). Both
 * are `null` when the field is unset everywhere and has no built-in default.
 */
export interface Field2 {
  source: string | null;
  value: boolean | null;
  [k: string]: unknown;
}
/**
 * One resolved field in the `oneharness config` report: the effective value
 * plus where it came from (a config file path, or [`DEFAULT_SOURCE`]). Both
 * are `null` when the field is unset everywhere and has no built-in default.
 */
export interface Field3 {
  source: string | null;
  value: string[] | null;
  [k: string]: unknown;
}
/**
 * The effective settings that can change each reachable candidate's
 * answer, with no provenance ([`crate::domain::answer_settings`]).
 */
export interface AnswerSettings {
  candidates: AnswerCandidate[];
  [k: string]: unknown;
}
/**
 * One candidate a run can reach: a harness, the model it is asked with, and
 * every other setting that can change its answer. `model` stands beside
 * `settings` so a consumer can choose whether a model change counts by
 * dropping one field.
 */
export interface AnswerCandidate {
  /**
   * The registry id (`codex`, `claude-code`), never a variant's name: an
   * identity's label is routing. Always a [`harness::HarnessSpec::id`].
   */
  harness: string;
  model: string | null;
  settings: CandidateSettings;
  [k: string]: unknown;
}
/**
 * The effective value of each answer-affecting setting for one candidate,
 * with no source.
 */
export interface CandidateSettings {
  allowed_tools: string[];
  apps?: boolean | undefined;
  args: string[];
  auto_compact_tokens: number | null;
  load_mcp: boolean;
  load_skills: boolean;
  mode: PermissionMode;
  output_format: OutputFormat | null;
  plugins?: boolean | undefined;
  reasoning: string | null;
  replace_system: boolean;
  schema_file: string | null;
  sync: SyncAnswerSettings;
  system: string | null;
  tool_set: ToolClass[] | null;
  [k: string]: unknown;
}
/**
 * The `[sync]` policy `oneharness sync` writes for this candidate's harness,
 * which then governs every run of it in the project.
 */
export interface SyncAnswerSettings {
  allowed_tools: string[];
  denied_tools: string[];
  /**
   * The verbatim `[sync.harness.<id>].hooks` table, if any.
   */
  harness_hooks: {
    [k: string]: unknown;
  } | null;
  /**
   * The `[[sync.hooks]]` entries that reach this harness, in config order,
   * each without its `harnesses` filter (which only routes it here).
   */
  hooks: HookEntry[];
  /**
   * The verbatim `[sync.harness.<id>].settings` table, if any.
   */
  settings: {
    [k: string]: unknown;
  } | null;
  [k: string]: unknown;
}
/**
 * One `[[sync.hooks]]` entry: a command installed into each targeted harness on
 * one lifecycle [`HookEvent`] — a pre-tool gate unless `event` names another.
 * The `command` may contain `{harness}`, replaced with the harness id when the
 * hook is built (so one entry can route `mygate hook {harness}` to every CLI).
 *
 * Non-exhaustive so a field added later is no break: build one with
 * `HookEntry { command, ..Default::default() }` inside this crate, or parse it.
 */
export interface HookEntry {
  /**
   * The command the harness runs on `event`. `{harness}` is substituted with
   * the harness id. Required and non-empty.
   */
  command: string;
  /**
   * The event the command fires on. Absent means `pre-tool`, which renders
   * exactly as an entry did before this field existed; a harness with no
   * native hook for the event installs nothing for the entry and `sync`
   * reports it under `unsupported_hooks`.
   */
  event?: HookEvent | null | undefined;
  /**
   * Restrict this entry to these harness ids; absent means every harness
   * being synced.
   */
  harnesses: string[] | null;
  /**
   * Tool-name matcher in the harness's dialect (most read it as a regex);
   * applied to every targeted harness as written. Absent means match-all.
   * Refused beside `user-prompt`, `user-answer` and `turn-end`, whose matcher
   * oneharness chooses.
   */
  matcher: string | null;
  /**
   * Identity for plugin-delivered harnesses (Goose, OpenCode) and Copilot's
   * per-owner file, so two tools' hooks never collide. Defaults to
   * `oneharness`.
   */
  plugin_name: string | null;
  /**
   * Timeout in seconds, for the harnesses whose hook schema carries one
   * (Goose, Crush); ignored by the others.
   */
  timeout: number | null;
}
/**
 * One resolved field in the `oneharness config` report: the effective value
 * plus where it came from (a config file path, or [`DEFAULT_SOURCE`]). Both
 * are `null` when the field is unset everywhere and has no built-in default.
 */
export interface Field5 {
  source: string | null;
  value: number | null;
  [k: string]: unknown;
}
/**
 * One resolved field in the `oneharness config` report: the effective value
 * plus where it came from (a config file path, or [`DEFAULT_SOURCE`]). Both
 * are `null` when the field is unset everywhere and has no built-in default.
 */
export interface Field {
  source: string | null;
  value: string | null;
  [k: string]: unknown;
}
export interface DomainReplacement {
  original: string;
  resolved: string;
  [k: string]: unknown;
}
export interface DomainDeclaration {
  billing: Billing | null;
  export: {
    [k: string]: ExportCheck[];
  };
  /**
   * Shared domain files, by name ([`DOMAIN_FILE_NAME_PATTERN`]), kept
   * encrypted in the domain store and materialized in each live area.
   */
  files?: string[] | undefined;
  /**
   * A billing per harness id, beating `billing` for that harness. Naming
   * Cursor here is what switches it on in the domain; a chain in a domain
   * that does not name it passes over it.
   */
  harness_billing?: {
    [k: string]: Billing;
  } | undefined;
  key: DomainKeyDeclaration;
  /**
   * How far a sealed run's tool commands reach the network: absent or
   * `none`, no host; `open`, any host, for each harness whose own sandbox
   * can open its network (see `docs/confidentiality-domains.md`).
   */
  network?: DomainNetwork | null | undefined;
  protect: string[];
  root: string | null;
  root_from: string | null;
  /**
   * Absolute skill directories, each copied whole into every sealed run's
   * fresh harness configuration directory (`<config dir>/skills/<name>/`).
   */
  skills?: string[] | undefined;
}
export interface ExportCheck {
  cache_inputs: CacheInput[];
  cacheable: boolean;
  command: string[];
  name: string;
  timeout_secs: number;
}
export interface KeyringDeclaration {
  account: string;
  service: string;
}
/**
 * One harness's `[harness.<id>]` overrides, with provenance.
 */
export interface HarnessReport {
  allowed_tools: Field3;
  /**
   * The resolved `analytics` (`false` by default), present only for `codex`.
   */
  analytics?: Field2 | null | undefined;
  /**
   * The resolved `app_server` (`"shared"` by default), present only for
   * `codex`.
   */
  app_server?: Field12 | null | undefined;
  /**
   * The resolved `apps` opt-in (`false` by default), present only for
   * `codex`.
   */
  apps?: Field2 | null | undefined;
  args: Field3;
  bin: Field;
  env: {
    [k: string]: Field;
  };
  model: Field;
  /**
   * The resolved `model_catalog_refresh_seconds` (`3600` by default),
   * present only for `codex`.
   */
  model_catalog_refresh_seconds?: Field5 | null | undefined;
  /**
   * The resolved plugins opt-in (`false` by default), present only for a
   * harness with a plugins feature (`codex`).
   */
  plugins?: Field2 | null | undefined;
  reasoning: Field;
  /**
   * The resolved `shared_model_catalog` (`true` by default), present only
   * for `codex`.
   */
  shared_model_catalog?: Field2 | null | undefined;
  /**
   * The resolved `skip_git_repo_check` (`false` by default), present only
   * for `codex`.
   */
  skip_git_repo_check?: Field2 | null | undefined;
  variant: {
    [k: string]: VariantReport;
  };
  [k: string]: unknown;
}
/**
 * One resolved field in the `oneharness config` report: the effective value
 * plus where it came from (a config file path, or [`DEFAULT_SOURCE`]). Both
 * are `null` when the field is unset everywhere and has no built-in default.
 */
export interface Field12 {
  source: string | null;
  value: AppServerMode | null;
  [k: string]: unknown;
}
export interface VariantReport {
  allowed_tools: Field3;
  /**
   * The `analytics` a launch of this variant resolves to: the variant's own,
   * else its harness's, else `false`. Present only for `codex`.
   */
  analytics?: Field2 | null | undefined;
  /**
   * The `app_server` a launch of this variant resolves to: the variant's
   * own, else its harness's, else `"shared"`. Present only for `codex`.
   */
  app_server?: Field12 | null | undefined;
  /**
   * The apps opt-in a launch of this variant resolves to: the variant's
   * own, else its harness's, else `false`. Present only for `codex`.
   */
  apps?: Field2 | null | undefined;
  args: Field3;
  billing: Field13;
  bin: Field;
  cleared_domains: Field3;
  env: {
    [k: string]: Field;
  };
  env_file: Field;
  env_from: {
    [k: string]: Field;
  };
  model: Field;
  /**
   * The `model_catalog_refresh_seconds` a launch of this variant resolves
   * to: the variant's own, else its harness's, else `3600`. Present only for
   * `codex`.
   */
  model_catalog_refresh_seconds?: Field5 | null | undefined;
  /**
   * The plugins opt-in a launch of this variant resolves to: the variant's
   * own, else its harness's, else `false`. Present only for a harness with
   * a plugins feature (`codex`).
   */
  plugins?: Field2 | null | undefined;
  reasoning: Field;
  /**
   * The `shared_model_catalog` a launch of this variant resolves to: the
   * variant's own, else its harness's, else `true`. Present only for `codex`.
   */
  shared_model_catalog?: Field2 | null | undefined;
  /**
   * The `skip_git_repo_check` a launch of this variant resolves to: the
   * variant's own, else its harness's, else `false`. Present only for
   * `codex`.
   */
  skip_git_repo_check?: Field2 | null | undefined;
  unset_env: Field3;
  [k: string]: unknown;
}
/**
 * One resolved field in the `oneharness config` report: the effective value
 * plus where it came from (a config file path, or [`DEFAULT_SOURCE`]). Both
 * are `null` when the field is unset everywhere and has no built-in default.
 */
export interface Field13 {
  source: string | null;
  value: Billing | null;
  [k: string]: unknown;
}
/**
 * One resolved field in the `oneharness config` report: the effective value
 * plus where it came from (a config file path, or [`DEFAULT_SOURCE`]). Both
 * are `null` when the field is unset everywhere and has no built-in default.
 */
export interface Field9 {
  source: string | null;
  value: number | null;
  [k: string]: unknown;
}
/**
 * The configured `mode`, if any. Unset when only the legacy `bypass` field
 * (or neither) is set — the effective mode then derives from `bypass`.
 */
export interface Field4 {
  source: string | null;
  value: PermissionMode | null;
  [k: string]: unknown;
}
/**
 * One resolved field in the `oneharness config` report: the effective value
 * plus where it came from (a config file path, or [`DEFAULT_SOURCE`]). Both
 * are `null` when the field is unset everywhere and has no built-in default.
 */
export interface Field31 {
  source: string | null;
  value: string[] | null;
  [k: string]: unknown;
}
/**
 * One resolved field in the `oneharness config` report: the effective value
 * plus where it came from (a config file path, or [`DEFAULT_SOURCE`]). Both
 * are `null` when the field is unset everywhere and has no built-in default.
 */
export interface Field7 {
  source: string | null;
  value: OutputFormat | null;
  [k: string]: unknown;
}
/**
 * One resolved field in the `oneharness config` report: the effective value
 * plus where it came from (a config file path, or [`DEFAULT_SOURCE`]). Both
 * are `null` when the field is unset everywhere and has no built-in default.
 */
export interface Field1 {
  source: string | null;
  value: string | null;
  [k: string]: unknown;
}
/**
 * The effective run mode: a configured value, else `fallback` (the
 * built-in default, attributed to [`DEFAULT_SOURCE`]) — the report says what
 * a run would do, so an unset mode is never shown as `null`.
 */
export interface Field10 {
  source: string | null;
  value: RunMode | null;
  [k: string]: unknown;
}
/**
 * One resolved field in the `oneharness config` report: the effective value
 * plus where it came from (a config file path, or [`DEFAULT_SOURCE`]). Both
 * are `null` when the field is unset everywhere and has no built-in default.
 */
export interface Field8 {
  source: string | null;
  value: number | null;
  [k: string]: unknown;
}
/**
 * One resolved field in the `oneharness config` report: the effective value
 * plus where it came from (a config file path, or [`DEFAULT_SOURCE`]). Both
 * are `null` when the field is unset everywhere and has no built-in default.
 */
export interface Field21 {
  source: string | null;
  value: boolean | null;
  [k: string]: unknown;
}
/**
 * The `[sync]` section, mirroring the file's shape, each value with its
 * provenance: what `oneharness sync` writes into each harness's files.
 */
export interface SyncPolicyReport {
  allowed_tools: Field3;
  denied_tools: Field3;
  /**
   * Per-harness sync policy (`[sync.harness.<id>]`), with provenance,
   * keyed by the registry's id.
   */
  harness: {
    [k: string]: SyncHarnessPolicyReport;
  };
  hooks: Field11;
  [k: string]: unknown;
}
/**
 * One harness's `[sync.harness.<id>]` policy, with provenance.
 */
export interface SyncHarnessPolicyReport {
  allowed_tools: Field3;
  denied_tools: Field3;
  hooks: {
    [k: string]: unknown;
  };
  settings: {
    [k: string]: unknown;
  };
  variant: {
    [k: string]: SyncVariantPolicyReport;
  };
  [k: string]: unknown;
}
/**
 * One variant's `[sync.harness.<id>.variant.<name>]` policy, with provenance.
 */
export interface SyncVariantPolicyReport {
  allowed_tools: Field3;
  denied_tools: Field3;
  hooks: {
    [k: string]: unknown;
  };
  settings: {
    [k: string]: unknown;
  };
  [k: string]: unknown;
}
/**
 * One resolved field in the `oneharness config` report: the effective value
 * plus where it came from (a config file path, or [`DEFAULT_SOURCE`]). Both
 * are `null` when the field is unset everywhere and has no built-in default.
 */
export interface Field11 {
  source: string | null;
  value: HookEntry[] | null;
  [k: string]: unknown;
}
/**
 * One resolved field in the `oneharness config` report: the effective value
 * plus where it came from (a config file path, or [`DEFAULT_SOURCE`]). Both
 * are `null` when the field is unset everywhere and has no built-in default.
 */
export interface Field6 {
  source: string | null;
  value: ToolClass[] | null;
  [k: string]: unknown;
}
