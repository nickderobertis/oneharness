/* Generated from oneharness Rust JSON Schemas. Do not edit. */

import { z } from "zod";
import type { CompactOptions } from "./compact-options.js";
import type { CompactOutcome, CompactStatus } from "./compact-outcome.js";
import type { ConfigOptions } from "./config-options.js";
import type {
  AnswerCandidate,
  AnswerSettings,
  AppServerMode,
  CandidateSettings,
  ConfigReport,
  DomainReplacement,
  Field,
  Field10,
  Field11,
  Field12,
  Field13,
  Field2,
  Field3,
  Field4,
  Field5,
  Field6,
  Field7,
  Field8,
  Field9,
  HarnessReport,
  HookEntry,
  HookEvent,
  SyncAnswerSettings,
  SyncHarnessPolicyReport,
  SyncPolicyReport,
  SyncVariantPolicyReport,
  VariantReport,
} from "./config-report.js";
import type {
  ActionEvent,
  AppServerReport,
  BatchReport,
  CodexReindex,
  CodexReindexReason,
  ControlEvent,
  ControlReason,
  ControlReport,
  ControlVerb,
  Diagnostic,
  ExecutionTelemetry,
  FailureKind,
  FallThrough,
  FallThroughReason,
  FallbackReport,
  OverlayTimings,
  RunReport,
  RunResult,
  RunWork,
  SessionReport,
  Setting,
  SkillDelivery,
  Status,
  TimingSource,
  ToolCallStatus,
  ToolCategory,
  TurnStartup,
  Usage,
  UtcInstant,
} from "./contracts.js";
import type { DetectOptions } from "./detect-options.js";
import type { DetectInfo, DetectReport } from "./detection.js";
import type { AuditOutcome, AuditRecord, DomainAudit } from "./domain-audit.js";
import type {
  Billing,
  CacheInput,
  DomainDeclaration,
  DomainKeyDeclaration,
  DomainNetwork,
  ExportCheck,
  KeyringDeclaration,
} from "./domain-declaration.js";
import type { DomainExportOptions } from "./domain-export-options.js";
import type { DomainHistoryLookup } from "./domain-history-lookup.js";
import type { DomainInitReport } from "./domain-init-report.js";
import type { DomainOptions } from "./domain-options.js";
import type { DomainPutOptions, DomainPutSource } from "./domain-put-options.js";
import type { CheckOutcome, CheckVerdict, ExportOutcome, ExportVerdict } from "./export-verdict.js";
import type { GateOptions } from "./gate-options.js";
import type { HistoryRecord } from "./history.js";
import type { HistoryClearOptions } from "./history-clear-options.js";
import type { HistoryClearDryRun, HistoryClearRemoved, HistoryClearReport } from "./history-clear-report.js";
import type { HistoryLine } from "./history-line.js";
import type { HistoryList, HistorySessionSummary } from "./history-list.js";
import type { HistoryListOptions } from "./history-list-options.js";
import type { HistoryLookup, HistoryLookupByLast, HistoryLookupBySession, HistoryWindow } from "./history-lookup.js";
import type { HistoryMigrateOptions } from "./history-migrate-options.js";
import type { HistoryMigrateReport, MigrationSummary } from "./history-migrate-report.js";
import type { HistoryPointer, HistoryPointers } from "./history-pointers.js";
import type { HistoryPointersOptions } from "./history-pointers-options.js";
import type { HistoryReindexOptions } from "./history-reindex-options.js";
import type { HistoryReindexReport, SegmentReindexSummary, UnreadableSessionFile } from "./history-reindex-report.js";
import type { HistoryShowEntries, HistoryShowEntry, IncompleteHistoryRun } from "./history-show-entries.js";
import type { HistoryEventLine, HistoryStreamEnvelope } from "./history-stream-envelope.js";
import type { HistoryWatchOptions } from "./history-watch-options.js";
import type { InitOptions } from "./init-options.js";
import type { InterruptOptions } from "./interrupt-options.js";
import type { InterruptResponse } from "./interrupt-response.js";
import type { MockOptions } from "./mock-options.js";
import type { HistoryLabels, OutputFormat, PermissionMode, RunMode, RunOptions, ToolClass } from "./options.js";
import type { HarnessInfo, ListReport, ModeInfo, VariantInfo } from "./registry.js";
import type { RunStreamEnvelope } from "./run-stream-envelope.js";
import type { SessionContext } from "./session-context.js";
import type { SessionContextOptions } from "./session-context-options.js";
import type { SyncOptions } from "./sync-options.js";
import type {
  FileStatus,
  HookFileResult,
  RuleChange,
  RuleList,
  SyncReport,
  SyncResult,
  SyncStatus,
  UnmappedRule,
  UnsupportedHook,
} from "./sync-report.js";
import type { UsageOptions } from "./usage-options.js";
import type {
  AuthMode,
  QuotaAmount,
  QuotaCounters,
  QuotaUnit,
  ResetCredit,
  ResetCreditsUnknown,
  UnavailableReason,
  UnknownReason,
  UsageAvailability,
  UsageIdentity,
  UsageReport,
  UsageWindow,
  WindowUsage,
  Windows,
} from "./usage-report.js";

export type AbsolutePath = ControlReport["socket"];
export type BatchStrategy = BatchReport["strategy"];
export type ContextStatus = SessionContext["status"];
export type ControlShape = ControlReport["mechanism"];
export type IdentitySelector = UsageIdentity["selector"];
export type IncompleteRunType = IncompleteHistoryRun["type"];
export type ModeHeadless = ModeInfo["headless"];
export type ResetCredits = UsageIdentity["reset_credits"];
export type SessionPhase = SessionReport["phase"];
export type UsedPercent = number;

export const AbsolutePathSchema: z.ZodType<AbsolutePath> = z.string();

