/* Generated from oneharness. Do not edit. */

/**
 * How a harness accepts an out-of-band interrupt for an in-flight turn.
 *
 * Registry data on [`crate::domain::harness::HarnessSpec::control`], sourced
 * from a live interrupt against the real CLI — never guessed. `None` there
 * means `oneharness interrupt` is a loud usage error for the harness, never a
 * silent no-op: a supervisor that is told "ok" while the turn keeps running is
 * worse off than one told the lever does not exist.
 */
export type ControlShape =
  "claude-control-request" | "codex-app-server" | "opencode-http" | "acp-cancel" | "crush-http";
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
 * The `oneharness list` output contract.
 */
export interface ListReport {
  harnesses: HarnessInfo[];
  schema_version: string;
  [k: string]: unknown;
}
/**
 * Everything the registry declares about one harness.
 */
export interface HarnessInfo {
  /**
   * How `run --control` + `oneharness interrupt` abort an in-flight turn on
   * this harness (the mechanism id), or `null` when it has no out-of-band
   * turn control at all — in which case `--control` is a loud usage error for
   * it, never a socket that reports success while the turn keeps running.
   */
  control: ControlShape | null;
  default_bin: string;
  display: string;
  /**
   * The argv oneharness would build, with placeholders, so the adapter's
   * shape is visible without running anything.
   */
  example_command: string[];
  /**
   * Whether a forked run reuses the parent session's prompt-cache prefix, so a
   * fork-based `--batch-strategy min-tokens` run actually reduces tokens. `true`
   * only for Claude Code today; `false` (incl. OpenCode, whose fork re-sends the
   * prefix cold) means `min-tokens` only orders the calls (no saving).
   */
  fork_reuses_cache: boolean;
  id: string;
  install_hint: string;
  /**
   * The input-rewrite verdict shape `oneharness mock <id>` speaks for this
   * harness (`claude-nested`, `crush-flat`, `opencode-shim`); `null` when
   * the harness has no verified rewrite — a rewrite rule for it is then a
   * loud usage error (see the README mock support matrix).
   */
  mock_rewrite: string | null;
  /**
   * The approval modes (`--mode`) this harness can express, each with its
   * headless behavior. Modes not listed are unsupported for the harness.
   */
  modes: ModeInfo[];
  output_format: OutputFormat;
  /**
   * Whether `run --session <name>` is supported — a uniform, caller-owned
   * handle oneharness maps to the harness's native session id. `true` only for
   * harnesses that expose a session id headlessly; `false` means `--session` is
   * a loud usage error (there is no id to bind a name to).
   */
  session_capable: boolean;
  /**
   * Whether the unified allow/deny rule lists and hooks table can be synced
   * into that file (see the README support matrix).
   */
  supports_allowed_tools: boolean;
  /**
   * Whether `auto_compact_tokens` reaches this harness's own compaction
   * knob. Every `supports_*` flag below is read from the translation table
   * ([`crate::domain::lean::TRANSLATIONS`]): `false` means a run asking for
   * the setting carries a diagnostic (or, for images, refuses the harness).
   */
  supports_auto_compact: boolean;
  /**
   * Whether a result's `calls` can carry per-call usage.
   */
  supports_call_usage: boolean;
  /**
   * Whether `oneharness compact` can compact this harness's sessions.
   */
  supports_compact_now: boolean;
  supports_denied_tools: boolean;
  /**
   * Whether `run --resume <session> --fork` is supported — branching a new
   * session from the resumed one. `false` means it resumes linearly only.
   */
  supports_fork: boolean;
  supports_hooks: boolean;
  /**
   * Whether `images` reach the model as images.
   */
  supports_images: boolean;
  /**
   * Whether `load_mcp = false` loads no MCP server.
   */
  supports_mcp_off: boolean;
  /**
   * Whether `oneharness mock <id>` can express a pre-tool *deny* for this
   * harness (the same protocol `oneharness gate` speaks).
   */
  supports_mock_deny: boolean;
  /**
   * Whether `run --schema` is delivered through a native structured-output
   * flag for this harness (Claude Code's `--json-schema`, codex's
   * `--output-schema` for a schema strict mode accepts). `false` means the
   * portable prompt-based path is used — structured output works either way;
   * oneharness always validates and retries. Read from the lean table's
   * `schema` entry.
   */
  supports_native_schema: boolean;
  /**
   * Whether every user prompt is delivered off the argv (piped to the
   * harness's stdin) so it never trips the OS argument ceiling (`E2BIG`).
   */
  supports_prompt_stdin: boolean;
  /**
   * Whether `run --reasoning <effort>` can be delivered on the argv for this
   * harness (Claude Code's `--effort`, Codex's `model_reasoning_effort`).
   * `false` means it has no headless reasoning flag — a reasoning request is
   * then a loud usage error (effort is provider/model config there).
   */
  supports_reasoning: boolean;
  /**
   * Whether `replace_system` replaces this harness's own system prompt
   * with the run's system text. `false`: a run asking for it is refused for
   * this harness (`unsupported_input`), never handed the text to append.
   * Added in report schema `0.16`.
   */
  supports_replace_system: boolean;
  /**
   * Whether a run's `required_skills` can be delivered into this
   * harness's context. `false`: a run naming any is refused for this
   * harness (`unsupported_input`). Added in report schema `0.17`.
   */
  supports_required_skills: boolean;
  /**
   * Whether `run --resume <session>` is supported for this harness.
   */
  supports_resume: boolean;
  /**
   * Whether a run-level `allowed_tools` (outside `[sync]`) is applied to
   * one run on this harness, through per-run flags or a per-run overlay
   * that is removed when the run ends. `false`: the harness withholds it,
   * runs as it would with none, and the run's `diagnostics` say why.
   * Added in report schema `0.15`.
   */
  supports_run_allowed_tools: boolean;
  /**
   * Whether `load_skills = false` loads no skills list.
   */
  supports_skills_off: boolean;
  /**
   * Whether supplied system text is delivered off the argv via a file
   * flag (Claude Code's `--append-system-prompt-file`). `false` does not mean a
   * system is unhandled — for a harness whose system rides the prompt it
   * travels on stdin with the prompt; see the README large-prompt matrix.
   */
  supports_system_file: boolean;
  /**
   * Whether `tool_set` loads exactly the named classes (`false` for codex,
   * which applies it in part and says so).
   */
  supports_tool_set: boolean;
  /**
   * The project-scoped config file `oneharness sync` writes for this
   * harness; `null` when it has none (sync settings are then rejected).
   */
  sync_file: string | null;
  variants: VariantInfo[];
  [k: string]: unknown;
}
/**
 * One supported approval mode for a harness, with its headless behavior. A
 * [`PermissionMode`] absent from a harness's array is unsupported for it (a
 * `--mode` request would be refused).
 */
export interface ModeInfo {
  /**
   * `"clean"` (never blocks headless) or `"hangs"` (would block on an
   * approval prompt; refused without `--permit-prompts`).
   */
  headless: "clean" | "hangs";
  mode: PermissionMode;
  [k: string]: unknown;
}
/**
 * One configured identity of a harness — a `[harness.<id>.variant.<name>]`
 * table, resolved the way a run would resolve it.
 */
export interface VariantInfo {
  args: string[];
  bin: string | null;
  env_file: string | null;
  env_from: {
    [k: string]: string;
  };
  env_keys: string[];
  harness_id: string;
  model: string | null;
  name: string;
  unset_env: string[];
  [k: string]: unknown;
}
