/* Generated from oneharness-core. Do not edit. */

/**
 * How a batch of same-prefix prompts is scheduled across the parallel runner.
 * Also accepted as a CLI value (`--batch-strategy`, parsed in the `oneharness`
 * binary) — the parsing lives there so this core crate stays free of `clap`.
 */
export type BatchStrategy = "speed" | "min-tokens";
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
 * How the selected harnesses are run. Accepted as a CLI value (`--run-mode`,
 * parsed in the `oneharness` binary) and a config-file value (`run_mode`, via
 * `Deserialize`); the CLI parsing lives in the binary so this core crate stays
 * free of `clap`.
 */
export type RunMode = "parallel" | "fallback";
/**
 * A harness-agnostic class of built-in tool a turn may load (`tool_set`).
 */
export type ToolClass = "shell" | "read";

/**
 * Options accepted by `OneHarness.run()` in the published Node SDK.
 *
 * Unknown fields are rejected because the SDK cannot forward an option it does
 * not understand. This differs deliberately from output contracts, whose Zod
 * schemas preserve unknown fields for forward compatibility.
 */
export interface RunOptions {
  /**
   * Run against every supported harness.
   */
  all?: boolean | undefined;
  /**
   * Compact a session's context once it reaches this many tokens (a
   * positive integer), through each harness's own knob.
   */
  autoCompactTokens?: number | undefined;
  /**
   * Further prompts, making this a **batch**: one harness fanned over each
   * prompt, sharing the cacheable `system`/model prefix. Combined order is
   * `prompt`, then these, then `promptFiles` — the CLI's own order.
   */
  batchPrompts?: readonly string[] | undefined;
  batchStrategy?: BatchStrategy | undefined;
  bins?: {
    [k: string]: string;
  } | undefined;
  /**
   * Load configuration from exactly these files, in order, skipping
   * user/project discovery; each later file overrides the earlier ones.
   */
  config?: readonly string[] | undefined;
  /**
   * Open the out-of-band turn-control socket, so a separate `interrupt()`
   * can abort the in-flight turn without killing this run.
   */
  control?: boolean | undefined;
  cwd?: string | undefined;
  env?: {
    [k: string]: string;
  } | undefined;
  events?: boolean | undefined;
  /**
   * Harness id(s) to drop from an all-harness run.
   */
  exclude?: readonly string[] | undefined;
  fork?: boolean | undefined;
  harnesses?: readonly string[] | undefined;
  history?: boolean | undefined;
  historyDir?: string | undefined;
  historyLabels?: HistoryLabels | undefined;
  historyName?: string | undefined;
  /**
   * The run's pointer file: with history on, every harness run this run
   * begins appends one `HistoryPointer` line here saying where its session
   * went (see `historyPointers()`), the store itself staying where
   * `historyDir` puts it. An empty path is refused rather than read as
   * unset — leave the option out to name no file.
   */
  historyPointerFile?: string | undefined;
  /**
   * Image files attached to the prompt as images the model sees.
   */
  images?: readonly string[] | undefined;
  /**
   * Maximum harnesses (or, in a batch, prompts) to run concurrently.
   */
  maxParallel?: number | undefined;
  /**
   * Replace these selected harnesses' provider processes with oneharness's
   * deterministic `MOCK_*`-scripted responder.
   */
  mockHarnesses?: readonly string[] | undefined;
  /**
   * Mock/spy the selected harnesses' tool calls for this run only.
   */
  mockRules?: string | undefined;
  mode?: PermissionMode | undefined;
  models?: readonly string[] | undefined;
  /**
   * Ignore every configuration file and `ONEHARNESS_*` override. `true`
   * beside a non-empty `config` is refused before anything runs.
   */
  noConfig?: boolean | undefined;
  /**
   * Do NOT record history for this run, overriding config or the
   * `ONEHARNESS_HISTORY` environment override.
   */
  noHistory?: boolean | undefined;
  /**
   * Load no MCP server or MCP tool.
   */
  noMcp?: boolean | undefined;
  /**
   * Load no skills list.
   */
  noSkills?: boolean | undefined;
  /**
   * Write each harness's raw stdout/stderr under this directory.
   */
  outputDir?: string | undefined;
  outputFormat?: OutputFormat | undefined;
  /**
   * Extra arguments appended verbatim to each harness command, after `--`.
   */
  passthrough?: readonly string[] | undefined;
  /**
   * Silence the warning that the chosen mode may block on an approval prompt.
   */
  permitPrompts?: boolean | undefined;
  /**
   * Build and report each command without executing it.
   */
  printCommand?: boolean | undefined;
  /**
   * The user message sent to the selected harnesses.
   */
  prompt: string;
  /**
   * Files each holding one whole prompt, or `-` for stdin.
   */
  promptFiles?: readonly string[] | undefined;
  reasoning?: string | undefined;
  /**
   * Make the system text replace each harness's own system prompt instead
   * of being appended to it (Claude Code `--system-prompt-file`, Codex
   * `model_instructions_file`, Qwen `QWEN_SYSTEM_MD`). A harness with no
   * replacing knob is refused for the run (`unsupported_input`).
   */
  replaceSystem?: boolean | undefined;
  /**
   * Treat a not-installed harness as a failure.
   */
  requireAvailable?: boolean | undefined;
  /**
   * Repository skills, by name, delivered into every candidate's context
   * in this order and recorded in each result's `skills`. Each is found
   * from `cwd` upward to the repository root (`.agents/skills/NAME/SKILL.md`,
   * then `.claude/skills/NAME/SKILL.md`); one not found refuses the run.
   */
  requireSkills?: readonly string[] | undefined;
  resume?: string | undefined;
  runMode?: RunMode | undefined;
  /**
   * Constrain each harness's final answer to this JSON Schema file.
   */
  schema?: string | undefined;
  /**
   * Max retries when a response fails schema validation.
   */
  schemaMaxRetries?: number | undefined;
  /**
   * Max retries for a zero-work Codex server-overloaded refusal.
   */
  serverOverloadedMaxRetries?: number | undefined;
  session?: string | undefined;
  /**
   * Directory the `session` store lives in.
   */
  sessionDir?: string | undefined;
  /**
   * Append one JSONL record per observed tool call to this file.
   */
  spyFile?: string | undefined;
  system?: string | undefined;
  /**
   * Read the system prompt from a file — the counterpart to `system` for a
   * value too large to pass on the argv.
   */
  systemFile?: string | undefined;
  timeoutSeconds?: number | undefined;
  /**
   * Load only these built-in tool classes; every other built-in tool is
   * not loaded. At least one: each class is sent as its own `--tool-set`,
   * so an empty array would send nothing at all and is refused rather than
   * silently loading the harness's own tools.
   *
   * @minItems 1
   */
  toolSet?: readonly ToolClass[] | undefined;
}
export interface HistoryLabels {
  [k: string]: string;
}