export const ActionEventSchema: z.ZodType<ActionEvent> = z.looseObject({
  category: z.union([z.lazy(() => ToolCategorySchema), z.null()]).optional(),
  chars: z.union([z.int().gte(0), z.null()]).optional(),
  duration_ms: z.union([z.int().gte(0), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  finished_at: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  index: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
  input: z.unknown().optional(),
  kind: z.string().refine((value) => value !== undefined, { message: "Required" }),
  name: z.union([z.string(), z.null()]).optional(),
  output: z.union([z.string(), z.null()]).optional(),
  started_at: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  status: z
    .union([z.lazy(() => ToolCallStatusSchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  timing_source: z.union([z.lazy(() => TimingSourceSchema), z.null()]).optional(),
  tool_call_id: z.union([z.string(), z.null()]).optional(),
});

export const AnswerCandidateSchema: z.ZodType<AnswerCandidate> = z.looseObject({
  harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
  model: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  settings: z.lazy(() => CandidateSettingsSchema).refine((value) => value !== undefined, { message: "Required" }),
});

export const AnswerSettingsSchema: z.ZodType<AnswerSettings> = z.looseObject({
  candidates: z
    .array(z.lazy(() => AnswerCandidateSchema))
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const AppServerModeSchema: z.ZodType<AppServerMode> = z.union([z.literal("shared"), z.literal("per-dispatch")]);

export const AppServerReportSchema: z.ZodType<AppServerReport> = z.looseObject({
  pid: z
    .int()
    .gte(1)
    .refine((value) => value !== undefined, { message: "Required" }),
  pool_key: z
    .string()
    .min(1)
    .regex(new RegExp("^[A-Za-z0-9_-]+$", "u"))
    .refine((value) => [...value].length <= 128, { message: "Too long: expected at most 128 characters" })
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const AuditOutcomeSchema: z.ZodType<AuditOutcome> = z.union([z.literal("permitted"), z.literal("refused")]);

export const AuditRecordSchema: z.ZodType<AuditRecord> = z.strictObject({
  at: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
  membership: z.union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()]).optional(),
  outcome: z.union([z.lazy(() => AuditOutcomeSchema), z.null()]).optional(),
  pid: z
    .int()
    .gte(1)
    .refine((value) => value !== undefined, { message: "Required" }),
  reader: z.string().refine((value) => value !== undefined, { message: "Required" }),
  ref: z
    .string()
    .regex(new RegExp("^[a-z0-9-]+:[A-Za-z0-9_-]+/[A-Za-z0-9_-]+(?![\\s\\S])", "u"))
    .refine((value) => value !== undefined, { message: "Required" }),
  run_id: z
    .union([
      z
        .string()
        .min(36)
        .regex(
          new RegExp("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$", "u"),
        )
        .refine((value) => [...value].length <= 36, { message: "Too long: expected at most 36 characters" }),
      z.null(),
    ])
    .optional(),
  session: z
    .union([
      z
        .string()
        .min(1)
        .refine((value) => [...value].length <= 128, { message: "Too long: expected at most 128 characters" })
        .refine((value) => !new RegExp("[\\u0000-\\u001f\\u007f-\\u009f]", "u").test(value), {
          message: "Invalid string: must not contain [\\u0000-\\u001f\\u007f-\\u009f]",
        }),
      z.null(),
    ])
    .optional(),
});

export const AuthModeSchema: z.ZodType<AuthMode> = z.union([
  z.literal("subscription"),
  z.literal("api_key"),
  z.literal("unknown"),
]);

export const BatchReportSchema: z.ZodType<BatchReport> = z.looseObject({
  forked: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  prompt_count: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
  strategy: z.lazy(() => BatchStrategySchema).refine((value) => value !== undefined, { message: "Required" }),
});

export const BatchStrategySchema: z.ZodType<BatchStrategy> = z.union([z.literal("speed"), z.literal("min-tokens")]);

export const BillingSchema: z.ZodType<Billing> = z.union([z.literal("api-key"), z.literal("subscription")]);

export const CacheInputSchema: z.ZodType<CacheInput> = z.union([
  z.string(),
  z.strictObject({
    path_from: z.string().refine((value) => value !== undefined, { message: "Required" }),
  }),
]);

export const CandidateSettingsSchema: z.ZodType<CandidateSettings> = z.looseObject({
  allowed_tools: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  apps: z.boolean().optional(),
  args: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  auto_compact_tokens: z
    .union([z.int().gte(1), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  load_mcp: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  load_skills: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  mode: z.lazy(() => PermissionModeSchema).refine((value) => value !== undefined, { message: "Required" }),
  output_format: z
    .union([z.lazy(() => OutputFormatSchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  plugins: z.boolean().optional(),
  reasoning: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  replace_system: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  schema_file: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  sync: z.lazy(() => SyncAnswerSettingsSchema).refine((value) => value !== undefined, { message: "Required" }),
  system: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  tool_set: z
    .union([z.array(z.lazy(() => ToolClassSchema)), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const CheckOutcomeSchema: z.ZodType<CheckOutcome> = z.union([
  z.union([z.literal("pass"), z.literal("fail")]),
  z.literal("error"),
]);

export const CheckVerdictSchema: z.ZodType<CheckVerdict> = z.strictObject({
  name: z.string().refine((value) => value !== undefined, { message: "Required" }),
  verdict: z.lazy(() => CheckOutcomeSchema).refine((value) => value !== undefined, { message: "Required" }),
});

export const CodexReindexSchema: z.ZodType<CodexReindex> = z.looseObject({
  detail: z.union([z.string(), z.null()]).optional(),
  real_index_bytes: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
  reason: z.lazy(() => CodexReindexReasonSchema).refine((value) => value !== undefined, { message: "Required" }),
});

export const CodexReindexReasonSchema: z.ZodType<CodexReindexReason> = z.union([
  z.literal("helper_ended"),
  z.literal("helper_error"),
  z.literal("helper_timeout"),
  z.literal("seed_unusable"),
]);

export const CompactOptionsSchema: z.ZodType<CompactOptions> = z.strictObject({
  bins: z.record(z.string(), z.string()).optional(),
  config: z.array(z.string()).optional(),
  cwd: z.string().optional(),
  env: z.record(z.string(), z.string()).optional(),
  harness: z.string().optional(),
  model: z.string().optional(),
  noConfig: z.boolean().optional(),
  session: z
    .string()
    .min(1)
    .refine((value) => value !== undefined, { message: "Required" }),
  sessionDir: z.string().optional(),
  timeoutSeconds: z.int().gte(0).optional(),
});

export const CompactOutcomeSchema: z.ZodType<CompactOutcome> = z.looseObject({
  context_tokens_after: z
    .union([z.int().gte(0), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  context_tokens_before: z
    .union([z.int().gte(0), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  error: z.union([z.string(), z.null()]).optional(),
  harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
  schema_version: z.string().refine((value) => value !== undefined, { message: "Required" }),
  session: z.string().refine((value) => value !== undefined, { message: "Required" }),
  status: z.lazy(() => CompactStatusSchema).refine((value) => value !== undefined, { message: "Required" }),
  token: z.union([z.string(), z.null()]).optional(),
  usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
});

export const CompactStatusSchema: z.ZodType<CompactStatus> = z.union([
  z.literal("completed"),
  z.literal("cancelled"),
  z.literal("unsupported"),
  z.literal("failed"),
]);

export const ConfigOptionsSchema: z.ZodType<ConfigOptions> = z.strictObject({
  config: z.array(z.string()).optional(),
  cwd: z.string().optional(),
  noConfig: z.boolean().optional(),
});

export const ConfigReportSchema: z.ZodType<ConfigReport> = z.looseObject({
  all: z.lazy(() => Field2Schema).refine((value) => value !== undefined, { message: "Required" }),
  allowed_tools: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
  answer_settings: z.lazy(() => AnswerSettingsSchema).refine((value) => value !== undefined, { message: "Required" }),
  auto_compact_tokens: z.lazy(() => Field5Schema).refine((value) => value !== undefined, { message: "Required" }),
  bypass: z.lazy(() => Field2Schema).refine((value) => value !== undefined, { message: "Required" }),
  config_files: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  domain: z.lazy(() => FieldSchema).refine((value) => value !== undefined, { message: "Required" }),
  domain_replacements: z
    .array(z.lazy(() => DomainReplacementSchema))
    .refine((value) => value !== undefined, { message: "Required" }),
  domains: z
    .record(
      z.string(),
      z.lazy(() => DomainDeclarationSchema),
    )
    .refine((value) => value !== undefined, { message: "Required" }),
  env: z
    .record(
      z.string(),
      z.lazy(() => FieldSchema),
    )
    .refine((value) => value !== undefined, { message: "Required" }),
  exclude: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
  harness: z
    .record(
      z.string(),
      z.lazy(() => HarnessReportSchema),
    )
    .refine((value) => value !== undefined, { message: "Required" }),
  harnesses: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
  history: z.lazy(() => Field2Schema).refine((value) => value !== undefined, { message: "Required" }),
  history_dir: z.lazy(() => FieldSchema).refine((value) => value !== undefined, { message: "Required" }),
  history_file_changes: z.lazy(() => Field2Schema).refine((value) => value !== undefined, { message: "Required" }),
  history_labels: z
    .record(
      z.string(),
      z.lazy(() => FieldSchema),
    )
    .refine((value) => value !== undefined, { message: "Required" }),
  history_pointer_file: z.lazy(() => FieldSchema).refine((value) => value !== undefined, { message: "Required" }),
  load_mcp: z.lazy(() => Field2Schema).refine((value) => value !== undefined, { message: "Required" }),
  load_skills: z.lazy(() => Field2Schema).refine((value) => value !== undefined, { message: "Required" }),
  max_parallel: z.lazy(() => Field9Schema).refine((value) => value !== undefined, { message: "Required" }),
  mode: z.lazy(() => Field4Schema).refine((value) => value !== undefined, { message: "Required" }),
  model: z.lazy(() => FieldSchema).refine((value) => value !== undefined, { message: "Required" }),
  models: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
  output_format: z.lazy(() => Field7Schema).refine((value) => value !== undefined, { message: "Required" }),
  reasoning: z.lazy(() => FieldSchema).refine((value) => value !== undefined, { message: "Required" }),
  replace_system: z.lazy(() => Field2Schema).refine((value) => value !== undefined, { message: "Required" }),
  require_available: z.lazy(() => Field2Schema).refine((value) => value !== undefined, { message: "Required" }),
  run_mode: z.lazy(() => Field10Schema).refine((value) => value !== undefined, { message: "Required" }),
  schema_file: z.lazy(() => FieldSchema).refine((value) => value !== undefined, { message: "Required" }),
  schema_max_retries: z.lazy(() => Field8Schema).refine((value) => value !== undefined, { message: "Required" }),
  schema_version: z.string().refine((value) => value !== undefined, { message: "Required" }),
  server_overloaded_max_retries: z
    .lazy(() => Field8Schema)
    .refine((value) => value !== undefined, { message: "Required" }),
  stream: z.lazy(() => Field2Schema).refine((value) => value !== undefined, { message: "Required" }),
  sync: z.lazy(() => SyncPolicyReportSchema).refine((value) => value !== undefined, { message: "Required" }),
  system: z.lazy(() => FieldSchema).refine((value) => value !== undefined, { message: "Required" }),
  timeout: z.lazy(() => Field5Schema).refine((value) => value !== undefined, { message: "Required" }),
  tool_set: z.lazy(() => Field6Schema).refine((value) => value !== undefined, { message: "Required" }),
});

export const ContextStatusSchema: z.ZodType<ContextStatus> = z.union([
  z.literal("resumable"),
  z.literal("not-resumable"),
]);

export const ControlEventSchema: z.ZodType<ControlEvent> = z.union([
  z.looseObject({
    at: z.lazy(() => UtcInstantSchema).refine((value) => value !== undefined, { message: "Required" }),
    outcome: z.literal("served").refine((value) => value !== undefined, { message: "Required" }),
    redirected: z.boolean().optional(),
    verb: z.lazy(() => ControlVerbSchema).refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    at: z.lazy(() => UtcInstantSchema).refine((value) => value !== undefined, { message: "Required" }),
    outcome: z.literal("refused").refine((value) => value !== undefined, { message: "Required" }),
    reason: z.lazy(() => ControlReasonSchema).refine((value) => value !== undefined, { message: "Required" }),
    verb: z.lazy(() => ControlVerbSchema).refine((value) => value !== undefined, { message: "Required" }),
  }),
]);

export const ControlReasonSchema: z.ZodType<ControlReason> = z.union([
  z.literal("unsupported"),
  z.literal("no_active_turn"),
  z.literal("not_running"),
]);

export const ControlReportSchema: z.ZodType<ControlReport> = z.looseObject({
  app_server: z.union([z.lazy(() => AppServerReportSchema), z.null()]).optional(),
  interrupts: z.array(z.lazy(() => ControlEventSchema)).refine((value) => value !== undefined, { message: "Required" }),
  mechanism: z.lazy(() => ControlShapeSchema).refine((value) => value !== undefined, { message: "Required" }),
  socket: z.lazy(() => AbsolutePathSchema).refine((value) => value !== undefined, { message: "Required" }),
});

export const ControlShapeSchema: z.ZodType<ControlShape> = z.union([
  z.literal("claude-control-request"),
  z.literal("codex-app-server"),
  z.literal("opencode-http"),
  z.literal("acp-cancel"),
  z.literal("crush-http"),
]);

export const ControlVerbSchema: z.ZodType<ControlVerb> = z.literal("interrupt");

export const DetectInfoSchema: z.ZodType<DetectInfo> = z.looseObject({
  available: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  bin: z.string().refine((value) => value !== undefined, { message: "Required" }),
  id: z.string().refine((value) => value !== undefined, { message: "Required" }),
  path: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  version: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
});

export const DetectOptionsSchema: z.ZodType<DetectOptions> = z.strictObject({
  all: z.boolean().optional(),
  bins: z.record(z.string(), z.string()).optional(),
  config: z.array(z.string()).optional(),
  exclude: z.array(z.string()).optional(),
  harnesses: z.array(z.string()).optional(),
  noConfig: z.boolean().optional(),
  requireAvailable: z.boolean().optional(),
});

export const DetectReportSchema: z.ZodType<DetectReport> = z.looseObject({
  detected: z.array(z.lazy(() => DetectInfoSchema)).refine((value) => value !== undefined, { message: "Required" }),
  schema_version: z.string().refine((value) => value !== undefined, { message: "Required" }),
});

export const DiagnosticSchema: z.ZodType<Diagnostic> = z.looseObject({
  harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
  message: z.string().refine((value) => value !== undefined, { message: "Required" }),
  setting: z.lazy(() => SettingSchema).refine((value) => value !== undefined, { message: "Required" }),
});

export const DomainAuditSchema: z.ZodType<DomainAudit> = z.array(z.lazy(() => AuditRecordSchema));

export const DomainDeclarationSchema: z.ZodType<DomainDeclaration> = z.strictObject({
  billing: z
    .union([z.lazy(() => BillingSchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  export: z
    .record(z.string(), z.array(z.lazy(() => ExportCheckSchema)))
    .refine((value) => value !== undefined, { message: "Required" }),
  files: z.array(z.string()).optional(),
  harness_billing: z
    .record(
      z.string(),
      z.lazy(() => BillingSchema),
    )
    .optional(),
  key: z.lazy(() => DomainKeyDeclarationSchema).refine((value) => value !== undefined, { message: "Required" }),
  network: z.union([z.lazy(() => DomainNetworkSchema), z.null()]).optional(),
  protect: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  root: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  root_from: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  skills: z.array(z.string()).optional(),
});

export const DomainExportOptionsSchema: z.ZodType<DomainExportOptions> = z.strictObject({
  config: z.array(z.string()).optional(),
  content: z.unknown().refine((value) => value !== undefined, { message: "Required" }),
  domain: z
    .string()
    .regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u"))
    .refine((value) => value !== undefined, { message: "Required" }),
  historyIds: z.array(z.string().regex(new RegExp("^[A-Za-z0-9_-]+(?![\\s\\S])", "u"))).optional(),
  kind: z.string().refine((value) => value !== undefined, { message: "Required" }),
  liveHistory: z.boolean().optional(),
});

export const DomainHistoryLookupSchema: z.ZodType<DomainHistoryLookup> = z.strictObject({
  config: z.array(z.string()).optional(),
  domain: z
    .string()
    .regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u"))
    .refine((value) => value !== undefined, { message: "Required" }),
  session: z
    .string()
    .regex(new RegExp("^[A-Za-z0-9_-]+(?![\\s\\S])", "u"))
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const DomainInitReportSchema: z.ZodType<DomainInitReport> = z.looseObject({
  domain: z
    .string()
    .regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u"))
    .refine((value) => value !== undefined, { message: "Required" }),
  initialized: z.literal(true).refine((value) => value !== undefined, { message: "Required" }),
});

export const DomainKeyDeclarationSchema: z.ZodType<DomainKeyDeclaration> = z.union([
  z.strictObject({
    keyring: z.lazy(() => KeyringDeclarationSchema).refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.strictObject({
    file: z.string().refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.strictObject({
    file_from: z.string().refine((value) => value !== undefined, { message: "Required" }),
  }),
]);

export const DomainNetworkSchema: z.ZodType<DomainNetwork> = z.union([z.literal("none"), z.literal("open")]);

export const DomainOptionsSchema: z.ZodType<DomainOptions> = z.strictObject({
  config: z.array(z.string()).optional(),
  name: z
    .string()
    .regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u"))
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const DomainPutOptionsSchema: z.ZodType<DomainPutOptions> = z.strictObject({
  config: z.array(z.string()).optional(),
  file: z
    .string()
    .min(1)
    .refine((value) => value !== undefined, { message: "Required" }),
  name: z
    .string()
    .regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u"))
    .refine((value) => value !== undefined, { message: "Required" }),
  source: z.lazy(() => DomainPutSourceSchema).refine((value) => value !== undefined, { message: "Required" }),
});

export const DomainPutSourceSchema: z.ZodType<DomainPutSource> = z.union([
  z.strictObject({
    kind: z.literal("path").refine((value) => value !== undefined, { message: "Required" }),
    path: z
      .string()
      .min(1)
      .refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.strictObject({
    input: z.string().refine((value) => value !== undefined, { message: "Required" }),
    kind: z.literal("stdin").refine((value) => value !== undefined, { message: "Required" }),
  }),
]);

export const DomainReplacementSchema: z.ZodType<DomainReplacement> = z.looseObject({
  original: z.string().refine((value) => value !== undefined, { message: "Required" }),
  resolved: z.string().refine((value) => value !== undefined, { message: "Required" }),
});

export const ExecutionTelemetrySchema: z.ZodType<ExecutionTelemetry> = z.union([
  z.looseObject({
    finished_at: z
      .union([
        z
          .string()
          .min(24)
          .regex(
            new RegExp(
              "^\\d{4}-(0[1-9]|1[0-2])-(0[1-9]|[12]\\d|3[01])T([01]\\d|2[0-3]):[0-5]\\d:([0-5]\\d|60)\\.\\d{3}Z$",
              "u",
            ),
          )
          .refine((value) => [...value].length <= 24, { message: "Too long: expected at most 24 characters" }),
        z.null(),
      ])
      .refine((value) => value !== undefined, { message: "Required" }),
    model_ms: z.union([z.int().gte(0), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
    source: z.literal("provider_measured").refine((value) => value !== undefined, { message: "Required" }),
    started_at: z
      .string()
      .min(24)
      .regex(
        new RegExp(
          "^\\d{4}-(0[1-9]|1[0-2])-(0[1-9]|[12]\\d|3[01])T([01]\\d|2[0-3]):[0-5]\\d:([0-5]\\d|60)\\.\\d{3}Z$",
          "u",
        ),
      )
      .refine((value) => [...value].length <= 24, { message: "Too long: expected at most 24 characters" })
      .refine((value) => value !== undefined, { message: "Required" }),
    time_to_first_token_ms: z
      .union([z.int().gte(0), z.null()])
      .refine((value) => value !== undefined, { message: "Required" }),
    tool_ms: z.union([z.int().gte(0), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    source: z.literal("partial_invocation").refine((value) => value !== undefined, { message: "Required" }),
    started_at: z.string().refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    source: z.literal("stdout_observed").refine((value) => value !== undefined, { message: "Required" }),
    tool_ms: z
      .int()
      .gte(0)
      .refine((value) => value !== undefined, { message: "Required" }),
  }),
]);

export const ExportCheckSchema: z.ZodType<ExportCheck> = z.strictObject({
  cache_inputs: z.array(z.lazy(() => CacheInputSchema)).refine((value) => value !== undefined, { message: "Required" }),
  cacheable: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  command: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  name: z.string().refine((value) => value !== undefined, { message: "Required" }),
  timeout_secs: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const ExportOutcomeSchema: z.ZodType<ExportOutcome> = z.union([z.literal("pass"), z.literal("fail")]);

export const ExportVerdictSchema: z.ZodType<ExportVerdict> = z.strictObject({
  checks: z.array(z.lazy(() => CheckVerdictSchema)).refine((value) => value !== undefined, { message: "Required" }),
  verdict: z.lazy(() => ExportOutcomeSchema).refine((value) => value !== undefined, { message: "Required" }),
});

export const FailureKindSchema: z.ZodType<FailureKind> = z.union([
  z.literal("billing"),
  z.literal("sandbox"),
  z.literal("auth"),
  z.literal("rate_limit"),
  z.literal("model_not_found"),
  z.literal("quota"),
  z.literal("session_not_found"),
  z.literal("tool_deferred"),
  z.literal("untrusted_directory"),
  z.literal("input_too_large"),
  z.literal("model_mismatch"),
  z.literal("server_overloaded"),
  z.literal("app_server_lost"),
  z.literal("unsupported_input"),
]);

export const FallThroughSchema: z.ZodType<FallThrough> = z.looseObject({
  detail: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
  reason: z.lazy(() => FallThroughReasonSchema).refine((value) => value !== undefined, { message: "Required" }),
});

export const FallThroughReasonSchema: z.ZodType<FallThroughReason> = z.union([
  z.literal("not-installed"),
  z.literal("spawn-error"),
  z.literal("auth"),
  z.literal("quota"),
  z.literal("session-not-found"),
  z.literal("untrusted-directory"),
  z.literal("input-too-large"),
  z.literal("model-mismatch"),
  z.literal("model-not-found"),
  z.literal("rate-limit"),
  z.literal("server-overloaded"),
  z.literal("app-server-lost"),
  z.literal("unsupported-input"),
]);

export const FallbackReportSchema: z.ZodType<FallbackReport> = z.looseObject({
  fell_through: z
    .array(z.lazy(() => FallThroughSchema))
    .refine((value) => value !== undefined, { message: "Required" }),
  ran: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  stopped_without_work: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
});

export const FieldSchema: z.ZodType<Field> = z.looseObject({
  source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  value: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
});

export const Field10Schema: z.ZodType<Field10> = z.looseObject({
  source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  value: z
    .union([z.lazy(() => RunModeSchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const Field11Schema: z.ZodType<Field11> = z.looseObject({
  source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  value: z
    .union([z.array(z.lazy(() => HookEntrySchema)), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const Field12Schema: z.ZodType<Field12> = z.looseObject({
  source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  value: z
    .union([z.lazy(() => AppServerModeSchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const Field13Schema: z.ZodType<Field13> = z.looseObject({
  source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  value: z
    .union([z.lazy(() => BillingSchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const Field2Schema: z.ZodType<Field2> = z.looseObject({
  source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  value: z.union([z.boolean(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
});

export const Field3Schema: z.ZodType<Field3> = z.looseObject({
  source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  value: z.union([z.array(z.string()), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
});

export const Field4Schema: z.ZodType<Field4> = z.looseObject({
  source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  value: z
    .union([z.lazy(() => PermissionModeSchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const Field5Schema: z.ZodType<Field5> = z.looseObject({
  source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  value: z.union([z.int().gte(0), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
});

export const Field6Schema: z.ZodType<Field6> = z.looseObject({
  source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  value: z
    .union([z.array(z.lazy(() => ToolClassSchema)), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const Field7Schema: z.ZodType<Field7> = z.looseObject({
  source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  value: z
    .union([z.lazy(() => OutputFormatSchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const Field8Schema: z.ZodType<Field8> = z.looseObject({
  source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  value: z.union([z.int().gte(0), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
});

export const Field9Schema: z.ZodType<Field9> = z.looseObject({
  source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  value: z.union([z.int().gte(0), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
});

export const FileStatusSchema: z.ZodType<FileStatus> = z.union([
  z.literal("created"),
  z.literal("updated"),
  z.literal("unchanged"),
]);

export const GateOptionsSchema: z.ZodType<GateOptions> = z.strictObject({
  denyIfContains: z.string().optional(),
  event: z.string().refine((value) => value !== undefined, { message: "Required" }),
  harness: z
    .string()
    .min(1)
    .refine((value) => value !== undefined, { message: "Required" }),
  reason: z.string().optional(),
});

export const HarnessInfoSchema: z.ZodType<HarnessInfo> = z.looseObject({
  control: z
    .union([z.lazy(() => ControlShapeSchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  default_bin: z.string().refine((value) => value !== undefined, { message: "Required" }),
  display: z.string().refine((value) => value !== undefined, { message: "Required" }),
  example_command: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  fork_reuses_cache: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  id: z.string().refine((value) => value !== undefined, { message: "Required" }),
  install_hint: z.string().refine((value) => value !== undefined, { message: "Required" }),
  mock_rewrite: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  modes: z.array(z.lazy(() => ModeInfoSchema)).refine((value) => value !== undefined, { message: "Required" }),
  output_format: z.lazy(() => OutputFormatSchema).refine((value) => value !== undefined, { message: "Required" }),
  session_capable: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_allowed_tools: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_auto_compact: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_call_usage: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_compact_now: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_denied_tools: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_fork: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_hooks: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_images: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_mcp_off: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_mock_deny: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_native_schema: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_prompt_stdin: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_reasoning: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_replace_system: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_required_skills: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_resume: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_run_allowed_tools: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_skills_off: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_system_file: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  supports_tool_set: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  sync_file: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  variants: z.array(z.lazy(() => VariantInfoSchema)).refine((value) => value !== undefined, { message: "Required" }),
});

export const HarnessReportSchema: z.ZodType<HarnessReport> = z.looseObject({
  allowed_tools: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
  analytics: z.union([z.lazy(() => Field2Schema), z.null()]).optional(),
  app_server: z.union([z.lazy(() => Field12Schema), z.null()]).optional(),
  apps: z.union([z.lazy(() => Field2Schema), z.null()]).optional(),
  args: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
  bin: z.lazy(() => FieldSchema).refine((value) => value !== undefined, { message: "Required" }),
  env: z
    .record(
      z.string(),
      z.lazy(() => FieldSchema),
    )
    .refine((value) => value !== undefined, { message: "Required" }),
  model: z.lazy(() => FieldSchema).refine((value) => value !== undefined, { message: "Required" }),
  model_catalog_refresh_seconds: z.union([z.lazy(() => Field5Schema), z.null()]).optional(),
  plugins: z.union([z.lazy(() => Field2Schema), z.null()]).optional(),
  reasoning: z.lazy(() => FieldSchema).refine((value) => value !== undefined, { message: "Required" }),
  shared_model_catalog: z.union([z.lazy(() => Field2Schema), z.null()]).optional(),
  skip_git_repo_check: z.union([z.lazy(() => Field2Schema), z.null()]).optional(),
  variant: z
    .record(
      z.string(),
      z.lazy(() => VariantReportSchema),
    )
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const HistoryClearDryRunSchema: z.ZodType<HistoryClearDryRun> = z.looseObject({
  dry_run: z.literal(true).refine((value) => value !== undefined, { message: "Required" }),
  files: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  hint: z.string().refine((value) => value !== undefined, { message: "Required" }),
  would_remove: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const HistoryClearOptionsSchema: z.ZodType<HistoryClearOptions> = z.strictObject({
  allProjects: z.boolean().optional(),
  config: z.array(z.string()).optional(),
  historyDir: z.string().optional(),
  noConfig: z.boolean().optional(),
  project: z.string().optional(),
  yes: z.boolean().optional(),
});

export const HistoryClearRemovedSchema: z.ZodType<HistoryClearRemoved> = z.looseObject({
  dry_run: z.literal(false).refine((value) => value !== undefined, { message: "Required" }),
  files: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  removed: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const HistoryClearReportSchema: z.ZodType<HistoryClearReport> = z.union([
  z.lazy(() => HistoryClearRemovedSchema),
  z.lazy(() => HistoryClearDryRunSchema),
]);

export const HistoryEventLineSchema: z.ZodType<HistoryEventLine> = z.union([
  z.intersection(
    z.looseObject({
      event: z.lazy(() => ActionEventSchema).refine((value) => value !== undefined, { message: "Required" }),
      harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
      harness_id: z.union([z.string(), z.null()]).optional(),
      run_id: z
        .string()
        .min(36)
        .regex(
          new RegExp("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$", "u"),
        )
        .refine((value) => [...value].length <= 36, { message: "Too long: expected at most 36 characters" })
        .refine((value) => value !== undefined, { message: "Required" }),
      schema_version: z
        .union([
          z.literal("1.2"),
          z.literal("1.3"),
          z.literal("1.4"),
          z.literal("1.5"),
          z.literal("1.6"),
          z.literal("1.7"),
          z.literal("1.8"),
          z.literal("1.9"),
          z.literal("1.10"),
          z.literal("1.11"),
          z.literal("1.12"),
          z.literal("1.13"),
          z.literal("1.14"),
          z.literal("1.15"),
          z.literal("1.16"),
        ])
        .refine((value) => value !== undefined, { message: "Required" }),
      session_name: z
        .union([
          z
            .string()
            .min(1)
            .refine((value) => !new RegExp("[^a-z0-9-]|^-|-$|--", "u").test(value), {
              message: "Invalid string: must not contain [^a-z0-9-]|^-|-$|--",
            }),
          z.null(),
        ])
        .optional(),
      variant: z.union([z.string(), z.null()]).optional(),
    }),
    z.union([
      z.looseObject({
        schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
      }),
      z.looseObject({
        domain: z.null().optional(),
        event: z
          .looseObject({
            category: z.null().optional(),
            chars: z.null().optional(),
          })
          .optional(),
        events: z
          .union([
            z.array(
              z.looseObject({
                category: z.null().optional(),
                chars: z.null().optional(),
              }),
            ),
            z.null(),
          ])
          .optional(),
        text_chars: z.null().optional(),
      }),
    ]),
  ),
  z.intersection(
    z.looseObject({
      event: z
        .intersection(
          z.lazy(() => ActionEventSchema),
          z.looseObject({
            timing_source: z.never().optional(),
          }),
        )
        .refine((value) => value !== undefined, { message: "Required" }),
      harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
      harness_id: z.union([z.string(), z.null()]).optional(),
      run_id: z
        .string()
        .min(36)
        .regex(
          new RegExp("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$", "u"),
        )
        .refine((value) => [...value].length <= 36, { message: "Too long: expected at most 36 characters" })
        .refine((value) => value !== undefined, { message: "Required" }),
      schema_version: z
        .union([z.literal("1.0"), z.literal("1.1")])
        .refine((value) => value !== undefined, { message: "Required" }),
      session_name: z
        .union([
          z
            .string()
            .min(1)
            .refine((value) => !new RegExp("[^a-z0-9-]|^-|-$|--", "u").test(value), {
              message: "Invalid string: must not contain [^a-z0-9-]|^-|-$|--",
            }),
          z.null(),
        ])
        .optional(),
      variant: z.union([z.string(), z.null()]).optional(),
    }),
    z.union([
      z.looseObject({
        schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
      }),
      z.looseObject({
        domain: z.null().optional(),
        event: z
          .looseObject({
            category: z.null().optional(),
            chars: z.null().optional(),
          })
          .optional(),
        events: z
          .union([
            z.array(
              z.looseObject({
                category: z.null().optional(),
                chars: z.null().optional(),
              }),
            ),
            z.null(),
          ])
          .optional(),
        text_chars: z.null().optional(),
      }),
    ]),
  ),
]);

export const HistoryLabelsSchema: z.ZodType<HistoryLabels> = z.record(
  z
    .string()
    .regex(new RegExp("^[A-Za-z0-9]", "u"))
    .refine((value) => [...value].length <= 64, { message: "Too long: expected at most 64 characters" })
    .refine((value) => !new RegExp("[^A-Za-z0-9._-]", "u").test(value), {
      message: "Invalid string: must not contain [^A-Za-z0-9._-]",
    }),
  z
    .string()
    .min(1)
    .refine((value) => [...value].length <= 256, { message: "Too long: expected at most 256 characters" })
    .refine((value) => !new RegExp("[\\u0000-\\u001f\\u007f-\\u009f]", "u").test(value), {
      message: "Invalid string: must not contain [\\u0000-\\u001f\\u007f-\\u009f]",
    }),
);

export const HistoryLineSchema: z.ZodType<HistoryLine> = z.union([
  z.union([
    z.looseObject({
      domain: z.null().optional(),
      harness_id: z
        .string()
        .regex(
          new RegExp(
            "^(claude-code|codex|opencode|goose|qwen|crush|copilot|cursor)(:[A-Za-z0-9][A-Za-z0-9_-]{0,63})?$",
            "u",
          ),
        )
        .refine((value) => !new RegExp("[^A-Za-z0-9:_-]", "u").test(value), {
          message: "Invalid string: must not contain [^A-Za-z0-9:_-]",
        })
        .refine((value) => value !== undefined, { message: "Required" }),
      history_id: z
        .string()
        .min(36)
        .regex(
          new RegExp("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$", "u"),
        )
        .refine((value) => [...value].length <= 36, { message: "Too long: expected at most 36 characters" })
        .refine((value) => value !== undefined, { message: "Required" }),
      prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
      schema_version: z
        .union([z.literal("1.11"), z.literal("1.14")])
        .refine((value) => value !== undefined, { message: "Required" }),
      started: z.lazy(() => UtcInstantSchema).refine((value) => value !== undefined, { message: "Required" }),
      type: z.literal("run-started").refine((value) => value !== undefined, { message: "Required" }),
    }),
    z.looseObject({
      domain: z
        .string()
        .regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u"))
        .refine((value) => value !== undefined, { message: "Required" }),
      harness_id: z
        .string()
        .regex(
          new RegExp(
            "^(claude-code|codex|opencode|goose|qwen|crush|copilot|cursor)(:[A-Za-z0-9][A-Za-z0-9_-]{0,63})?$",
            "u",
          ),
        )
        .refine((value) => !new RegExp("[^A-Za-z0-9:_-]", "u").test(value), {
          message: "Invalid string: must not contain [^A-Za-z0-9:_-]",
        })
        .refine((value) => value !== undefined, { message: "Required" }),
      history_id: z
        .string()
        .min(36)
        .regex(
          new RegExp("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$", "u"),
        )
        .refine((value) => [...value].length <= 36, { message: "Too long: expected at most 36 characters" })
        .refine((value) => value !== undefined, { message: "Required" }),
      prompt: z.string().optional(),
      schema_version: z.literal("1.14").refine((value) => value !== undefined, { message: "Required" }),
      started: z.lazy(() => UtcInstantSchema).refine((value) => value !== undefined, { message: "Required" }),
      type: z.literal("run-started").refine((value) => value !== undefined, { message: "Required" }),
    }),
  ]),
  z.union([
    z.intersection(
      z.looseObject({
        event: z.lazy(() => ActionEventSchema).refine((value) => value !== undefined, { message: "Required" }),
        harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
        harness_id: z.union([z.string(), z.null()]).optional(),
        run_id: z
          .string()
          .min(36)
          .regex(
            new RegExp(
              "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
              "u",
            ),
          )
          .refine((value) => [...value].length <= 36, { message: "Too long: expected at most 36 characters" })
          .refine((value) => value !== undefined, { message: "Required" }),
        schema_version: z
          .union([
            z.literal("1.2"),
            z.literal("1.3"),
            z.literal("1.4"),
            z.literal("1.5"),
            z.literal("1.6"),
            z.literal("1.7"),
            z.literal("1.8"),
            z.literal("1.9"),
            z.literal("1.10"),
            z.literal("1.11"),
            z.literal("1.12"),
            z.literal("1.13"),
            z.literal("1.14"),
            z.literal("1.15"),
            z.literal("1.16"),
          ])
          .refine((value) => value !== undefined, { message: "Required" }),
        session_name: z
          .union([
            z
              .string()
              .min(1)
              .refine((value) => !new RegExp("[^a-z0-9-]|^-|-$|--", "u").test(value), {
                message: "Invalid string: must not contain [^a-z0-9-]|^-|-$|--",
              }),
            z.null(),
          ])
          .optional(),
        type: z.literal("event").refine((value) => value !== undefined, { message: "Required" }),
        variant: z.union([z.string(), z.null()]).optional(),
      }),
      z.union([
        z.looseObject({
          schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
        }),
        z.looseObject({
          domain: z.null().optional(),
          event: z
            .looseObject({
              category: z.null().optional(),
              chars: z.null().optional(),
            })
            .optional(),
          events: z
            .union([
              z.array(
                z.looseObject({
                  category: z.null().optional(),
                  chars: z.null().optional(),
                }),
              ),
              z.null(),
            ])
            .optional(),
          text_chars: z.null().optional(),
        }),
      ]),
    ),
    z.intersection(
      z.looseObject({
        event: z
          .intersection(
            z.lazy(() => ActionEventSchema),
            z.looseObject({
              timing_source: z.never().optional(),
            }),
          )
          .refine((value) => value !== undefined, { message: "Required" }),
        harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
        harness_id: z.union([z.string(), z.null()]).optional(),
        run_id: z
          .string()
          .min(36)
          .regex(
            new RegExp(
              "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
              "u",
            ),
          )
          .refine((value) => [...value].length <= 36, { message: "Too long: expected at most 36 characters" })
          .refine((value) => value !== undefined, { message: "Required" }),
        schema_version: z
          .union([z.literal("1.0"), z.literal("1.1")])
          .refine((value) => value !== undefined, { message: "Required" }),
        session_name: z
          .union([
            z
              .string()
              .min(1)
              .refine((value) => !new RegExp("[^a-z0-9-]|^-|-$|--", "u").test(value), {
                message: "Invalid string: must not contain [^a-z0-9-]|^-|-$|--",
              }),
            z.null(),
          ])
          .optional(),
        type: z.literal("event").refine((value) => value !== undefined, { message: "Required" }),
        variant: z.union([z.string(), z.null()]).optional(),
      }),
      z.union([
        z.looseObject({
          schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
        }),
        z.looseObject({
          domain: z.null().optional(),
          event: z
            .looseObject({
              category: z.null().optional(),
              chars: z.null().optional(),
            })
            .optional(),
          events: z
            .union([
              z.array(
                z.looseObject({
                  category: z.null().optional(),
                  chars: z.null().optional(),
                }),
              ),
              z.null(),
            ])
            .optional(),
          text_chars: z.null().optional(),
        }),
      ]),
    ),
  ]),
  z.intersection(
    z.intersection(
      z.intersection(
        z.intersection(
          z.intersection(
            z.intersection(
              z.intersection(
                z.union([
                  z.intersection(
                    z.looseObject({
                      domain: z
                        .union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()])
                        .optional(),
                      duration_ms: z
                        .int()
                        .gte(0)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      error: z
                        .union([
                          z
                            .string()
                            .min(1)
                            .refine((value) => [...value].length <= 2048, {
                              message: "Too long: expected at most 2048 characters",
                            }),
                          z.null(),
                        ])
                        .optional(),
                      exit_code: z
                        .union([z.int(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      failure_kind: z
                        .union([z.lazy(() => FailureKindSchema), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      finished_at: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      harness_id: z.union([z.string(), z.null()]).optional(),
                      history_id: z
                        .string()
                        .min(36)
                        .regex(
                          new RegExp(
                            "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
                            "u",
                          ),
                        )
                        .refine((value) => [...value].length <= 36, {
                          message: "Too long: expected at most 36 characters",
                        })
                        .refine((value) => value !== undefined, { message: "Required" }),
                      labels: z.lazy(() => HistoryLabelsSchema).optional(),
                      model: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      model_ms: z
                        .int()
                        .gte(0)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      name: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      observed_model: z.union([z.string(), z.null()]).optional(),
                      observed_tool_ms: z.never().optional(),
                      permission_mode: z
                        .lazy(() => PermissionModeSchema)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      project: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      schema_version: z
                        .union([
                          z.literal("1.0"),
                          z.literal("1.1"),
                          z.literal("1.2"),
                          z.literal("1.3"),
                          z.literal("1.4"),
                          z.literal("1.5"),
                          z.literal("1.6"),
                          z.literal("1.7"),
                          z.literal("1.8"),
                          z.literal("1.9"),
                          z.literal("1.10"),
                          z.literal("1.11"),
                          z.literal("1.12"),
                          z.literal("1.13"),
                          z.literal("1.14"),
                          z.literal("1.15"),
                          z.literal("1.16"),
                        ])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      session: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      session_id: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
                      started_at: z
                        .string()
                        .min(1)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
                      status: z
                        .union([z.literal("ok"), z.literal("nonzero")])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      text: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      text_chars: z.union([z.int().gte(0), z.null()]).optional(),
                      text_source: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      time_to_first_token_ms: z.union([z.int().gte(0), z.null()]).optional(),
                      timestamp: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      tool_ms: z
                        .int()
                        .gte(0)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      type: z.literal("run").refine((value) => value !== undefined, { message: "Required" }),
                      usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
                      variant: z.union([z.string(), z.null()]).optional(),
                      work: z.union([z.lazy(() => RunWorkSchema), z.null()]).optional(),
                    }),
                    z.union([
                      z.looseObject({
                        schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
                      }),
                      z.looseObject({
                        domain: z.null().optional(),
                        event: z
                          .looseObject({
                            category: z.null().optional(),
                            chars: z.null().optional(),
                          })
                          .optional(),
                        events: z
                          .union([
                            z.array(
                              z.looseObject({
                                category: z.null().optional(),
                                chars: z.null().optional(),
                              }),
                            ),
                            z.null(),
                          ])
                          .optional(),
                        text_chars: z.null().optional(),
                      }),
                    ]),
                  ),
                  z.intersection(
                    z.looseObject({
                      domain: z
                        .union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()])
                        .optional(),
                      duration_ms: z
                        .int()
                        .gte(0)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      error: z
                        .union([
                          z
                            .string()
                            .min(1)
                            .refine((value) => [...value].length <= 2048, {
                              message: "Too long: expected at most 2048 characters",
                            }),
                          z.null(),
                        ])
                        .optional(),
                      exit_code: z
                        .union([z.int(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      failure_kind: z
                        .union([z.lazy(() => FailureKindSchema), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      finished_at: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      harness_id: z.union([z.string(), z.null()]).optional(),
                      history_id: z
                        .string()
                        .min(36)
                        .regex(
                          new RegExp(
                            "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
                            "u",
                          ),
                        )
                        .refine((value) => [...value].length <= 36, {
                          message: "Too long: expected at most 36 characters",
                        })
                        .refine((value) => value !== undefined, { message: "Required" }),
                      labels: z.lazy(() => HistoryLabelsSchema).optional(),
                      model: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      model_ms: z
                        .int()
                        .gte(0)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      name: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      observed_model: z.union([z.string(), z.null()]).optional(),
                      observed_tool_ms: z.never().optional(),
                      permission_mode: z
                        .lazy(() => PermissionModeSchema)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      project: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      schema_version: z
                        .union([
                          z.literal("1.0"),
                          z.literal("1.1"),
                          z.literal("1.2"),
                          z.literal("1.3"),
                          z.literal("1.4"),
                          z.literal("1.5"),
                          z.literal("1.6"),
                          z.literal("1.7"),
                          z.literal("1.8"),
                          z.literal("1.9"),
                          z.literal("1.10"),
                          z.literal("1.11"),
                          z.literal("1.12"),
                          z.literal("1.13"),
                          z.literal("1.14"),
                          z.literal("1.15"),
                          z.literal("1.16"),
                        ])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      session: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      session_id: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
                      started_at: z
                        .string()
                        .min(1)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
                      status: z
                        .union([
                          z.literal("timeout"),
                          z.literal("cancelled"),
                          z.literal("spawn-error"),
                          z.literal("skipped"),
                          z.literal("planned"),
                        ])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      text: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      text_chars: z.union([z.int().gte(0), z.null()]).optional(),
                      text_source: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      time_to_first_token_ms: z.union([z.int().gte(0), z.null()]).optional(),
                      timestamp: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      tool_ms: z
                        .int()
                        .gte(0)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      type: z.literal("run").refine((value) => value !== undefined, { message: "Required" }),
                      usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
                      variant: z.union([z.string(), z.null()]).optional(),
                      work: z.union([z.lazy(() => RunWorkSchema), z.null()]).optional(),
                    }),
                    z.union([
                      z.looseObject({
                        schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
                      }),
                      z.looseObject({
                        domain: z.null().optional(),
                        event: z
                          .looseObject({
                            category: z.null().optional(),
                            chars: z.null().optional(),
                          })
                          .optional(),
                        events: z
                          .union([
                            z.array(
                              z.looseObject({
                                category: z.null().optional(),
                                chars: z.null().optional(),
                              }),
                            ),
                            z.null(),
                          ])
                          .optional(),
                        text_chars: z.null().optional(),
                      }),
                    ]),
                  ),
                  z.intersection(
                    z.looseObject({
                      domain: z
                        .union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()])
                        .optional(),
                      duration_ms: z
                        .int()
                        .gte(0)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      error: z
                        .union([
                          z
                            .string()
                            .min(1)
                            .refine((value) => [...value].length <= 2048, {
                              message: "Too long: expected at most 2048 characters",
                            }),
                          z.null(),
                        ])
                        .optional(),
                      exit_code: z
                        .union([z.int(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      failure_kind: z
                        .union([z.lazy(() => FailureKindSchema), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      finished_at: z.null().refine((value) => value !== undefined, { message: "Required" }),
                      harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      harness_id: z.union([z.string(), z.null()]).optional(),
                      history_id: z
                        .string()
                        .min(36)
                        .regex(
                          new RegExp(
                            "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
                            "u",
                          ),
                        )
                        .refine((value) => [...value].length <= 36, {
                          message: "Too long: expected at most 36 characters",
                        })
                        .refine((value) => value !== undefined, { message: "Required" }),
                      labels: z.lazy(() => HistoryLabelsSchema).optional(),
                      model: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      model_ms: z.never().optional(),
                      name: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      observed_model: z.union([z.string(), z.null()]).optional(),
                      observed_tool_ms: z
                        .int()
                        .gte(0)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      permission_mode: z
                        .lazy(() => PermissionModeSchema)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      project: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      schema_version: z
                        .union([
                          z.literal("1.2"),
                          z.literal("1.3"),
                          z.literal("1.4"),
                          z.literal("1.5"),
                          z.literal("1.6"),
                          z.literal("1.7"),
                          z.literal("1.8"),
                          z.literal("1.9"),
                          z.literal("1.10"),
                          z.literal("1.11"),
                          z.literal("1.12"),
                          z.literal("1.13"),
                          z.literal("1.14"),
                          z.literal("1.15"),
                          z.literal("1.16"),
                        ])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      session: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      session_id: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
                      started_at: z.never().optional(),
                      startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
                      status: z
                        .lazy(() => StatusSchema)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      text: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      text_chars: z.union([z.int().gte(0), z.null()]).optional(),
                      text_source: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      time_to_first_token_ms: z.never().optional(),
                      timestamp: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      tool_ms: z.never().optional(),
                      type: z.literal("run").refine((value) => value !== undefined, { message: "Required" }),
                      usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
                      variant: z.union([z.string(), z.null()]).optional(),
                      work: z.union([z.lazy(() => RunWorkSchema), z.null()]).optional(),
                    }),
                    z.union([
                      z.looseObject({
                        schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
                      }),
                      z.looseObject({
                        domain: z.null().optional(),
                        event: z
                          .looseObject({
                            category: z.null().optional(),
                            chars: z.null().optional(),
                          })
                          .optional(),
                        events: z
                          .union([
                            z.array(
                              z.looseObject({
                                category: z.null().optional(),
                                chars: z.null().optional(),
                              }),
                            ),
                            z.null(),
                          ])
                          .optional(),
                        text_chars: z.null().optional(),
                      }),
                    ]),
                  ),
                  z.intersection(
                    z.looseObject({
                      domain: z
                        .union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()])
                        .optional(),
                      duration_ms: z
                        .union([z.int().gte(0), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      error: z
                        .union([
                          z
                            .string()
                            .min(1)
                            .refine((value) => [...value].length <= 2048, {
                              message: "Too long: expected at most 2048 characters",
                            }),
                          z.null(),
                        ])
                        .optional(),
                      exit_code: z
                        .union([z.int(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      failure_kind: z
                        .union([z.lazy(() => FailureKindSchema), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      finished_at: z.null().refine((value) => value !== undefined, { message: "Required" }),
                      harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      harness_id: z.union([z.string(), z.null()]).optional(),
                      history_id: z
                        .string()
                        .min(36)
                        .regex(
                          new RegExp(
                            "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
                            "u",
                          ),
                        )
                        .refine((value) => [...value].length <= 36, {
                          message: "Too long: expected at most 36 characters",
                        })
                        .refine((value) => value !== undefined, { message: "Required" }),
                      labels: z.lazy(() => HistoryLabelsSchema).optional(),
                      model: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      model_ms: z.never().optional(),
                      name: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      observed_model: z.union([z.string(), z.null()]).optional(),
                      observed_tool_ms: z.never().optional(),
                      permission_mode: z
                        .lazy(() => PermissionModeSchema)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      project: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      schema_version: z
                        .union([
                          z.literal("1.0"),
                          z.literal("1.1"),
                          z.literal("1.2"),
                          z.literal("1.3"),
                          z.literal("1.4"),
                          z.literal("1.5"),
                          z.literal("1.6"),
                          z.literal("1.7"),
                          z.literal("1.8"),
                          z.literal("1.9"),
                          z.literal("1.10"),
                          z.literal("1.11"),
                          z.literal("1.12"),
                          z.literal("1.13"),
                          z.literal("1.14"),
                          z.literal("1.15"),
                          z.literal("1.16"),
                        ])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      session: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      session_id: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
                      started_at: z.never().optional(),
                      startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
                      status: z
                        .union([
                          z.literal("nonzero"),
                          z.literal("timeout"),
                          z.literal("cancelled"),
                          z.literal("spawn-error"),
                          z.literal("skipped"),
                        ])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      text: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      text_chars: z.union([z.int().gte(0), z.null()]).optional(),
                      text_source: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      time_to_first_token_ms: z.never().optional(),
                      timestamp: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      tool_ms: z.never().optional(),
                      type: z.literal("run").refine((value) => value !== undefined, { message: "Required" }),
                      usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
                      variant: z.union([z.string(), z.null()]).optional(),
                      work: z.union([z.lazy(() => RunWorkSchema), z.null()]).optional(),
                    }),
                    z.union([
                      z.looseObject({
                        schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
                      }),
                      z.looseObject({
                        domain: z.null().optional(),
                        event: z
                          .looseObject({
                            category: z.null().optional(),
                            chars: z.null().optional(),
                          })
                          .optional(),
                        events: z
                          .union([
                            z.array(
                              z.looseObject({
                                category: z.null().optional(),
                                chars: z.null().optional(),
                              }),
                            ),
                            z.null(),
                          ])
                          .optional(),
                        text_chars: z.null().optional(),
                      }),
                    ]),
                  ),
                  z.intersection(
                    z.looseObject({
                      domain: z
                        .union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()])
                        .optional(),
                      duration_ms: z
                        .int()
                        .gte(0)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      error: z
                        .union([
                          z
                            .string()
                            .min(1)
                            .refine((value) => [...value].length <= 2048, {
                              message: "Too long: expected at most 2048 characters",
                            }),
                          z.null(),
                        ])
                        .optional(),
                      exit_code: z
                        .union([z.int(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      failure_kind: z
                        .union([z.lazy(() => FailureKindSchema), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      finished_at: z.null().refine((value) => value !== undefined, { message: "Required" }),
                      harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      harness_id: z.union([z.string(), z.null()]).optional(),
                      history_id: z
                        .string()
                        .min(36)
                        .regex(
                          new RegExp(
                            "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
                            "u",
                          ),
                        )
                        .refine((value) => [...value].length <= 36, {
                          message: "Too long: expected at most 36 characters",
                        })
                        .refine((value) => value !== undefined, { message: "Required" }),
                      labels: z.lazy(() => HistoryLabelsSchema).optional(),
                      model: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      model_ms: z.never().optional(),
                      name: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      observed_model: z.union([z.string(), z.null()]).optional(),
                      observed_tool_ms: z.never().optional(),
                      permission_mode: z
                        .lazy(() => PermissionModeSchema)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      project: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      schema_version: z
                        .union([
                          z.literal("1.3"),
                          z.literal("1.4"),
                          z.literal("1.5"),
                          z.literal("1.6"),
                          z.literal("1.7"),
                          z.literal("1.8"),
                          z.literal("1.9"),
                          z.literal("1.10"),
                          z.literal("1.11"),
                          z.literal("1.12"),
                          z.literal("1.13"),
                          z.literal("1.14"),
                          z.literal("1.15"),
                          z.literal("1.16"),
                        ])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      session: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      session_id: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
                      started_at: z
                        .string()
                        .min(1)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
                      status: z
                        .union([
                          z.literal("nonzero"),
                          z.literal("timeout"),
                          z.literal("cancelled"),
                          z.literal("spawn-error"),
                          z.literal("skipped"),
                        ])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      text: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      text_chars: z.union([z.int().gte(0), z.null()]).optional(),
                      text_source: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      time_to_first_token_ms: z.union([z.int().gte(0), z.null()]).optional(),
                      timestamp: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      tool_ms: z.never().optional(),
                      type: z.literal("run").refine((value) => value !== undefined, { message: "Required" }),
                      usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
                      variant: z.union([z.string(), z.null()]).optional(),
                      work: z.union([z.lazy(() => RunWorkSchema), z.null()]).optional(),
                    }),
                    z.union([
                      z.looseObject({
                        schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
                      }),
                      z.looseObject({
                        domain: z.null().optional(),
                        event: z
                          .looseObject({
                            category: z.null().optional(),
                            chars: z.null().optional(),
                          })
                          .optional(),
                        events: z
                          .union([
                            z.array(
                              z.looseObject({
                                category: z.null().optional(),
                                chars: z.null().optional(),
                              }),
                            ),
                            z.null(),
                          ])
                          .optional(),
                        text_chars: z.null().optional(),
                      }),
                    ]),
                  ),
                  z.intersection(
                    z.looseObject({
                      domain: z
                        .union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()])
                        .optional(),
                      duration_ms: z
                        .union([z.int().gte(0), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      error: z
                        .union([
                          z
                            .string()
                            .min(1)
                            .refine((value) => [...value].length <= 2048, {
                              message: "Too long: expected at most 2048 characters",
                            }),
                          z.null(),
                        ])
                        .optional(),
                      exit_code: z
                        .union([z.int(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      failure_kind: z
                        .union([z.lazy(() => FailureKindSchema), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      finished_at: z.null().refine((value) => value !== undefined, { message: "Required" }),
                      harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      harness_id: z.union([z.string(), z.null()]).optional(),
                      history_id: z
                        .string()
                        .min(36)
                        .regex(
                          new RegExp(
                            "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
                            "u",
                          ),
                        )
                        .refine((value) => [...value].length <= 36, {
                          message: "Too long: expected at most 36 characters",
                        })
                        .refine((value) => value !== undefined, { message: "Required" }),
                      labels: z.lazy(() => HistoryLabelsSchema).optional(),
                      model: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      model_ms: z.never().optional(),
                      name: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      observed_model: z.union([z.string(), z.null()]).optional(),
                      observed_tool_ms: z.never().optional(),
                      permission_mode: z
                        .lazy(() => PermissionModeSchema)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      project: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      schema_version: z
                        .union([
                          z.literal("1.0"),
                          z.literal("1.1"),
                          z.literal("1.2"),
                          z.literal("1.3"),
                          z.literal("1.4"),
                          z.literal("1.5"),
                          z.literal("1.6"),
                          z.literal("1.7"),
                          z.literal("1.8"),
                          z.literal("1.9"),
                          z.literal("1.10"),
                          z.literal("1.11"),
                          z.literal("1.12"),
                          z.literal("1.13"),
                          z.literal("1.14"),
                          z.literal("1.15"),
                          z.literal("1.16"),
                        ])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      session: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      session_id: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
                      started_at: z.never().optional(),
                      startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
                      status: z
                        .union([z.literal("ok"), z.literal("planned")])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      text: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      text_chars: z.union([z.int().gte(0), z.null()]).optional(),
                      text_source: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      time_to_first_token_ms: z.never().optional(),
                      timestamp: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      tool_ms: z.never().optional(),
                      type: z.literal("run").refine((value) => value !== undefined, { message: "Required" }),
                      usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
                      variant: z.union([z.string(), z.null()]).optional(),
                      work: z.union([z.lazy(() => RunWorkSchema), z.null()]).optional(),
                    }),
                    z.union([
                      z.looseObject({
                        schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
                      }),
                      z.looseObject({
                        domain: z.null().optional(),
                        event: z
                          .looseObject({
                            category: z.null().optional(),
                            chars: z.null().optional(),
                          })
                          .optional(),
                        events: z
                          .union([
                            z.array(
                              z.looseObject({
                                category: z.null().optional(),
                                chars: z.null().optional(),
                              }),
                            ),
                            z.null(),
                          ])
                          .optional(),
                        text_chars: z.null().optional(),
                      }),
                    ]),
                  ),
                ]),
                z.union([
                  z.looseObject({
                    error: z.null().optional(),
                  }),
                  z.intersection(
                    z.looseObject({
                      error: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      schema_version: z
                        .union([
                          z.literal("1.3"),
                          z.literal("1.4"),
                          z.literal("1.5"),
                          z.literal("1.6"),
                          z.literal("1.7"),
                          z.literal("1.8"),
                          z.literal("1.9"),
                          z.literal("1.10"),
                          z.literal("1.11"),
                          z.literal("1.12"),
                          z.literal("1.13"),
                          z.literal("1.14"),
                          z.literal("1.15"),
                          z.literal("1.16"),
                        ])
                        .refine((value) => value !== undefined, { message: "Required" }),
                    }),
                    z.union([
                      z.looseObject({
                        status: z
                          .union([
                            z.literal("nonzero"),
                            z.literal("timeout"),
                            z.literal("cancelled"),
                            z.literal("spawn-error"),
                            z.literal("skipped"),
                          ])
                          .optional(),
                      }),
                      z.looseObject({
                        failure_kind: z
                          .literal("tool_deferred")
                          .refine((value) => value !== undefined, { message: "Required" }),
                      }),
                    ]),
                  ),
                ]),
              ),
              z.union([
                z.looseObject({
                  work: z.null().optional(),
                }),
                z.looseObject({
                  schema_version: z
                    .union([
                      z.literal("1.7"),
                      z.literal("1.8"),
                      z.literal("1.9"),
                      z.literal("1.10"),
                      z.literal("1.11"),
                      z.literal("1.12"),
                      z.literal("1.13"),
                      z.literal("1.14"),
                      z.literal("1.15"),
                      z.literal("1.16"),
                    ])
                    .refine((value) => value !== undefined, { message: "Required" }),
                  status: z.union([z.literal("nonzero"), z.literal("timeout"), z.literal("cancelled")]).optional(),
                  work: z
                    .union([z.literal("done"), z.literal("none")])
                    .refine((value) => value !== undefined, { message: "Required" }),
                }),
              ]),
            ),
            z.union([
              z.looseObject({
                observed_model: z.null().optional(),
              }),
              z.looseObject({
                observed_model: z.string().refine((value) => value !== undefined, { message: "Required" }),
                schema_version: z
                  .union([
                    z.literal("1.8"),
                    z.literal("1.9"),
                    z.literal("1.10"),
                    z.literal("1.11"),
                    z.literal("1.12"),
                    z.literal("1.13"),
                    z.literal("1.14"),
                    z.literal("1.15"),
                    z.literal("1.16"),
                  ])
                  .refine((value) => value !== undefined, { message: "Required" }),
              }),
            ]),
          ),
          z.union([
            z.looseObject({
              startup: z.null().optional(),
            }),
            z.looseObject({
              schema_version: z.literal("1.16").refine((value) => value !== undefined, { message: "Required" }),
              startup: z.looseObject({}).refine((value) => value !== undefined, { message: "Required" }),
            }),
          ]),
        ),
        z.union([
          z.looseObject({
            skills: z.never().optional(),
          }),
          z.looseObject({
            schema_version: z
              .union([z.literal("1.13"), z.literal("1.14"), z.literal("1.15"), z.literal("1.16")])
              .refine((value) => value !== undefined, { message: "Required" }),
            skills: z.array(z.looseObject({})).refine((value) => value !== undefined, { message: "Required" }),
          }),
        ]),
      ),
      z.union([
        z.looseObject({
          status: z
            .union([
              z.literal("ok"),
              z.literal("nonzero"),
              z.literal("timeout"),
              z.literal("spawn-error"),
              z.literal("skipped"),
              z.literal("planned"),
            ])
            .optional(),
        }),
        z.looseObject({
          schema_version: z
            .union([
              z.literal("1.4"),
              z.literal("1.5"),
              z.literal("1.6"),
              z.literal("1.7"),
              z.literal("1.8"),
              z.literal("1.9"),
              z.literal("1.10"),
              z.literal("1.11"),
              z.literal("1.12"),
              z.literal("1.13"),
              z.literal("1.14"),
              z.literal("1.15"),
              z.literal("1.16"),
            ])
            .refine((value) => value !== undefined, { message: "Required" }),
        }),
      ]),
    ),
    z.union([
      z.looseObject({
        failure_kind: z
          .union([
            z.literal(null),
            z.literal("auth"),
            z.literal("rate_limit"),
            z.literal("model_not_found"),
            z.literal("quota"),
            z.literal("tool_deferred"),
          ])
          .optional(),
        schema_version: z
          .union([z.literal("1.0"), z.literal("1.1"), z.literal("1.2"), z.literal("1.3"), z.literal("1.4")])
          .refine((value) => value !== undefined, { message: "Required" }),
      }),
      z.looseObject({
        failure_kind: z
          .union([
            z.literal(null),
            z.literal("auth"),
            z.literal("rate_limit"),
            z.literal("model_not_found"),
            z.literal("quota"),
            z.literal("session_not_found"),
            z.literal("tool_deferred"),
          ])
          .optional(),
        schema_version: z.literal("1.5").refine((value) => value !== undefined, { message: "Required" }),
      }),
      z.looseObject({
        failure_kind: z
          .union([
            z.literal(null),
            z.literal("auth"),
            z.literal("rate_limit"),
            z.literal("model_not_found"),
            z.literal("quota"),
            z.literal("session_not_found"),
            z.literal("tool_deferred"),
            z.literal("untrusted_directory"),
            z.literal("input_too_large"),
          ])
          .optional(),
        schema_version: z
          .union([z.literal("1.6"), z.literal("1.7")])
          .refine((value) => value !== undefined, { message: "Required" }),
      }),
      z.looseObject({
        failure_kind: z
          .union([
            z.literal(null),
            z.literal("auth"),
            z.literal("rate_limit"),
            z.literal("model_not_found"),
            z.literal("quota"),
            z.literal("session_not_found"),
            z.literal("tool_deferred"),
            z.literal("untrusted_directory"),
            z.literal("input_too_large"),
            z.literal("model_mismatch"),
          ])
          .optional(),
        schema_version: z.literal("1.8").refine((value) => value !== undefined, { message: "Required" }),
      }),
      z.looseObject({
        failure_kind: z
          .union([
            z.literal(null),
            z.literal("auth"),
            z.literal("rate_limit"),
            z.literal("model_not_found"),
            z.literal("quota"),
            z.literal("session_not_found"),
            z.literal("tool_deferred"),
            z.literal("untrusted_directory"),
            z.literal("input_too_large"),
            z.literal("model_mismatch"),
            z.literal("server_overloaded"),
          ])
          .optional(),
        schema_version: z.literal("1.9").refine((value) => value !== undefined, { message: "Required" }),
      }),
      z.looseObject({
        failure_kind: z
          .union([
            z.literal(null),
            z.literal("auth"),
            z.literal("rate_limit"),
            z.literal("model_not_found"),
            z.literal("quota"),
            z.literal("session_not_found"),
            z.literal("tool_deferred"),
            z.literal("untrusted_directory"),
            z.literal("input_too_large"),
            z.literal("model_mismatch"),
            z.literal("server_overloaded"),
            z.literal("app_server_lost"),
          ])
          .optional(),
        schema_version: z
          .union([z.literal("1.10"), z.literal("1.11")])
          .refine((value) => value !== undefined, { message: "Required" }),
      }),
      z.looseObject({
        failure_kind: z
          .union([
            z.literal(null),
            z.literal("auth"),
            z.literal("rate_limit"),
            z.literal("model_not_found"),
            z.literal("quota"),
            z.literal("session_not_found"),
            z.literal("tool_deferred"),
            z.literal("untrusted_directory"),
            z.literal("input_too_large"),
            z.literal("model_mismatch"),
            z.literal("server_overloaded"),
            z.literal("app_server_lost"),
            z.literal("unsupported_input"),
          ])
          .optional(),
        schema_version: z
          .union([z.literal("1.12"), z.literal("1.13")])
          .refine((value) => value !== undefined, { message: "Required" }),
      }),
      z.looseObject({
        failure_kind: z
          .union([
            z.literal(null),
            z.literal("billing"),
            z.literal("auth"),
            z.literal("rate_limit"),
            z.literal("model_not_found"),
            z.literal("quota"),
            z.literal("session_not_found"),
            z.literal("tool_deferred"),
            z.literal("untrusted_directory"),
            z.literal("input_too_large"),
            z.literal("model_mismatch"),
            z.literal("server_overloaded"),
            z.literal("app_server_lost"),
            z.literal("unsupported_input"),
          ])
          .optional(),
        schema_version: z.literal("1.14").refine((value) => value !== undefined, { message: "Required" }),
      }),
      z.looseObject({
        failure_kind: z
          .union([
            z.literal(null),
            z.literal("billing"),
            z.literal("sandbox"),
            z.literal("auth"),
            z.literal("rate_limit"),
            z.literal("model_not_found"),
            z.literal("quota"),
            z.literal("session_not_found"),
            z.literal("tool_deferred"),
            z.literal("untrusted_directory"),
            z.literal("input_too_large"),
            z.literal("model_mismatch"),
            z.literal("server_overloaded"),
            z.literal("app_server_lost"),
            z.literal("unsupported_input"),
          ])
          .optional(),
        schema_version: z
          .union([z.literal("1.15"), z.literal("1.16")])
          .refine((value) => value !== undefined, { message: "Required" }),
      }),
    ]),
  ),
]) as unknown as z.ZodType<HistoryLine>;

export const HistoryListSchema: z.ZodType<HistoryList> = z.array(z.lazy(() => HistorySessionSummarySchema));

export const HistoryListOptionsSchema: z.ZodType<HistoryListOptions> = z.strictObject({
  allProjects: z.boolean().optional(),
  config: z.array(z.string()).optional(),
  historyDir: z.string().optional(),
  noConfig: z.boolean().optional(),
  project: z.string().optional(),
  variant: z.string().optional(),
  window: z.union([z.lazy(() => HistoryWindowSchema), z.null()]).optional(),
});

export const HistoryLookupSchema: z.ZodType<HistoryLookup> = z.union([
  z.lazy(() => DomainHistoryLookupSchema),
  z.lazy(() => HistoryLookupByLastSchema),
  z.lazy(() => HistoryLookupBySessionSchema),
]);

export const HistoryLookupByLastSchema: z.ZodType<HistoryLookupByLast> = z.strictObject({
  all: z.boolean().optional(),
  allProjects: z.boolean().optional(),
  config: z.array(z.string()).optional(),
  historyDir: z.string().optional(),
  last: z.literal(true).refine((value) => value !== undefined, { message: "Required" }),
  noConfig: z.boolean().optional(),
  project: z.string().optional(),
  session: z.string().optional(),
  window: z.union([z.lazy(() => HistoryWindowSchema), z.null()]).optional(),
});

export const HistoryLookupBySessionSchema: z.ZodType<HistoryLookupBySession> = z.strictObject({
  all: z.boolean().optional(),
  allProjects: z.boolean().optional(),
  config: z.array(z.string()).optional(),
  historyDir: z.string().optional(),
  last: z.boolean().optional(),
  noConfig: z.boolean().optional(),
  project: z.string().optional(),
  session: z
    .string()
    .min(1)
    .refine((value) => value !== undefined, { message: "Required" }),
  window: z.union([z.lazy(() => HistoryWindowSchema), z.null()]).optional(),
});

export const HistoryMigrateOptionsSchema: z.ZodType<HistoryMigrateOptions> = z.strictObject({
  config: z.array(z.string()).optional(),
  historyDir: z.string().optional(),
  noConfig: z.boolean().optional(),
});

export const HistoryMigrateReportSchema: z.ZodType<HistoryMigrateReport> = z.looseObject({
  files: z.array(z.lazy(() => MigrationSummarySchema)).refine((value) => value !== undefined, { message: "Required" }),
  files_processed: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const HistoryPointerSchema: z.ZodType<HistoryPointer> = z.looseObject({
  domain: z.union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()]).optional(),
  harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
  harness_id: z.string().refine((value) => value !== undefined, { message: "Required" }),
  history_dir: z.string().refine((value) => value !== undefined, { message: "Required" }),
  history_file: z.string().refine((value) => value !== undefined, { message: "Required" }),
  history_id: z
    .string()
    .min(36)
    .regex(
      new RegExp("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$", "u"),
    )
    .refine((value) => [...value].length <= 36, { message: "Too long: expected at most 36 characters" })
    .refine((value) => value !== undefined, { message: "Required" }),
  history_project: z.string().refine((value) => value !== undefined, { message: "Required" }),
  history_session: z.string().refine((value) => value !== undefined, { message: "Required" }),
  labels: z.lazy(() => HistoryLabelsSchema).optional(),
  name: z.string().refine((value) => value !== undefined, { message: "Required" }),
  project: z.string().refine((value) => value !== undefined, { message: "Required" }),
  schema_version: z.string().refine((value) => value !== undefined, { message: "Required" }),
  started: z.lazy(() => UtcInstantSchema).refine((value) => value !== undefined, { message: "Required" }),
  variant: z.union([z.string(), z.null()]).optional(),
});

export const HistoryPointersSchema: z.ZodType<HistoryPointers> = z.looseObject({
  pointers: z.array(z.lazy(() => HistoryPointerSchema)).refine((value) => value !== undefined, { message: "Required" }),
  skipped: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const HistoryPointersOptionsSchema: z.ZodType<HistoryPointersOptions> = z.strictObject({
  file: z
    .string()
    .min(1)
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const HistoryRecordSchema: z.ZodType<HistoryRecord> = z.intersection(
  z.intersection(
    z.intersection(
      z.intersection(
        z.intersection(
          z.intersection(
            z.intersection(
              z.union([
                z.intersection(
                  z.intersection(
                    z.looseObject({
                      domain: z
                        .union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()])
                        .optional(),
                      duration_ms: z
                        .int()
                        .gte(0)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      error: z
                        .union([
                          z
                            .string()
                            .min(1)
                            .refine((value) => [...value].length <= 2048, {
                              message: "Too long: expected at most 2048 characters",
                            }),
                          z.null(),
                        ])
                        .optional(),
                      events: z
                        .union([
                          z.array(
                            z.union([
                              z.intersection(
                                z.lazy(() => ActionEventSchema),
                                z.intersection(
                                  z.looseObject({
                                    duration_ms: z
                                      .int()
                                      .gte(0)
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    finished_at: z
                                      .string()
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    kind: z
                                      .literal("tool_call")
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    started_at: z
                                      .string()
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    status: z
                                      .literal("completed")
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    tool_call_id: z.string().min(1).optional(),
                                  }),
                                  z.union([
                                    z.looseObject({
                                      tool_call_id: z
                                        .string()
                                        .min(1)
                                        .refine((value) => value !== undefined, { message: "Required" }),
                                    }),
                                    z.looseObject({
                                      chars: z
                                        .int()
                                        .gte(0)
                                        .refine((value) => value !== undefined, { message: "Required" }),
                                    }),
                                  ]),
                                ),
                              ),
                              z.intersection(
                                z.lazy(() => ActionEventSchema),
                                z.intersection(
                                  z.looseObject({
                                    duration_ms: z
                                      .int()
                                      .gte(0)
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    finished_at: z
                                      .string()
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    kind: z
                                      .literal("tool_call")
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    started_at: z
                                      .string()
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    status: z
                                      .literal("failed")
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    tool_call_id: z.string().min(1).optional(),
                                  }),
                                  z.union([
                                    z.looseObject({
                                      tool_call_id: z
                                        .string()
                                        .min(1)
                                        .refine((value) => value !== undefined, { message: "Required" }),
                                    }),
                                    z.looseObject({
                                      chars: z
                                        .int()
                                        .gte(0)
                                        .refine((value) => value !== undefined, { message: "Required" }),
                                    }),
                                  ]),
                                ),
                              ),
                              z.intersection(
                                z.lazy(() => ActionEventSchema),
                                z.intersection(
                                  z.looseObject({
                                    kind: z
                                      .literal("tool_call")
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    started_at: z
                                      .string()
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    status: z
                                      .literal("timeout")
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    tool_call_id: z.string().min(1).optional(),
                                  }),
                                  z.union([
                                    z.looseObject({
                                      tool_call_id: z
                                        .string()
                                        .min(1)
                                        .refine((value) => value !== undefined, { message: "Required" }),
                                    }),
                                    z.looseObject({
                                      chars: z
                                        .int()
                                        .gte(0)
                                        .refine((value) => value !== undefined, { message: "Required" }),
                                    }),
                                  ]),
                                ),
                              ),
                              z.intersection(
                                z.lazy(() => ActionEventSchema),
                                z.intersection(
                                  z.looseObject({
                                    kind: z
                                      .literal("tool_call")
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    started_at: z
                                      .string()
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    status: z
                                      .literal("interrupted")
                                      .refine((value) => value !== undefined, { message: "Required" }),
                                    tool_call_id: z.string().min(1).optional(),
                                  }),
                                  z.union([
                                    z.looseObject({
                                      tool_call_id: z
                                        .string()
                                        .min(1)
                                        .refine((value) => value !== undefined, { message: "Required" }),
                                    }),
                                    z.looseObject({
                                      chars: z
                                        .int()
                                        .gte(0)
                                        .refine((value) => value !== undefined, { message: "Required" }),
                                    }),
                                  ]),
                                ),
                              ),
                              z.intersection(
                                z.lazy(() => ActionEventSchema),
                                z.looseObject({
                                  kind: z.literal("tool_result").optional(),
                                }),
                              ),
                              z.intersection(
                                z.lazy(() => ActionEventSchema),
                                z.looseObject({
                                  kind: z
                                    .union([z.literal("message"), z.literal("reasoning"), z.literal("files_changed")])
                                    .optional(),
                                }),
                              ),
                            ]),
                          ),
                          z.null(),
                        ])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      exit_code: z
                        .union([z.int(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      failure_kind: z
                        .union([z.lazy(() => FailureKindSchema), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      finished_at: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      harness_id: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      history_id: z
                        .string()
                        .min(36)
                        .regex(
                          new RegExp(
                            "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
                            "u",
                          ),
                        )
                        .refine((value) => [...value].length <= 36, {
                          message: "Too long: expected at most 36 characters",
                        })
                        .refine((value) => value !== undefined, { message: "Required" }),
                      labels: z.lazy(() => HistoryLabelsSchema).optional(),
                      model: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      model_ms: z
                        .int()
                        .gte(0)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      name: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      observed_model: z.union([z.string(), z.null()]).optional(),
                      observed_tool_ms: z.never().optional(),
                      permission_mode: z
                        .lazy(() => PermissionModeSchema)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      project: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      schema_version: z
                        .union([
                          z.literal("1.2"),
                          z.literal("1.3"),
                          z.literal("1.4"),
                          z.literal("1.5"),
                          z.literal("1.6"),
                          z.literal("1.7"),
                          z.literal("1.8"),
                          z.literal("1.9"),
                          z.literal("1.10"),
                          z.literal("1.11"),
                          z.literal("1.12"),
                          z.literal("1.13"),
                          z.literal("1.14"),
                          z.literal("1.15"),
                          z.literal("1.16"),
                        ])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      session: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      session_id: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
                      started_at: z
                        .string()
                        .min(1)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
                      status: z
                        .lazy(() => StatusSchema)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      text: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      text_chars: z.union([z.int().gte(0), z.null()]).optional(),
                      text_source: z
                        .union([z.string(), z.null()])
                        .refine((value) => value !== undefined, { message: "Required" }),
                      time_to_first_token_ms: z.union([z.int().gte(0), z.null()]).optional(),
                      timestamp: z.string().refine((value) => value !== undefined, { message: "Required" }),
                      tool_ms: z
                        .int()
                        .gte(0)
                        .refine((value) => value !== undefined, { message: "Required" }),
                      usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
                      variant: z.union([z.string(), z.null()]).optional(),
                      work: z.union([z.lazy(() => RunWorkSchema), z.null()]).optional(),
                    }),
                    z.union([
                      z.looseObject({
                        schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
                      }),
                      z.looseObject({
                        domain: z.null().optional(),
                        event: z
                          .looseObject({
                            category: z.null().optional(),
                            chars: z.null().optional(),
                          })
                          .optional(),
                        events: z
                          .union([
                            z.array(
                              z.looseObject({
                                category: z.null().optional(),
                                chars: z.null().optional(),
                              }),
                            ),
                            z.null(),
                          ])
                          .optional(),
                        text_chars: z.null().optional(),
                      }),
                    ]),
                  ),
                  z.union([
                    z.looseObject({
                      domain: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    }),
                    z.looseObject({
                      events: z
                        .union([
                          z.array(
                            z.union([
                              z.looseObject({
                                kind: z
                                  .union([
                                    z.literal("message"),
                                    z.literal("reasoning"),
                                    z.literal("tool_result"),
                                    z.literal("files_changed"),
                                  ])
                                  .optional(),
                              }),
                              z.looseObject({
                                tool_call_id: z
                                  .string()
                                  .min(1)
                                  .refine((value) => value !== undefined, { message: "Required" }),
                              }),
                            ]),
                          ),
                          z.null(),
                        ])
                        .optional(),
                    }),
                  ]),
                ),
                z.intersection(
                  z.looseObject({
                    domain: z
                      .union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()])
                      .optional(),
                    duration_ms: z
                      .int()
                      .gte(0)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    error: z
                      .union([
                        z
                          .string()
                          .min(1)
                          .refine((value) => [...value].length <= 2048, {
                            message: "Too long: expected at most 2048 characters",
                          }),
                        z.null(),
                      ])
                      .optional(),
                    events: z
                      .union([
                        z.array(
                          z.intersection(
                            z.union([
                              z.intersection(
                                z.lazy(() => ActionEventSchema),
                                z.looseObject({
                                  duration_ms: z
                                    .int()
                                    .gte(0)
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  finished_at: z
                                    .string()
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  kind: z
                                    .literal("tool_call")
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  started_at: z
                                    .string()
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  status: z
                                    .literal("completed")
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  tool_call_id: z
                                    .string()
                                    .min(1)
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                }),
                              ),
                              z.intersection(
                                z.lazy(() => ActionEventSchema),
                                z.looseObject({
                                  duration_ms: z
                                    .int()
                                    .gte(0)
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  finished_at: z
                                    .string()
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  kind: z
                                    .literal("tool_call")
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  started_at: z
                                    .string()
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  status: z
                                    .literal("failed")
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  tool_call_id: z
                                    .string()
                                    .min(1)
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                }),
                              ),
                              z.intersection(
                                z.lazy(() => ActionEventSchema),
                                z.looseObject({
                                  kind: z
                                    .literal("tool_call")
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  started_at: z
                                    .string()
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  status: z
                                    .literal("timeout")
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  tool_call_id: z
                                    .string()
                                    .min(1)
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                }),
                              ),
                              z.intersection(
                                z.lazy(() => ActionEventSchema),
                                z.looseObject({
                                  kind: z
                                    .literal("tool_call")
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  started_at: z
                                    .string()
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  status: z
                                    .literal("interrupted")
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                  tool_call_id: z
                                    .string()
                                    .min(1)
                                    .refine((value) => value !== undefined, { message: "Required" }),
                                }),
                              ),
                              z.intersection(
                                z.lazy(() => ActionEventSchema),
                                z.looseObject({
                                  kind: z.literal("tool_result").optional(),
                                }),
                              ),
                              z.intersection(
                                z.lazy(() => ActionEventSchema),
                                z.looseObject({
                                  kind: z
                                    .union([z.literal("message"), z.literal("reasoning"), z.literal("files_changed")])
                                    .optional(),
                                }),
                              ),
                            ]),
                            z.looseObject({
                              timing_source: z.never().optional(),
                            }),
                          ),
                        ),
                        z.null(),
                      ])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    exit_code: z
                      .union([z.int(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    failure_kind: z
                      .union([z.lazy(() => FailureKindSchema), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    finished_at: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    harness_id: z.string().optional(),
                    history_id: z
                      .string()
                      .min(36)
                      .regex(
                        new RegExp(
                          "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
                          "u",
                        ),
                      )
                      .refine((value) => [...value].length <= 36, {
                        message: "Too long: expected at most 36 characters",
                      })
                      .refine((value) => value !== undefined, { message: "Required" }),
                    labels: z.lazy(() => HistoryLabelsSchema).optional(),
                    model: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    model_ms: z
                      .int()
                      .gte(0)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    name: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    observed_model: z.union([z.string(), z.null()]).optional(),
                    observed_tool_ms: z.never().optional(),
                    permission_mode: z
                      .lazy(() => PermissionModeSchema)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    project: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    schema_version: z
                      .union([z.literal("1.0"), z.literal("1.1")])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    session: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    session_id: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
                    started_at: z
                      .string()
                      .min(1)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
                    status: z.lazy(() => StatusSchema).refine((value) => value !== undefined, { message: "Required" }),
                    text: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    text_chars: z.union([z.int().gte(0), z.null()]).optional(),
                    text_source: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    time_to_first_token_ms: z.union([z.int().gte(0), z.null()]).optional(),
                    timestamp: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    tool_ms: z
                      .int()
                      .gte(0)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
                    variant: z.union([z.string(), z.null()]).optional(),
                    work: z.union([z.lazy(() => RunWorkSchema), z.null()]).optional(),
                  }),
                  z.union([
                    z.looseObject({
                      schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
                    }),
                    z.looseObject({
                      domain: z.null().optional(),
                      event: z
                        .looseObject({
                          category: z.null().optional(),
                          chars: z.null().optional(),
                        })
                        .optional(),
                      events: z
                        .union([
                          z.array(
                            z.looseObject({
                              category: z.null().optional(),
                              chars: z.null().optional(),
                            }),
                          ),
                          z.null(),
                        ])
                        .optional(),
                      text_chars: z.null().optional(),
                    }),
                  ]),
                ),
                z.intersection(
                  z.looseObject({
                    domain: z
                      .union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()])
                      .optional(),
                    duration_ms: z
                      .union([z.int().gte(0), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    error: z
                      .union([
                        z
                          .string()
                          .min(1)
                          .refine((value) => [...value].length <= 2048, {
                            message: "Too long: expected at most 2048 characters",
                          }),
                        z.null(),
                      ])
                      .optional(),
                    events: z
                      .union([
                        z.array(
                          z.intersection(
                            z.looseObject({
                              duration_ms: z.null().optional(),
                              finished_at: z.union([z.string(), z.null()]).optional(),
                              index: z
                                .int()
                                .gte(0)
                                .refine((value) => value !== undefined, { message: "Required" }),
                              input: z.unknown().refine((value) => value !== undefined, { message: "Required" }),
                              kind: z.string().refine((value) => value !== undefined, { message: "Required" }),
                              name: z
                                .union([z.string(), z.null()])
                                .refine((value) => value !== undefined, { message: "Required" }),
                              output: z
                                .union([z.string(), z.null()])
                                .refine((value) => value !== undefined, { message: "Required" }),
                              started_at: z.union([z.string(), z.null()]).optional(),
                              status: z.null().optional(),
                              tool_call_id: z.union([z.string(), z.null()]).optional(),
                            }),
                            z.union([
                              z.looseObject({
                                kind: z.literal("files_changed").optional(),
                              }),
                              z.looseObject({
                                finished_at: z.null().optional(),
                                started_at: z.null().optional(),
                              }),
                            ]),
                          ),
                        ),
                        z.null(),
                      ])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    exit_code: z
                      .union([z.int(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    failure_kind: z
                      .union([z.lazy(() => FailureKindSchema), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    finished_at: z.null().refine((value) => value !== undefined, { message: "Required" }),
                    harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    harness_id: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    history_id: z
                      .string()
                      .min(36)
                      .regex(
                        new RegExp(
                          "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
                          "u",
                        ),
                      )
                      .refine((value) => [...value].length <= 36, {
                        message: "Too long: expected at most 36 characters",
                      })
                      .refine((value) => value !== undefined, { message: "Required" }),
                    labels: z.lazy(() => HistoryLabelsSchema).optional(),
                    model: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    model_ms: z.never().optional(),
                    name: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    observed_model: z.union([z.string(), z.null()]).optional(),
                    observed_tool_ms: z.never().optional(),
                    permission_mode: z
                      .lazy(() => PermissionModeSchema)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    project: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    schema_version: z
                      .union([
                        z.literal("1.2"),
                        z.literal("1.3"),
                        z.literal("1.4"),
                        z.literal("1.5"),
                        z.literal("1.6"),
                        z.literal("1.7"),
                        z.literal("1.8"),
                        z.literal("1.9"),
                        z.literal("1.10"),
                        z.literal("1.11"),
                        z.literal("1.12"),
                        z.literal("1.13"),
                        z.literal("1.14"),
                        z.literal("1.15"),
                        z.literal("1.16"),
                      ])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    session: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    session_id: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
                    started_at: z.never().optional(),
                    startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
                    status: z
                      .union([z.literal("ok"), z.literal("planned")])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    text: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    text_chars: z.union([z.int().gte(0), z.null()]).optional(),
                    text_source: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    time_to_first_token_ms: z.never().optional(),
                    timestamp: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    tool_ms: z.never().optional(),
                    usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
                    variant: z.union([z.string(), z.null()]).optional(),
                    work: z.union([z.lazy(() => RunWorkSchema), z.null()]).optional(),
                  }),
                  z.union([
                    z.looseObject({
                      schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
                    }),
                    z.looseObject({
                      domain: z.null().optional(),
                      event: z
                        .looseObject({
                          category: z.null().optional(),
                          chars: z.null().optional(),
                        })
                        .optional(),
                      events: z
                        .union([
                          z.array(
                            z.looseObject({
                              category: z.null().optional(),
                              chars: z.null().optional(),
                            }),
                          ),
                          z.null(),
                        ])
                        .optional(),
                      text_chars: z.null().optional(),
                    }),
                  ]),
                ),
                z.intersection(
                  z.looseObject({
                    domain: z
                      .union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()])
                      .optional(),
                    duration_ms: z
                      .int()
                      .gte(0)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    error: z
                      .union([
                        z
                          .string()
                          .min(1)
                          .refine((value) => [...value].length <= 2048, {
                            message: "Too long: expected at most 2048 characters",
                          }),
                        z.null(),
                      ])
                      .optional(),
                    events: z
                      .union([z.array(z.lazy(() => ActionEventSchema)), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    exit_code: z
                      .union([z.int(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    failure_kind: z
                      .union([z.lazy(() => FailureKindSchema), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    finished_at: z.null().refine((value) => value !== undefined, { message: "Required" }),
                    harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    harness_id: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    history_id: z
                      .string()
                      .min(36)
                      .regex(
                        new RegExp(
                          "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
                          "u",
                        ),
                      )
                      .refine((value) => [...value].length <= 36, {
                        message: "Too long: expected at most 36 characters",
                      })
                      .refine((value) => value !== undefined, { message: "Required" }),
                    labels: z.lazy(() => HistoryLabelsSchema).optional(),
                    model: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    model_ms: z.never().optional(),
                    name: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    observed_model: z.union([z.string(), z.null()]).optional(),
                    observed_tool_ms: z
                      .int()
                      .gte(0)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    permission_mode: z
                      .lazy(() => PermissionModeSchema)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    project: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    schema_version: z
                      .union([
                        z.literal("1.2"),
                        z.literal("1.3"),
                        z.literal("1.4"),
                        z.literal("1.5"),
                        z.literal("1.6"),
                        z.literal("1.7"),
                        z.literal("1.8"),
                        z.literal("1.9"),
                        z.literal("1.10"),
                        z.literal("1.11"),
                        z.literal("1.12"),
                        z.literal("1.13"),
                        z.literal("1.14"),
                        z.literal("1.15"),
                        z.literal("1.16"),
                      ])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    session: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    session_id: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
                    started_at: z.never().optional(),
                    startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
                    status: z.lazy(() => StatusSchema).refine((value) => value !== undefined, { message: "Required" }),
                    text: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    text_chars: z.union([z.int().gte(0), z.null()]).optional(),
                    text_source: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    time_to_first_token_ms: z.never().optional(),
                    timestamp: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    tool_ms: z.never().optional(),
                    usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
                    variant: z.union([z.string(), z.null()]).optional(),
                    work: z.union([z.lazy(() => RunWorkSchema), z.null()]).optional(),
                  }),
                  z.union([
                    z.looseObject({
                      schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
                    }),
                    z.looseObject({
                      domain: z.null().optional(),
                      event: z
                        .looseObject({
                          category: z.null().optional(),
                          chars: z.null().optional(),
                        })
                        .optional(),
                      events: z
                        .union([
                          z.array(
                            z.looseObject({
                              category: z.null().optional(),
                              chars: z.null().optional(),
                            }),
                          ),
                          z.null(),
                        ])
                        .optional(),
                      text_chars: z.null().optional(),
                    }),
                  ]),
                ),
                z.intersection(
                  z.looseObject({
                    domain: z
                      .union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()])
                      .optional(),
                    duration_ms: z
                      .union([z.int().gte(0), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    error: z
                      .union([
                        z
                          .string()
                          .min(1)
                          .refine((value) => [...value].length <= 2048, {
                            message: "Too long: expected at most 2048 characters",
                          }),
                        z.null(),
                      ])
                      .optional(),
                    events: z
                      .union([z.array(z.lazy(() => ActionEventSchema)), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    exit_code: z
                      .union([z.int(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    failure_kind: z
                      .union([z.lazy(() => FailureKindSchema), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    finished_at: z.null().refine((value) => value !== undefined, { message: "Required" }),
                    harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    harness_id: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    history_id: z
                      .string()
                      .min(36)
                      .regex(
                        new RegExp(
                          "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
                          "u",
                        ),
                      )
                      .refine((value) => [...value].length <= 36, {
                        message: "Too long: expected at most 36 characters",
                      })
                      .refine((value) => value !== undefined, { message: "Required" }),
                    labels: z.lazy(() => HistoryLabelsSchema).optional(),
                    model: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    model_ms: z.never().optional(),
                    name: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    observed_model: z.union([z.string(), z.null()]).optional(),
                    observed_tool_ms: z.never().optional(),
                    permission_mode: z
                      .lazy(() => PermissionModeSchema)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    project: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    schema_version: z
                      .union([
                        z.literal("1.2"),
                        z.literal("1.3"),
                        z.literal("1.4"),
                        z.literal("1.5"),
                        z.literal("1.6"),
                        z.literal("1.7"),
                        z.literal("1.8"),
                        z.literal("1.9"),
                        z.literal("1.10"),
                        z.literal("1.11"),
                        z.literal("1.12"),
                        z.literal("1.13"),
                        z.literal("1.14"),
                        z.literal("1.15"),
                        z.literal("1.16"),
                      ])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    session: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    session_id: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
                    started_at: z.never().optional(),
                    startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
                    status: z
                      .union([
                        z.literal("nonzero"),
                        z.literal("timeout"),
                        z.literal("cancelled"),
                        z.literal("spawn-error"),
                        z.literal("skipped"),
                      ])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    text: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    text_chars: z.union([z.int().gte(0), z.null()]).optional(),
                    text_source: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    time_to_first_token_ms: z.never().optional(),
                    timestamp: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    tool_ms: z.never().optional(),
                    usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
                    variant: z.union([z.string(), z.null()]).optional(),
                    work: z.union([z.lazy(() => RunWorkSchema), z.null()]).optional(),
                  }),
                  z.union([
                    z.looseObject({
                      schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
                    }),
                    z.looseObject({
                      domain: z.null().optional(),
                      event: z
                        .looseObject({
                          category: z.null().optional(),
                          chars: z.null().optional(),
                        })
                        .optional(),
                      events: z
                        .union([
                          z.array(
                            z.looseObject({
                              category: z.null().optional(),
                              chars: z.null().optional(),
                            }),
                          ),
                          z.null(),
                        ])
                        .optional(),
                      text_chars: z.null().optional(),
                    }),
                  ]),
                ),
                z.intersection(
                  z.looseObject({
                    domain: z
                      .union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()])
                      .optional(),
                    duration_ms: z
                      .int()
                      .gte(0)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    error: z
                      .union([
                        z
                          .string()
                          .min(1)
                          .refine((value) => [...value].length <= 2048, {
                            message: "Too long: expected at most 2048 characters",
                          }),
                        z.null(),
                      ])
                      .optional(),
                    events: z
                      .union([z.array(z.lazy(() => ActionEventSchema)), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    exit_code: z
                      .union([z.int(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    failure_kind: z
                      .union([z.lazy(() => FailureKindSchema), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    finished_at: z.null().refine((value) => value !== undefined, { message: "Required" }),
                    harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    harness_id: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    history_id: z
                      .string()
                      .min(36)
                      .regex(
                        new RegExp(
                          "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
                          "u",
                        ),
                      )
                      .refine((value) => [...value].length <= 36, {
                        message: "Too long: expected at most 36 characters",
                      })
                      .refine((value) => value !== undefined, { message: "Required" }),
                    labels: z.lazy(() => HistoryLabelsSchema).optional(),
                    model: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    model_ms: z.never().optional(),
                    name: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    observed_model: z.union([z.string(), z.null()]).optional(),
                    observed_tool_ms: z.never().optional(),
                    permission_mode: z
                      .lazy(() => PermissionModeSchema)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    project: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    schema_version: z
                      .union([
                        z.literal("1.3"),
                        z.literal("1.4"),
                        z.literal("1.5"),
                        z.literal("1.6"),
                        z.literal("1.7"),
                        z.literal("1.8"),
                        z.literal("1.9"),
                        z.literal("1.10"),
                        z.literal("1.11"),
                        z.literal("1.12"),
                        z.literal("1.13"),
                        z.literal("1.14"),
                        z.literal("1.15"),
                        z.literal("1.16"),
                      ])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    session: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    session_id: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
                    started_at: z
                      .string()
                      .min(1)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
                    status: z
                      .union([
                        z.literal("nonzero"),
                        z.literal("timeout"),
                        z.literal("cancelled"),
                        z.literal("spawn-error"),
                        z.literal("skipped"),
                      ])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    text: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    text_chars: z.union([z.int().gte(0), z.null()]).optional(),
                    text_source: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    time_to_first_token_ms: z.union([z.int().gte(0), z.null()]).optional(),
                    timestamp: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    tool_ms: z.never().optional(),
                    usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
                    variant: z.union([z.string(), z.null()]).optional(),
                    work: z.union([z.lazy(() => RunWorkSchema), z.null()]).optional(),
                  }),
                  z.union([
                    z.looseObject({
                      schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
                    }),
                    z.looseObject({
                      domain: z.null().optional(),
                      event: z
                        .looseObject({
                          category: z.null().optional(),
                          chars: z.null().optional(),
                        })
                        .optional(),
                      events: z
                        .union([
                          z.array(
                            z.looseObject({
                              category: z.null().optional(),
                              chars: z.null().optional(),
                            }),
                          ),
                          z.null(),
                        ])
                        .optional(),
                      text_chars: z.null().optional(),
                    }),
                  ]),
                ),
                z.intersection(
                  z.looseObject({
                    domain: z
                      .union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()])
                      .optional(),
                    duration_ms: z
                      .union([z.int().gte(0), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    error: z
                      .union([
                        z
                          .string()
                          .min(1)
                          .refine((value) => [...value].length <= 2048, {
                            message: "Too long: expected at most 2048 characters",
                          }),
                        z.null(),
                      ])
                      .optional(),
                    events: z
                      .union([
                        z.array(
                          z.intersection(
                            z.lazy(() => ActionEventSchema),
                            z.looseObject({
                              timing_source: z.never().optional(),
                            }),
                          ),
                        ),
                        z.null(),
                      ])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    exit_code: z
                      .union([z.int(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    failure_kind: z
                      .union([z.lazy(() => FailureKindSchema), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    finished_at: z.null().refine((value) => value !== undefined, { message: "Required" }),
                    harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    harness_id: z.string().optional(),
                    history_id: z
                      .string()
                      .min(36)
                      .regex(
                        new RegExp(
                          "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
                          "u",
                        ),
                      )
                      .refine((value) => [...value].length <= 36, {
                        message: "Too long: expected at most 36 characters",
                      })
                      .refine((value) => value !== undefined, { message: "Required" }),
                    labels: z.lazy(() => HistoryLabelsSchema).optional(),
                    model: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    model_ms: z.never().optional(),
                    name: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    observed_model: z.union([z.string(), z.null()]).optional(),
                    observed_tool_ms: z.never().optional(),
                    permission_mode: z
                      .lazy(() => PermissionModeSchema)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    project: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    schema_version: z
                      .union([z.literal("1.0"), z.literal("1.1")])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    session: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    session_id: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
                    started_at: z.never().optional(),
                    startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
                    status: z
                      .union([
                        z.literal("nonzero"),
                        z.literal("timeout"),
                        z.literal("cancelled"),
                        z.literal("spawn-error"),
                        z.literal("skipped"),
                      ])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    text: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    text_chars: z.union([z.int().gte(0), z.null()]).optional(),
                    text_source: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    time_to_first_token_ms: z.never().optional(),
                    timestamp: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    tool_ms: z.never().optional(),
                    usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
                    variant: z.union([z.string(), z.null()]).optional(),
                    work: z.union([z.lazy(() => RunWorkSchema), z.null()]).optional(),
                  }),
                  z.union([
                    z.looseObject({
                      schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
                    }),
                    z.looseObject({
                      domain: z.null().optional(),
                      event: z
                        .looseObject({
                          category: z.null().optional(),
                          chars: z.null().optional(),
                        })
                        .optional(),
                      events: z
                        .union([
                          z.array(
                            z.looseObject({
                              category: z.null().optional(),
                              chars: z.null().optional(),
                            }),
                          ),
                          z.null(),
                        ])
                        .optional(),
                      text_chars: z.null().optional(),
                    }),
                  ]),
                ),
                z.intersection(
                  z.looseObject({
                    domain: z
                      .union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()])
                      .optional(),
                    duration_ms: z
                      .union([z.int().gte(0), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    error: z
                      .union([
                        z
                          .string()
                          .min(1)
                          .refine((value) => [...value].length <= 2048, {
                            message: "Too long: expected at most 2048 characters",
                          }),
                        z.null(),
                      ])
                      .optional(),
                    events: z
                      .union([
                        z.array(
                          z.intersection(
                            z.intersection(
                              z.looseObject({
                                duration_ms: z.null().optional(),
                                finished_at: z.union([z.string(), z.null()]).optional(),
                                index: z
                                  .int()
                                  .gte(0)
                                  .refine((value) => value !== undefined, { message: "Required" }),
                                input: z.unknown().refine((value) => value !== undefined, { message: "Required" }),
                                kind: z.string().refine((value) => value !== undefined, { message: "Required" }),
                                name: z
                                  .union([z.string(), z.null()])
                                  .refine((value) => value !== undefined, { message: "Required" }),
                                output: z
                                  .union([z.string(), z.null()])
                                  .refine((value) => value !== undefined, { message: "Required" }),
                                started_at: z.union([z.string(), z.null()]).optional(),
                                status: z.null().optional(),
                                tool_call_id: z.union([z.string(), z.null()]).optional(),
                              }),
                              z.union([
                                z.looseObject({
                                  kind: z.literal("files_changed").optional(),
                                }),
                                z.looseObject({
                                  finished_at: z.null().optional(),
                                  started_at: z.null().optional(),
                                }),
                              ]),
                            ),
                            z.looseObject({
                              timing_source: z.never().optional(),
                            }),
                          ),
                        ),
                        z.null(),
                      ])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    exit_code: z
                      .union([z.int(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    failure_kind: z
                      .union([z.lazy(() => FailureKindSchema), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    finished_at: z.null().refine((value) => value !== undefined, { message: "Required" }),
                    harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    harness_id: z.string().optional(),
                    history_id: z
                      .string()
                      .min(36)
                      .regex(
                        new RegExp(
                          "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
                          "u",
                        ),
                      )
                      .refine((value) => [...value].length <= 36, {
                        message: "Too long: expected at most 36 characters",
                      })
                      .refine((value) => value !== undefined, { message: "Required" }),
                    labels: z.lazy(() => HistoryLabelsSchema).optional(),
                    model: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    model_ms: z.never().optional(),
                    name: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    observed_model: z.union([z.string(), z.null()]).optional(),
                    observed_tool_ms: z.never().optional(),
                    permission_mode: z
                      .lazy(() => PermissionModeSchema)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    project: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    schema_version: z
                      .union([z.literal("1.0"), z.literal("1.1")])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    session: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    session_id: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
                    started_at: z.never().optional(),
                    startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
                    status: z
                      .union([z.literal("ok"), z.literal("planned")])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    text: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    text_chars: z.union([z.int().gte(0), z.null()]).optional(),
                    text_source: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    time_to_first_token_ms: z.never().optional(),
                    timestamp: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    tool_ms: z.never().optional(),
                    usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
                    variant: z.union([z.string(), z.null()]).optional(),
                    work: z.union([z.lazy(() => RunWorkSchema), z.null()]).optional(),
                  }),
                  z.union([
                    z.looseObject({
                      schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
                    }),
                    z.looseObject({
                      domain: z.null().optional(),
                      event: z
                        .looseObject({
                          category: z.null().optional(),
                          chars: z.null().optional(),
                        })
                        .optional(),
                      events: z
                        .union([
                          z.array(
                            z.looseObject({
                              category: z.null().optional(),
                              chars: z.null().optional(),
                            }),
                          ),
                          z.null(),
                        ])
                        .optional(),
                      text_chars: z.null().optional(),
                    }),
                  ]),
                ),
                z.intersection(
                  z.looseObject({
                    domain: z
                      .union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()])
                      .optional(),
                    duration_ms: z
                      .union([z.int().gte(0), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    error: z
                      .union([
                        z
                          .string()
                          .min(1)
                          .refine((value) => [...value].length <= 2048, {
                            message: "Too long: expected at most 2048 characters",
                          }),
                        z.null(),
                      ])
                      .optional(),
                    events: z
                      .union([
                        z.array(
                          z.looseObject({
                            index: z
                              .int()
                              .gte(0)
                              .refine((value) => value !== undefined, { message: "Required" }),
                            input: z.unknown().refine((value) => value !== undefined, { message: "Required" }),
                            kind: z.string().refine((value) => value !== undefined, { message: "Required" }),
                            name: z
                              .union([z.string(), z.null()])
                              .refine((value) => value !== undefined, { message: "Required" }),
                            output: z
                              .union([z.string(), z.null()])
                              .refine((value) => value !== undefined, { message: "Required" }),
                          }),
                        ),
                        z.null(),
                      ])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    exit_code: z
                      .union([z.int(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    failure_kind: z
                      .union([z.lazy(() => FailureKindSchema), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    finished_at: z.union([z.string(), z.null()]).optional(),
                    harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    harness_id: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    history_id: z
                      .string()
                      .min(36)
                      .regex(
                        new RegExp(
                          "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$",
                          "u",
                        ),
                      )
                      .refine((value) => [...value].length <= 36, {
                        message: "Too long: expected at most 36 characters",
                      })
                      .refine((value) => value !== undefined, { message: "Required" }),
                    labels: z.lazy(() => HistoryLabelsSchema).optional(),
                    model: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    model_ms: z.union([z.int().gte(0), z.null()]).optional(),
                    name: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    observed_model: z.union([z.string(), z.null()]).optional(),
                    observed_tool_ms: z.union([z.int().gte(0), z.null()]).optional(),
                    permission_mode: z
                      .lazy(() => PermissionModeSchema)
                      .refine((value) => value !== undefined, { message: "Required" }),
                    project: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    schema_version: z
                      .union([z.literal("0.1"), z.literal("0.2")])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    session: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    session_id: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
                    started_at: z.union([z.string(), z.null()]).optional(),
                    startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
                    status: z.lazy(() => StatusSchema).refine((value) => value !== undefined, { message: "Required" }),
                    text: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    text_chars: z.union([z.int().gte(0), z.null()]).optional(),
                    text_source: z
                      .union([z.string(), z.null()])
                      .refine((value) => value !== undefined, { message: "Required" }),
                    time_to_first_token_ms: z.union([z.int().gte(0), z.null()]).optional(),
                    timestamp: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    tool_ms: z.union([z.int().gte(0), z.null()]).optional(),
                    usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
                    variant: z.union([z.string(), z.null()]).optional(),
                    work: z.union([z.lazy(() => RunWorkSchema), z.null()]).optional(),
                  }),
                  z.union([
                    z.looseObject({
                      schema_version: z.union([z.literal("1.14"), z.literal("1.15"), z.literal("1.16")]).optional(),
                    }),
                    z.looseObject({
                      domain: z.null().optional(),
                      event: z
                        .looseObject({
                          category: z.null().optional(),
                          chars: z.null().optional(),
                        })
                        .optional(),
                      events: z
                        .union([
                          z.array(
                            z.looseObject({
                              category: z.null().optional(),
                              chars: z.null().optional(),
                            }),
                          ),
                          z.null(),
                        ])
                        .optional(),
                      text_chars: z.null().optional(),
                    }),
                  ]),
                ),
              ]),
              z.union([
                z.looseObject({
                  error: z.null().optional(),
                }),
                z.intersection(
                  z.looseObject({
                    error: z.string().refine((value) => value !== undefined, { message: "Required" }),
                    schema_version: z
                      .union([
                        z.literal("1.3"),
                        z.literal("1.4"),
                        z.literal("1.5"),
                        z.literal("1.6"),
                        z.literal("1.7"),
                        z.literal("1.8"),
                        z.literal("1.9"),
                        z.literal("1.10"),
                        z.literal("1.11"),
                        z.literal("1.12"),
                        z.literal("1.13"),
                        z.literal("1.14"),
                        z.literal("1.15"),
                        z.literal("1.16"),
                      ])
                      .refine((value) => value !== undefined, { message: "Required" }),
                  }),
                  z.union([
                    z.looseObject({
                      status: z
                        .union([
                          z.literal("nonzero"),
                          z.literal("timeout"),
                          z.literal("cancelled"),
                          z.literal("spawn-error"),
                          z.literal("skipped"),
                        ])
                        .optional(),
                    }),
                    z.looseObject({
                      failure_kind: z
                        .literal("tool_deferred")
                        .refine((value) => value !== undefined, { message: "Required" }),
                    }),
                  ]),
                ),
              ]),
            ),
            z.union([
              z.looseObject({
                work: z.null().optional(),
              }),
              z.looseObject({
                schema_version: z
                  .union([
                    z.literal("1.7"),
                    z.literal("1.8"),
                    z.literal("1.9"),
                    z.literal("1.10"),
                    z.literal("1.11"),
                    z.literal("1.12"),
                    z.literal("1.13"),
                    z.literal("1.14"),
                    z.literal("1.15"),
                    z.literal("1.16"),
                  ])
                  .refine((value) => value !== undefined, { message: "Required" }),
                status: z.union([z.literal("nonzero"), z.literal("timeout"), z.literal("cancelled")]).optional(),
                work: z
                  .union([z.literal("done"), z.literal("none")])
                  .refine((value) => value !== undefined, { message: "Required" }),
              }),
            ]),
          ),
          z.union([
            z.looseObject({
              observed_model: z.null().optional(),
            }),
            z.looseObject({
              observed_model: z.string().refine((value) => value !== undefined, { message: "Required" }),
              schema_version: z
                .union([
                  z.literal("1.8"),
                  z.literal("1.9"),
                  z.literal("1.10"),
                  z.literal("1.11"),
                  z.literal("1.12"),
                  z.literal("1.13"),
                  z.literal("1.14"),
                  z.literal("1.15"),
                  z.literal("1.16"),
                ])
                .refine((value) => value !== undefined, { message: "Required" }),
            }),
          ]),
        ),
        z.union([
          z.looseObject({
            startup: z.null().optional(),
          }),
          z.looseObject({
            schema_version: z.literal("1.16").refine((value) => value !== undefined, { message: "Required" }),
            startup: z.looseObject({}).refine((value) => value !== undefined, { message: "Required" }),
          }),
        ]),
      ),
      z.union([
        z.looseObject({
          skills: z.never().optional(),
        }),
        z.looseObject({
          schema_version: z
            .union([z.literal("1.13"), z.literal("1.14"), z.literal("1.15"), z.literal("1.16")])
            .refine((value) => value !== undefined, { message: "Required" }),
          skills: z.array(z.looseObject({})).refine((value) => value !== undefined, { message: "Required" }),
        }),
      ]),
    ),
    z.union([
      z.looseObject({
        status: z
          .union([
            z.literal("ok"),
            z.literal("nonzero"),
            z.literal("timeout"),
            z.literal("spawn-error"),
            z.literal("skipped"),
            z.literal("planned"),
          ])
          .optional(),
      }),
      z.looseObject({
        schema_version: z
          .union([
            z.literal("1.4"),
            z.literal("1.5"),
            z.literal("1.6"),
            z.literal("1.7"),
            z.literal("1.8"),
            z.literal("1.9"),
            z.literal("1.10"),
            z.literal("1.11"),
            z.literal("1.12"),
            z.literal("1.13"),
            z.literal("1.14"),
            z.literal("1.15"),
            z.literal("1.16"),
          ])
          .refine((value) => value !== undefined, { message: "Required" }),
      }),
    ]),
  ),
  z.union([
    z.looseObject({
      failure_kind: z
        .union([
          z.literal(null),
          z.literal("auth"),
          z.literal("rate_limit"),
          z.literal("model_not_found"),
          z.literal("quota"),
          z.literal("tool_deferred"),
        ])
        .optional(),
      schema_version: z
        .union([z.literal("1.0"), z.literal("1.1"), z.literal("1.2"), z.literal("1.3"), z.literal("1.4")])
        .refine((value) => value !== undefined, { message: "Required" }),
    }),
    z.looseObject({
      failure_kind: z
        .union([
          z.literal(null),
          z.literal("auth"),
          z.literal("rate_limit"),
          z.literal("model_not_found"),
          z.literal("quota"),
          z.literal("session_not_found"),
          z.literal("tool_deferred"),
        ])
        .optional(),
      schema_version: z.literal("1.5").refine((value) => value !== undefined, { message: "Required" }),
    }),
    z.looseObject({
      failure_kind: z
        .union([
          z.literal(null),
          z.literal("auth"),
          z.literal("rate_limit"),
          z.literal("model_not_found"),
          z.literal("quota"),
          z.literal("session_not_found"),
          z.literal("tool_deferred"),
          z.literal("untrusted_directory"),
          z.literal("input_too_large"),
        ])
        .optional(),
      schema_version: z
        .union([z.literal("1.6"), z.literal("1.7")])
        .refine((value) => value !== undefined, { message: "Required" }),
    }),
    z.looseObject({
      failure_kind: z
        .union([
          z.literal(null),
          z.literal("auth"),
          z.literal("rate_limit"),
          z.literal("model_not_found"),
          z.literal("quota"),
          z.literal("session_not_found"),
          z.literal("tool_deferred"),
          z.literal("untrusted_directory"),
          z.literal("input_too_large"),
          z.literal("model_mismatch"),
        ])
        .optional(),
      schema_version: z.literal("1.8").refine((value) => value !== undefined, { message: "Required" }),
    }),
    z.looseObject({
      failure_kind: z
        .union([
          z.literal(null),
          z.literal("auth"),
          z.literal("rate_limit"),
          z.literal("model_not_found"),
          z.literal("quota"),
          z.literal("session_not_found"),
          z.literal("tool_deferred"),
          z.literal("untrusted_directory"),
          z.literal("input_too_large"),
          z.literal("model_mismatch"),
          z.literal("server_overloaded"),
        ])
        .optional(),
      schema_version: z.literal("1.9").refine((value) => value !== undefined, { message: "Required" }),
    }),
    z.looseObject({
      failure_kind: z
        .union([
          z.literal(null),
          z.literal("auth"),
          z.literal("rate_limit"),
          z.literal("model_not_found"),
          z.literal("quota"),
          z.literal("session_not_found"),
          z.literal("tool_deferred"),
          z.literal("untrusted_directory"),
          z.literal("input_too_large"),
          z.literal("model_mismatch"),
          z.literal("server_overloaded"),
          z.literal("app_server_lost"),
        ])
        .optional(),
      schema_version: z
        .union([z.literal("1.10"), z.literal("1.11")])
        .refine((value) => value !== undefined, { message: "Required" }),
    }),
    z.looseObject({
      failure_kind: z
        .union([
          z.literal(null),
          z.literal("auth"),
          z.literal("rate_limit"),
          z.literal("model_not_found"),
          z.literal("quota"),
          z.literal("session_not_found"),
          z.literal("tool_deferred"),
          z.literal("untrusted_directory"),
          z.literal("input_too_large"),
          z.literal("model_mismatch"),
          z.literal("server_overloaded"),
          z.literal("app_server_lost"),
          z.literal("unsupported_input"),
        ])
        .optional(),
      schema_version: z
        .union([z.literal("1.12"), z.literal("1.13")])
        .refine((value) => value !== undefined, { message: "Required" }),
    }),
    z.looseObject({
      failure_kind: z
        .union([
          z.literal(null),
          z.literal("billing"),
          z.literal("auth"),
          z.literal("rate_limit"),
          z.literal("model_not_found"),
          z.literal("quota"),
          z.literal("session_not_found"),
          z.literal("tool_deferred"),
          z.literal("untrusted_directory"),
          z.literal("input_too_large"),
          z.literal("model_mismatch"),
          z.literal("server_overloaded"),
          z.literal("app_server_lost"),
          z.literal("unsupported_input"),
        ])
        .optional(),
      schema_version: z.literal("1.14").refine((value) => value !== undefined, { message: "Required" }),
    }),
    z.looseObject({
      failure_kind: z
        .union([
          z.literal(null),
          z.literal("billing"),
          z.literal("sandbox"),
          z.literal("auth"),
          z.literal("rate_limit"),
          z.literal("model_not_found"),
          z.literal("quota"),
          z.literal("session_not_found"),
          z.literal("tool_deferred"),
          z.literal("untrusted_directory"),
          z.literal("input_too_large"),
          z.literal("model_mismatch"),
          z.literal("server_overloaded"),
          z.literal("app_server_lost"),
          z.literal("unsupported_input"),
        ])
        .optional(),
      schema_version: z
        .union([z.literal("1.15"), z.literal("1.16")])
        .refine((value) => value !== undefined, { message: "Required" }),
    }),
  ]),
) as unknown as z.ZodType<HistoryRecord>;

export const HistoryReindexOptionsSchema: z.ZodType<HistoryReindexOptions> = z.strictObject({
  config: z.array(z.string()).optional(),
  historyDir: z.string().optional(),
  noConfig: z.boolean().optional(),
});

export const HistoryReindexReportSchema: z.ZodType<HistoryReindexReport> = z.looseObject({
  entries_added: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
  files_read: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
  segments: z
    .array(z.lazy(() => SegmentReindexSummarySchema))
    .refine((value) => value !== undefined, { message: "Required" }),
  unreadable: z
    .array(z.lazy(() => UnreadableSessionFileSchema))
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const HistorySessionSummarySchema: z.ZodType<HistorySessionSummary> = z.looseObject({
  harnesses: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  id: z.string().refine((value) => value !== undefined, { message: "Required" }),
  labels: z.lazy(() => HistoryLabelsSchema).optional(),
  name: z.string().refine((value) => value !== undefined, { message: "Required" }),
  path: z.string().refine((value) => value !== undefined, { message: "Required" }),
  project: z.string().refine((value) => value !== undefined, { message: "Required" }),
  record_count: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
  running: z.boolean().optional(),
  started: z.string().refine((value) => value !== undefined, { message: "Required" }),
});

export const HistoryShowEntriesSchema: z.ZodType<HistoryShowEntries> = z.array(z.lazy(() => HistoryShowEntrySchema));

export const HistoryShowEntrySchema: z.ZodType<HistoryShowEntry> = z.union([
  z.lazy(() => HistoryRecordSchema),
  z.lazy(() => IncompleteHistoryRunSchema),
]) as unknown as z.ZodType<HistoryShowEntry>;

export const HistoryStreamEnvelopeSchema: z.ZodType<HistoryStreamEnvelope> = z.union([
  z.looseObject({
    record: z.lazy(() => HistoryRecordSchema).refine((value) => value !== undefined, { message: "Required" }),
    type: z.literal("record").refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    line: z.lazy(() => HistoryEventLineSchema).refine((value) => value !== undefined, { message: "Required" }),
    type: z.literal("event").refine((value) => value !== undefined, { message: "Required" }),
  }),
]);

export const HistoryWatchOptionsSchema: z.ZodType<HistoryWatchOptions> = z.strictObject({
  after: z
    .string()
    .min(36)
    .regex(
      new RegExp("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$", "u"),
    )
    .refine((value) => [...value].length <= 36, { message: "Too long: expected at most 36 characters" })
    .optional(),
  allProjects: z.boolean().optional(),
  config: z.array(z.string()).optional(),
  events: z.boolean().optional(),
  historyDir: z.string().optional(),
  labels: z.lazy(() => HistoryLabelsSchema).optional(),
  noConfig: z.boolean().optional(),
  project: z.string().optional(),
  session: z
    .union([
      z
        .string()
        .min(1)
        .regex(
          new RegExp(
            "^(?:[a-z0-9-]+|[a-z0-9-]+-(?:[0-9]{4}(?:(?:0[13578]|1[02])(?:0[1-9]|[12][0-9]|3[01])|(?:0[469]|11)(?:0[1-9]|[12][0-9]|30)|02(?:0[1-9]|1[0-9]|2[0-8]))|(?:[0-9]{2}(?:0[48]|[2468][048]|[13579][26])|(?:[02468][048]|[13579][26])00)0229)T(?:[01][0-9]|2[0-3])[0-5][0-9][0-5][0-9]Z-[0-9]+)$",
            "u",
          ),
        )
        .refine((value) => !new RegExp("[^A-Za-z0-9-]|^-|-$|--", "u").test(value), {
          message: "Invalid string: must not contain [^A-Za-z0-9-]|^-|-$|--",
        }),
      z.null(),
    ])
    .optional(),
  variant: z.string().optional(),
  window: z.union([z.lazy(() => HistoryWindowSchema), z.null()]).optional(),
});

export const HistoryWindowSchema: z.ZodType<HistoryWindow> = z.union([
  z.strictObject({
    recent: z
      .strictObject({
        days: z
          .int()
          .gte(1)
          .refine((value) => value !== undefined, { message: "Required" }),
      })
      .refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.strictObject({
    since: z
      .string()
      .min(10)
      .regex(
        new RegExp(
          "^(?:[1-9][0-9]{3}-(?:(?:0[13578]|1[02])-(?:0[1-9]|[12][0-9]|3[01])|(?:0[469]|11)-(?:0[1-9]|[12][0-9]|30)|02-(?:0[1-9]|1[0-9]|2[0-8]))|(?:[1-9][0-9](?:0[48]|[2468][048]|[13579][26])|(?:1[26]|2[048]|3[26]|4[048]|5[26]|6[048]|7[26]|8[048]|9[26])00)-02-29)$",
          "u",
        ),
      )
      .refine((value) => [...value].length <= 10, { message: "Too long: expected at most 10 characters" })
      .refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.literal("allTime"),
]);

export const HookEntrySchema: z.ZodType<HookEntry> = z.strictObject({
  command: z.string().refine((value) => value !== undefined, { message: "Required" }),
  event: z.union([z.lazy(() => HookEventSchema), z.null()]).optional(),
  harnesses: z.union([z.array(z.string()), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  matcher: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  plugin_name: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  timeout: z.union([z.int().gte(0), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
});

export const HookEventSchema: z.ZodType<HookEvent> = z.union([
  z.literal("pre-tool"),
  z.literal("post-tool"),
  z.literal("user-prompt"),
  z.literal("user-answer"),
  z.literal("turn-end"),
]);

export const HookFileResultSchema: z.ZodType<HookFileResult> = z.looseObject({
  file: z.string().refine((value) => value !== undefined, { message: "Required" }),
  status: z.lazy(() => FileStatusSchema).refine((value) => value !== undefined, { message: "Required" }),
});

export const IdentitySelectorSchema: z.ZodType<IdentitySelector> = z.union([
  z.looseObject({
    env: z.string().refine((value) => value !== undefined, { message: "Required" }),
    kind: z.literal("env_path").refine((value) => value !== undefined, { message: "Required" }),
    path: z.string().refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    env: z.string().refine((value) => value !== undefined, { message: "Required" }),
    kind: z.literal("env_secret").refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    kind: z.literal("ambient").refine((value) => value !== undefined, { message: "Required" }),
  }),
]);

export const IncompleteHistoryRunSchema: z.ZodType<IncompleteHistoryRun> = z.looseObject({
  events: z
    .array(z.lazy(() => ActionEventSchema))
    .min(1)
    .refine((value) => value !== undefined, { message: "Required" }),
  harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
  run_id: z
    .string()
    .min(36)
    .regex(
      new RegExp("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$", "u"),
    )
    .refine((value) => [...value].length <= 36, { message: "Too long: expected at most 36 characters" })
    .refine((value) => value !== undefined, { message: "Required" }),
  type: z.lazy(() => IncompleteRunTypeSchema).refine((value) => value !== undefined, { message: "Required" }),
});

export const IncompleteRunTypeSchema: z.ZodType<IncompleteRunType> = z.literal("incomplete");

export const InitOptionsSchema: z.ZodType<InitOptions> = z.strictObject({
  force: z.boolean().optional(),
  path: z.string().optional(),
});

export const InterruptOptionsSchema: z.ZodType<InterruptOptions> = z.strictObject({
  cwd: z.string().optional(),
  input: z.string().optional(),
  session: z
    .string()
    .min(1)
    .refine((value) => value !== undefined, { message: "Required" }),
  sessionDir: z.string().optional(),
});

export const InterruptResponseSchema: z.ZodType<InterruptResponse> = z.union([
  z.looseObject({
    error: z.never().optional(),
    mechanism: z.lazy(() => ControlShapeSchema).refine((value) => value !== undefined, { message: "Required" }),
    ok: z.literal(true).refine((value) => value !== undefined, { message: "Required" }),
    reason: z.never().optional(),
    redirected: z.boolean().optional(),
    v: z.literal(2).refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    error: z.string().refine((value) => value !== undefined, { message: "Required" }),
    mechanism: z.never().optional(),
    ok: z.literal(false).refine((value) => value !== undefined, { message: "Required" }),
    reason: z.lazy(() => ControlReasonSchema).refine((value) => value !== undefined, { message: "Required" }),
    redirected: z.literal(false).optional(),
    v: z.literal(2).refine((value) => value !== undefined, { message: "Required" }),
  }),
]);

export const KeyringDeclarationSchema: z.ZodType<KeyringDeclaration> = z.strictObject({
  account: z.string().refine((value) => value !== undefined, { message: "Required" }),
  service: z.string().refine((value) => value !== undefined, { message: "Required" }),
});

export const ListReportSchema: z.ZodType<ListReport> = z.looseObject({
  harnesses: z.array(z.lazy(() => HarnessInfoSchema)).refine((value) => value !== undefined, { message: "Required" }),
  schema_version: z.string().refine((value) => value !== undefined, { message: "Required" }),
});

export const MigrationSummarySchema: z.ZodType<MigrationSummary> = z.looseObject({
  already_current: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
  path: z.string().refine((value) => value !== undefined, { message: "Required" }),
  records_migrated: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
  skipped: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const MockOptionsSchema: z.ZodType<MockOptions> = z.strictObject({
  event: z.string().refine((value) => value !== undefined, { message: "Required" }),
  harness: z
    .string()
    .min(1)
    .refine((value) => value !== undefined, { message: "Required" }),
  rules: z.string().optional(),
  spyFile: z.string().optional(),
});

export const ModeHeadlessSchema: z.ZodType<ModeHeadless> = z.union([z.literal("clean"), z.literal("hangs")]);

export const ModeInfoSchema: z.ZodType<ModeInfo> = z.looseObject({
  headless: z.lazy(() => ModeHeadlessSchema).refine((value) => value !== undefined, { message: "Required" }),
  mode: z.lazy(() => PermissionModeSchema).refine((value) => value !== undefined, { message: "Required" }),
});

export const OutputFormatSchema: z.ZodType<OutputFormat> = z.union([
  z.literal("text"),
  z.literal("json"),
  z.literal("stream-json"),
]);

export const OverlayTimingsSchema: z.ZodType<OverlayTimings> = z.looseObject({
  build_ms: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
  teardown_ms: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const PermissionModeSchema: z.ZodType<PermissionMode> = z.union([
  z.literal("read-only"),
  z.literal("plan"),
  z.literal("default"),
  z.literal("edit"),
  z.literal("auto"),
  z.literal("bypass"),
]);

export const QuotaAmountSchema: z.ZodType<QuotaAmount> = z.int().gte(0);

export const QuotaCountersSchema: z.ZodType<QuotaCounters> = z.looseObject({
  entitlement: z.lazy(() => QuotaAmountSchema).refine((value) => value !== undefined, { message: "Required" }),
  has_quota: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  overage_permitted: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  remaining: z.int().refine((value) => value !== undefined, { message: "Required" }),
  unit: z.lazy(() => QuotaUnitSchema).refine((value) => value !== undefined, { message: "Required" }),
  used: z.lazy(() => QuotaAmountSchema).refine((value) => value !== undefined, { message: "Required" }),
});

export const QuotaUnitSchema: z.ZodType<QuotaUnit> = z.union([z.literal("ai_credits"), z.literal("unspecified")]);

export const ResetCreditSchema: z.ZodType<ResetCredit> = z.looseObject({
  description: z.union([z.string(), z.null()]).optional(),
  expires_at: z.union([z.lazy(() => UtcInstantSchema), z.null()]).optional(),
  granted_at: z.lazy(() => UtcInstantSchema).refine((value) => value !== undefined, { message: "Required" }),
  id: z.string().refine((value) => value !== undefined, { message: "Required" }),
  reset_type: z.string().refine((value) => value !== undefined, { message: "Required" }),
  status: z.string().refine((value) => value !== undefined, { message: "Required" }),
  title: z.union([z.string(), z.null()]).optional(),
});

export const ResetCreditsSchema: z.ZodType<ResetCredits> = z.union([
  z.looseObject({
    available_count: z
      .int()
      .gte(0)
      .refine((value) => value !== undefined, { message: "Required" }),
    credits: z.union([z.array(z.lazy(() => ResetCreditSchema)), z.null()]).optional(),
    state: z.literal("reported").refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    reason: z.lazy(() => ResetCreditsUnknownSchema).refine((value) => value !== undefined, { message: "Required" }),
    state: z.literal("unknown").refine((value) => value !== undefined, { message: "Required" }),
  }),
]);

export const ResetCreditsUnknownSchema: z.ZodType<ResetCreditsUnknown> = z.union([
  z.looseObject({
    kind: z.literal("no_reader").refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    kind: z.literal("no_answer").refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    kind: z.literal("not_reported").refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    kind: z.literal("unreadable").refine((value) => value !== undefined, { message: "Required" }),
    message: z.string().refine((value) => value !== undefined, { message: "Required" }),
  }),
]);

export const RuleChangeSchema: z.ZodType<RuleChange> = z.looseObject({
  list: z.union([z.lazy(() => RuleListSchema), z.null()]).optional(),
  rule: z.string().refine((value) => value !== undefined, { message: "Required" }),
});

export const RuleListSchema: z.ZodType<RuleList> = z.union([z.literal("allowed_tools"), z.literal("denied_tools")]);

export const RunModeSchema: z.ZodType<RunMode> = z.union([z.literal("parallel"), z.literal("fallback")]);

export const RunOptionsSchema: z.ZodType<RunOptions> = z.strictObject({
  all: z.boolean().optional(),
  autoCompactTokens: z.int().gte(1).optional(),
  batchPrompts: z.array(z.string()).optional(),
  batchStrategy: z.lazy(() => BatchStrategySchema).optional(),
  bins: z.record(z.string(), z.string()).optional(),
  config: z.array(z.string()).optional(),
  control: z.boolean().optional(),
  cwd: z.string().optional(),
  env: z.record(z.string(), z.string()).optional(),
  events: z.boolean().optional(),
  exclude: z.array(z.string()).optional(),
  fork: z.boolean().optional(),
  harnesses: z.array(z.string()).optional(),
  history: z.boolean().optional(),
  historyDir: z.string().optional(),
  historyLabels: z.lazy(() => HistoryLabelsSchema).optional(),
  historyName: z.string().optional(),
  historyPointerFile: z.string().min(1).optional(),
  images: z.array(z.string()).optional(),
  maxParallel: z.int().gte(0).optional(),
  mockHarnesses: z.array(z.string()).optional(),
  mockRules: z.string().optional(),
  mode: z.lazy(() => PermissionModeSchema).optional(),
  models: z.array(z.string()).optional(),
  noConfig: z.boolean().optional(),
  noHistory: z.boolean().optional(),
  noMcp: z.boolean().optional(),
  noSkills: z.boolean().optional(),
  outputDir: z.string().optional(),
  outputFormat: z.lazy(() => OutputFormatSchema).optional(),
  passthrough: z.array(z.string()).optional(),
  permitPrompts: z.boolean().optional(),
  printCommand: z.boolean().optional(),
  prompt: z
    .string()
    .min(1)
    .refine((value) => value !== undefined, { message: "Required" }),
  promptFiles: z.array(z.string()).optional(),
  reasoning: z.string().optional(),
  replaceSystem: z.boolean().optional(),
  requireAvailable: z.boolean().optional(),
  requireSkills: z.array(z.string()).optional(),
  resume: z.string().optional(),
  runMode: z.lazy(() => RunModeSchema).optional(),
  schema: z.string().optional(),
  schemaMaxRetries: z.int().gte(0).optional(),
  serverOverloadedMaxRetries: z.int().gte(0).optional(),
  session: z.string().optional(),
  sessionDir: z.string().optional(),
  spyFile: z.string().optional(),
  system: z.string().optional(),
  systemFile: z.string().optional(),
  timeoutSeconds: z.int().gte(0).optional(),
  toolSet: z
    .array(z.lazy(() => ToolClassSchema))
    .min(1)
    .optional(),
});

export const RunReportSchema: z.ZodType<RunReport> = z.looseObject({
  batch: z
    .union([z.lazy(() => BatchReportSchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  bypass_permissions: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  config_files: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  control: z
    .union([z.lazy(() => ControlReportSchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  dry_run: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  fallback: z
    .union([z.lazy(() => FallbackReportSchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  fork: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  history_file: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  mock_rules: z.unknown().refine((value) => value !== undefined, { message: "Required" }),
  model: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  models: z.union([z.array(z.string()), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  oneharness_version: z.string().refine((value) => value !== undefined, { message: "Required" }),
  permission_mode: z.lazy(() => PermissionModeSchema).refine((value) => value !== undefined, { message: "Required" }),
  prompt: z.string().refine((value) => value !== undefined, { message: "Required" }),
  results: z.array(z.lazy(() => RunResultSchema)).refine((value) => value !== undefined, { message: "Required" }),
  resume: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  schema: z.unknown().refine((value) => value !== undefined, { message: "Required" }),
  schema_max_retries: z
    .union([z.int().gte(0), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  schema_version: z.string().refine((value) => value !== undefined, { message: "Required" }),
  session: z
    .union([z.lazy(() => SessionReportSchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  spy_file: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
});

export const RunResultSchema: z.ZodType<RunResult> = z.looseObject({
  available: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  bin: z.string().refine((value) => value !== undefined, { message: "Required" }),
  calls: z.union([z.array(z.lazy(() => UsageSchema)), z.null()]).optional(),
  codex_reindex: z.union([z.lazy(() => CodexReindexSchema), z.null()]).optional(),
  command: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  diagnostics: z.array(z.lazy(() => DiagnosticSchema)).optional(),
  domain: z.union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()]).optional(),
  duration_ms: z.union([z.int().gte(0), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  error: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  events: z
    .union([z.array(z.lazy(() => ActionEventSchema)), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  events_source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  exit_code: z.union([z.int(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  failure_kind: z
    .union([z.lazy(() => FailureKindSchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  failure_kind_source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
  harness_id: z.string().refine((value) => value !== undefined, { message: "Required" }),
  model: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  observed_model: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  output_format: z.lazy(() => OutputFormatSchema).refine((value) => value !== undefined, { message: "Required" }),
  overlay_env: z.record(z.string(), z.string()).optional(),
  overlay_timings: z.union([z.lazy(() => OverlayTimingsSchema), z.null()]).optional(),
  prompt: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  schema_attempts: z.union([z.int().gte(0), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  schema_error: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  schema_valid: z.union([z.boolean(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  session_id: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  skills: z.array(z.lazy(() => SkillDeliverySchema)).optional(),
  skills_invoked: z
    .union([z.array(z.string()), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  startup: z.union([z.lazy(() => TurnStartupSchema), z.null()]).optional(),
  status: z.lazy(() => StatusSchema).refine((value) => value !== undefined, { message: "Required" }),
  stderr: z.string().refine((value) => value !== undefined, { message: "Required" }),
  stdout: z.string().refine((value) => value !== undefined, { message: "Required" }),
  structured: z.unknown().refine((value) => value !== undefined, { message: "Required" }),
  telemetry: z
    .union([z.lazy(() => ExecutionTelemetrySchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  text: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  text_chars: z.union([z.int().gte(0), z.null()]).optional(),
  text_source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  usage: z.lazy(() => UsageSchema).refine((value) => value !== undefined, { message: "Required" }),
  usage_source: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  variant: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  work: z
    .union([z.lazy(() => RunWorkSchema), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const RunStreamEnvelopeSchema: z.ZodType<RunStreamEnvelope> = z.union([
  z.looseObject({
    domain: z.union([z.string().regex(new RegExp("^[a-z0-9-]+(?![\\s\\S])", "u")), z.null()]).optional(),
    harness_id: z
      .string()
      .regex(
        new RegExp(
          "^(claude-code|codex|opencode|goose|qwen|crush|copilot|cursor)(:[A-Za-z0-9][A-Za-z0-9_-]{0,63})?$",
          "u",
        ),
      )
      .refine((value) => !new RegExp("[^A-Za-z0-9:_-]", "u").test(value), {
        message: "Invalid string: must not contain [^A-Za-z0-9:_-]",
      })
      .refine((value) => value !== undefined, { message: "Required" }),
    history_dir: z
      .string()
      .regex(new RegExp("^(/|[A-Za-z]:[\\\\/]|\\\\\\\\[^\\\\/]+[\\\\/][^\\\\/]+)", "u"))
      .refine((value) => !new RegExp("[\\u0000-\\u001F\\u007F-\\u009F]", "u").test(value), {
        message: "Invalid string: must not contain [\\u0000-\\u001F\\u007F-\\u009F]",
      })
      .refine((value) => value !== undefined, { message: "Required" }),
    history_id: z
      .string()
      .min(36)
      .regex(
        new RegExp("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$", "u"),
      )
      .refine((value) => [...value].length <= 36, { message: "Too long: expected at most 36 characters" })
      .refine((value) => value !== undefined, { message: "Required" }),
    history_project: z
      .string()
      .min(1)
      .refine((value) => !new RegExp("(^\\.\\.?$|[^A-Za-z0-9._-])", "u").test(value), {
        message: "Invalid string: must not contain (^\\.\\.?$|[^A-Za-z0-9._-])",
      })
      .refine((value) => value !== undefined, { message: "Required" }),
    history_session: z
      .string()
      .min(1)
      .refine((value) => !new RegExp("(^\\.\\.?$|[^A-Za-z0-9._-])", "u").test(value), {
        message: "Invalid string: must not contain (^\\.\\.?$|[^A-Za-z0-9._-])",
      })
      .refine((value) => value !== undefined, { message: "Required" }),
    type: z.literal("run-started").refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    harness_id: z
      .string()
      .regex(
        new RegExp(
          "^(claude-code|codex|opencode|goose|qwen|crush|copilot|cursor)(:[A-Za-z0-9][A-Za-z0-9_-]{0,63})?$",
          "u",
        ),
      )
      .refine((value) => !new RegExp("[^A-Za-z0-9:_-]", "u").test(value), {
        message: "Invalid string: must not contain [^A-Za-z0-9:_-]",
      })
      .refine((value) => value !== undefined, { message: "Required" }),
    reindex: z.lazy(() => CodexReindexSchema).refine((value) => value !== undefined, { message: "Required" }),
    type: z.literal("codex-reindex").refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    event: z.lazy(() => ActionEventSchema).refine((value) => value !== undefined, { message: "Required" }),
    type: z.literal("event").refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    report: z.lazy(() => RunReportSchema).refine((value) => value !== undefined, { message: "Required" }),
    type: z.literal("result").refine((value) => value !== undefined, { message: "Required" }),
  }),
]);

export const RunWorkSchema: z.ZodType<RunWork> = z.union([z.literal("done"), z.literal("none")]);

export const SegmentReindexSummarySchema: z.ZodType<SegmentReindexSummary> = z.looseObject({
  added: z
    .int()
    .gte(0)
    .refine((value) => value !== undefined, { message: "Required" }),
  path: z.string().refine((value) => value !== undefined, { message: "Required" }),
  segment: z.string().refine((value) => value !== undefined, { message: "Required" }),
});

export const SessionContextSchema: z.ZodType<SessionContext> = z.looseObject({
  context_tokens: z.union([z.int().gte(0), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  harness: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  reason: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  schema_version: z.string().refine((value) => value !== undefined, { message: "Required" }),
  session: z.string().refine((value) => value !== undefined, { message: "Required" }),
  status: z.lazy(() => ContextStatusSchema).refine((value) => value !== undefined, { message: "Required" }),
  token: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
});

export const SessionContextOptionsSchema: z.ZodType<SessionContextOptions> = z.strictObject({
  config: z.array(z.string()).optional(),
  cwd: z.string().optional(),
  noConfig: z.boolean().optional(),
  session: z
    .string()
    .min(1)
    .refine((value) => value !== undefined, { message: "Required" }),
  sessionDir: z.string().optional(),
});

export const SessionPhaseSchema: z.ZodType<SessionPhase> = z.union([z.literal("create"), z.literal("continue")]);

export const SessionReportSchema: z.ZodType<SessionReport> = z.looseObject({
  name: z.string().refine((value) => value !== undefined, { message: "Required" }),
  phase: z.lazy(() => SessionPhaseSchema).refine((value) => value !== undefined, { message: "Required" }),
  store_file: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  token: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
});

export const SettingSchema: z.ZodType<Setting> = z.union([
  z.literal("auto_compact_tokens"),
  z.literal("compact_now"),
  z.literal("tool_set"),
  z.literal("load_skills"),
  z.literal("load_mcp"),
  z.literal("images"),
  z.literal("calls"),
  z.literal("allowed_tools"),
  z.literal("replace_system"),
  z.literal("schema"),
  z.literal("required_skills"),
]);

export const SkillDeliverySchema: z.ZodType<SkillDelivery> = z.looseObject({
  delivery: z
    .union([z.literal("system"), z.literal("prompt"), z.literal("session")])
    .refine((value) => value !== undefined, { message: "Required" }),
  name: z
    .string()
    .min(1)
    .regex(new RegExp("^[a-z0-9]+(-[a-z0-9]+)*(?![\\s\\S])", "u"))
    .refine((value) => [...value].length <= 64, { message: "Too long: expected at most 64 characters" })
    .refine((value) => value !== undefined, { message: "Required" }),
  sha256: z
    .string()
    .min(64)
    .regex(new RegExp("^[0-9a-f]{64}$", "u"))
    .refine((value) => [...value].length <= 64, { message: "Too long: expected at most 64 characters" })
    .refine((value) => value !== undefined, { message: "Required" }),
  skill_md: z
    .string()
    .regex(new RegExp("^(/|\\\\\\\\|[A-Za-z]:[\\\\/])", "u"))
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const StatusSchema: z.ZodType<Status> = z.union([
  z.literal("ok"),
  z.literal("nonzero"),
  z.literal("timeout"),
  z.literal("cancelled"),
  z.literal("spawn-error"),
  z.literal("skipped"),
  z.literal("planned"),
]);

export const SyncAnswerSettingsSchema: z.ZodType<SyncAnswerSettings> = z.looseObject({
  allowed_tools: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  denied_tools: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  harness_hooks: z.union([z.looseObject({}), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  hooks: z.array(z.lazy(() => HookEntrySchema)).refine((value) => value !== undefined, { message: "Required" }),
  settings: z.union([z.looseObject({}), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
});

export const SyncHarnessPolicyReportSchema: z.ZodType<SyncHarnessPolicyReport> = z.looseObject({
  allowed_tools: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
  denied_tools: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
  hooks: z.looseObject({}).refine((value) => value !== undefined, { message: "Required" }),
  settings: z.looseObject({}).refine((value) => value !== undefined, { message: "Required" }),
  variant: z
    .record(
      z.string(),
      z.lazy(() => SyncVariantPolicyReportSchema),
    )
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const SyncOptionsSchema: z.ZodType<SyncOptions> = z.strictObject({
  check: z.boolean().optional(),
  config: z.array(z.string()).optional(),
  cwd: z.string().optional(),
  exact: z.boolean().optional(),
  global: z.boolean().optional(),
  harnesses: z.array(z.string()).optional(),
  noConfig: z.boolean().optional(),
});

export const SyncPolicyReportSchema: z.ZodType<SyncPolicyReport> = z.looseObject({
  allowed_tools: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
  denied_tools: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
  harness: z
    .record(
      z.string(),
      z.lazy(() => SyncHarnessPolicyReportSchema),
    )
    .refine((value) => value !== undefined, { message: "Required" }),
  hooks: z.lazy(() => Field11Schema).refine((value) => value !== undefined, { message: "Required" }),
});

export const SyncReportSchema: z.ZodType<SyncReport> = z.looseObject({
  check: z.boolean().refine((value) => value !== undefined, { message: "Required" }),
  config_files: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  exact: z.boolean().optional(),
  results: z.array(z.lazy(() => SyncResultSchema)).refine((value) => value !== undefined, { message: "Required" }),
  schema_version: z.string().refine((value) => value !== undefined, { message: "Required" }),
});

export const SyncResultSchema: z.ZodType<SyncResult> = z.looseObject({
  added_rules: z.array(z.lazy(() => RuleChangeSchema)).optional(),
  file: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
  hooks: z.array(z.lazy(() => HookFileResultSchema)).refine((value) => value !== undefined, { message: "Required" }),
  removed_rules: z.array(z.lazy(() => RuleChangeSchema)).optional(),
  status: z.lazy(() => SyncStatusSchema).refine((value) => value !== undefined, { message: "Required" }),
  unmapped: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  unmapped_rules: z.array(z.lazy(() => UnmappedRuleSchema)).optional(),
  unsupported_hooks: z
    .array(z.lazy(() => UnsupportedHookSchema))
    .refine((value) => value !== undefined, { message: "Required" }),
});

export const SyncStatusSchema: z.ZodType<SyncStatus> = z.union([
  z.literal("created"),
  z.literal("updated"),
  z.literal("unchanged"),
  z.literal("skipped"),
]);

export const SyncVariantPolicyReportSchema: z.ZodType<SyncVariantPolicyReport> = z.looseObject({
  allowed_tools: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
  denied_tools: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
  hooks: z.looseObject({}).refine((value) => value !== undefined, { message: "Required" }),
  settings: z.looseObject({}).refine((value) => value !== undefined, { message: "Required" }),
});

export const TimingSourceSchema: z.ZodType<TimingSource> = z.union([
  z.literal("provider_measured"),
  z.literal("stdout_observed"),
]);

export const ToolCallStatusSchema: z.ZodType<ToolCallStatus> = z.union([
  z.literal("completed"),
  z.literal("failed"),
  z.literal("timeout"),
  z.literal("interrupted"),
]);

export const ToolCategorySchema: z.ZodType<ToolCategory> = z.union([
  z.literal("shell"),
  z.literal("read"),
  z.literal("edit"),
  z.literal("search"),
  z.literal("web"),
  z.literal("agent"),
  z.literal("other"),
]);

export const ToolClassSchema: z.ZodType<ToolClass> = z.union([z.literal("shell"), z.literal("read")]);

export const TurnStartupSchema: z.ZodType<TurnStartup> = z.looseObject({
  server_ready_ms: z.union([z.int().gte(0), z.null()]).optional(),
  thread_open_sent_ms: z.union([z.int().gte(0), z.null()]).optional(),
  thread_opened_ms: z.union([z.int().gte(0), z.null()]).optional(),
  turn_started_ms: z.union([z.int().gte(0), z.null()]).optional(),
});

export const UnavailableReasonSchema: z.ZodType<UnavailableReason> = z.union([
  z.literal("api_key_auth"),
  z.literal("not_logged_in"),
  z.literal("no_windows_reported"),
  z.literal("no_plan_quota"),
  z.literal("no_headroom_reader"),
]);

export const UnknownReasonSchema: z.ZodType<UnknownReason> = z.union([
  z.looseObject({
    kind: z.literal("unprobed").refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    kind: z.literal("probe_failed").refine((value) => value !== undefined, { message: "Required" }),
    message: z.string().refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    bin: z.string().refine((value) => value !== undefined, { message: "Required" }),
    kind: z.literal("binary_missing").refine((value) => value !== undefined, { message: "Required" }),
  }),
]);

export const UnmappedRuleSchema: z.ZodType<UnmappedRule> = z.looseObject({
  list: z.lazy(() => RuleListSchema).refine((value) => value !== undefined, { message: "Required" }),
  reason: z.string().refine((value) => value !== undefined, { message: "Required" }),
  rule: z.string().refine((value) => value !== undefined, { message: "Required" }),
});

export const UnreadableSessionFileSchema: z.ZodType<UnreadableSessionFile> = z.looseObject({
  error: z.string().refine((value) => value !== undefined, { message: "Required" }),
  path: z.string().refine((value) => value !== undefined, { message: "Required" }),
});

export const UnsupportedHookSchema: z.ZodType<UnsupportedHook> = z.looseObject({
  event: z.lazy(() => HookEventSchema).refine((value) => value !== undefined, { message: "Required" }),
  reason: z.string().refine((value) => value !== undefined, { message: "Required" }),
});

export const UsageSchema: z.ZodType<Usage> = z.looseObject({
  cache_read_tokens: z
    .union([z.int().gte(0), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  cache_write_tokens: z
    .union([z.int().gte(0), z.null()])
    .refine((value) => value !== undefined, { message: "Required" }),
  cost_usd: z.union([z.number(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  input_tokens: z.union([z.int().gte(0), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  output_tokens: z.union([z.int().gte(0), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
});

export const UsageAvailabilitySchema: z.ZodType<UsageAvailability> = z.union([
  z.looseObject({
    state: z.literal("available").refine((value) => value !== undefined, { message: "Required" }),
    windows: z.lazy(() => WindowsSchema).refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    reason: z.lazy(() => UnavailableReasonSchema).refine((value) => value !== undefined, { message: "Required" }),
    state: z.literal("unavailable").refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    reason: z.lazy(() => UnknownReasonSchema).refine((value) => value !== undefined, { message: "Required" }),
    state: z.literal("unknown").refine((value) => value !== undefined, { message: "Required" }),
  }),
]);

export const UsageIdentitySchema: z.ZodType<UsageIdentity> = z.looseObject({
  auth_mode: z.lazy(() => AuthModeSchema).refine((value) => value !== undefined, { message: "Required" }),
  availability: z.lazy(() => UsageAvailabilitySchema).refine((value) => value !== undefined, { message: "Required" }),
  harness: z.string().refine((value) => value !== undefined, { message: "Required" }),
  plan: z.union([z.string(), z.null()]).optional(),
  reset_credits: z.lazy(() => ResetCreditsSchema).refine((value) => value !== undefined, { message: "Required" }),
  selector: z.lazy(() => IdentitySelectorSchema).refine((value) => value !== undefined, { message: "Required" }),
  variant: z.union([z.string(), z.null()]).optional(),
});

export const UsageOptionsSchema: z.ZodType<UsageOptions> = z.strictObject({
  all: z.boolean().optional(),
  bins: z.record(z.string(), z.string()).optional(),
  config: z.array(z.string()).optional(),
  cwd: z.string().optional(),
  exclude: z.array(z.string()).optional(),
  harnesses: z.array(z.string()).optional(),
  noConfig: z.boolean().optional(),
  timeoutSeconds: z.int().gte(0).optional(),
});

export const UsageReportSchema: z.ZodType<UsageReport> = z.looseObject({
  identities: z
    .array(z.lazy(() => UsageIdentitySchema))
    .refine((value) => value !== undefined, { message: "Required" }),
  observed_at: z.lazy(() => UtcInstantSchema).refine((value) => value !== undefined, { message: "Required" }),
  schema_version: z.literal("0.1").refine((value) => value !== undefined, { message: "Required" }),
});

export const UsageWindowSchema: z.ZodType<UsageWindow> = z.intersection(
  z.looseObject({
    id: z.string().refine((value) => value !== undefined, { message: "Required" }),
    is_binding: z.union([z.boolean(), z.null()]).optional(),
    label: z.union([z.string(), z.null()]).optional(),
    resets_at: z.union([z.lazy(() => UtcInstantSchema), z.null()]).optional(),
    scope: z.union([z.string(), z.null()]).optional(),
    usage: z.lazy(() => WindowUsageSchema).refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.union([
    z.looseObject({
      window_seconds: z
        .int()
        .gte(1)
        .refine((value) => value !== undefined, { message: "Required" }),
      window_seconds_source: z.literal("reported").refine((value) => value !== undefined, { message: "Required" }),
    }),
    z.looseObject({
      window_seconds: z
        .int()
        .gte(1)
        .refine((value) => value !== undefined, { message: "Required" }),
      window_seconds_source: z
        .literal("inferred_from_id")
        .refine((value) => value !== undefined, { message: "Required" }),
    }),
    z.looseObject({
      window_seconds_source: z.literal("unknown").refine((value) => value !== undefined, { message: "Required" }),
    }),
  ]),
);

export const UsedPercentSchema: z.ZodType<UsedPercent> = z.number().gte(0);

export const UtcInstantSchema: z.ZodType<UtcInstant> = z.string();

export const VariantInfoSchema: z.ZodType<VariantInfo> = z.looseObject({
  args: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  bin: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  env_file: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  env_from: z.record(z.string(), z.string()).refine((value) => value !== undefined, { message: "Required" }),
  env_keys: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
  harness_id: z.string().refine((value) => value !== undefined, { message: "Required" }),
  model: z.union([z.string(), z.null()]).refine((value) => value !== undefined, { message: "Required" }),
  name: z.string().refine((value) => value !== undefined, { message: "Required" }),
  unset_env: z.array(z.string()).refine((value) => value !== undefined, { message: "Required" }),
});

export const VariantReportSchema: z.ZodType<VariantReport> = z.looseObject({
  allowed_tools: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
  analytics: z.union([z.lazy(() => Field2Schema), z.null()]).optional(),
  app_server: z.union([z.lazy(() => Field12Schema), z.null()]).optional(),
  apps: z.union([z.lazy(() => Field2Schema), z.null()]).optional(),
  args: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
  billing: z.lazy(() => Field13Schema).refine((value) => value !== undefined, { message: "Required" }),
  bin: z.lazy(() => FieldSchema).refine((value) => value !== undefined, { message: "Required" }),
  cleared_domains: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
  env: z
    .record(
      z.string(),
      z.lazy(() => FieldSchema),
    )
    .refine((value) => value !== undefined, { message: "Required" }),
  env_file: z.lazy(() => FieldSchema).refine((value) => value !== undefined, { message: "Required" }),
  env_from: z
    .record(
      z.string(),
      z.lazy(() => FieldSchema),
    )
    .refine((value) => value !== undefined, { message: "Required" }),
  model: z.lazy(() => FieldSchema).refine((value) => value !== undefined, { message: "Required" }),
  model_catalog_refresh_seconds: z.union([z.lazy(() => Field5Schema), z.null()]).optional(),
  plugins: z.union([z.lazy(() => Field2Schema), z.null()]).optional(),
  reasoning: z.lazy(() => FieldSchema).refine((value) => value !== undefined, { message: "Required" }),
  shared_model_catalog: z.union([z.lazy(() => Field2Schema), z.null()]).optional(),
  skip_git_repo_check: z.union([z.lazy(() => Field2Schema), z.null()]).optional(),
  unset_env: z.lazy(() => Field3Schema).refine((value) => value !== undefined, { message: "Required" }),
});

export const WindowUsageSchema: z.ZodType<WindowUsage> = z.union([
  z.looseObject({
    counters: z.union([z.lazy(() => QuotaCountersSchema), z.null()]).optional(),
    kind: z.literal("metered").refine((value) => value !== undefined, { message: "Required" }),
    used_percent: z.lazy(() => UsedPercentSchema).refine((value) => value !== undefined, { message: "Required" }),
  }),
  z.looseObject({
    kind: z.literal("unlimited").refine((value) => value !== undefined, { message: "Required" }),
  }),
]);

export const WindowsSchema: z.ZodType<Windows> = z.array(z.lazy(() => UsageWindowSchema));
