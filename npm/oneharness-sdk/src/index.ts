import type { DomainHistoryLookup } from "./generated/domain-history-lookup.js";

export type { DomainHistoryLookup } from "./generated/domain-history-lookup.js";

import { spawn } from "node:child_process";
import { createRequire } from "node:module";
import { resolve } from "node:path";
import { createInterface } from "node:readline";
import type { ZodType } from "zod";
import {
	CAPABILITIES,
	type Capability,
	type CapabilityMethod,
	type OptionBinding,
} from "./generated/capabilities.js";
import type { CompactOptions } from "./generated/compact-options.js";
import type { CompactOutcome } from "./generated/compact-outcome.js";
import type { ConfigOptions } from "./generated/config-options.js";
import type { ConfigReport } from "./generated/config-report.js";
import type { RunReport } from "./generated/contracts.js";
import type { DetectOptions } from "./generated/detect-options.js";
import type { DetectInfo } from "./generated/detection.js";
import type { DomainAudit } from "./generated/domain-audit.js";
import type { DomainDeclaration } from "./generated/domain-declaration.js";
import type { DomainExportOptions } from "./generated/domain-export-options.js";
import type { DomainInitReport } from "./generated/domain-init-report.js";
import type { DomainOptions } from "./generated/domain-options.js";
import type { DomainPutOptions } from "./generated/domain-put-options.js";
import type { ExportVerdict } from "./generated/export-verdict.js";
import type { GateOptions } from "./generated/gate-options.js";
import type { HistoryRecord } from "./generated/history.js";
import type { HistoryClearOptions } from "./generated/history-clear-options.js";
import type { HistoryClearReport } from "./generated/history-clear-report.js";
import type { HistorySessionSummary } from "./generated/history-list.js";
import type {
	HistoryListOptions,
	HistoryWindow,
} from "./generated/history-list-options.js";
import type { HistoryLookup } from "./generated/history-lookup.js";
import type { HistoryMigrateOptions } from "./generated/history-migrate-options.js";
import type { HistoryMigrateReport } from "./generated/history-migrate-report.js";
import type { HistoryPointers } from "./generated/history-pointers.js";
import type { HistoryPointersOptions } from "./generated/history-pointers-options.js";
import type { HistoryReindexOptions } from "./generated/history-reindex-options.js";
import type { HistoryReindexReport } from "./generated/history-reindex-report.js";
import type {
	HistoryShowEntries,
	HistoryShowEntry,
	IncompleteHistoryRun,
} from "./generated/history-show-entries.js";
import type { HistoryStreamEnvelope } from "./generated/history-stream-envelope.js";
import type { HistoryWatchOptions } from "./generated/history-watch-options.js";
import type { InitOptions } from "./generated/init-options.js";
import type { InterruptOptions } from "./generated/interrupt-options.js";
import type { InterruptResponse } from "./generated/interrupt-response.js";
import type { MockOptions } from "./generated/mock-options.js";
import type { RunOptions } from "./generated/options.js";
import type { HarnessInfo } from "./generated/registry.js";
import type { RunStreamEnvelope } from "./generated/run-stream-envelope.js";
import type { SessionContext } from "./generated/session-context.js";
import type { SessionContextOptions } from "./generated/session-context-options.js";
import type { SyncOptions } from "./generated/sync-options.js";
import type { SyncReport } from "./generated/sync-report.js";
import type { UsageOptions } from "./generated/usage-options.js";
import type { UsageReport } from "./generated/usage-report.js";
import {
	CompactOptionsSchema,
	CompactOutcomeSchema,
	ConfigOptionsSchema,
	ConfigReportSchema,
	DetectOptionsSchema,
	DetectReportSchema,
	DomainAuditSchema,
	DomainDeclarationSchema,
	DomainExportOptionsSchema,
	DomainHistoryLookupSchema,
	DomainInitReportSchema,
	DomainOptionsSchema,
	DomainPutOptionsSchema,
	ExportVerdictSchema,
	GateOptionsSchema,
	HistoryClearOptionsSchema,
	HistoryClearReportSchema,
	HistoryListOptionsSchema,
	HistoryListSchema,
	HistoryLookupSchema,
	HistoryMigrateOptionsSchema,
	HistoryMigrateReportSchema,
	HistoryPointersOptionsSchema,
	HistoryPointersSchema,
	HistoryRecordSchema,
	HistoryReindexOptionsSchema,
	HistoryReindexReportSchema,
	HistoryShowEntriesSchema,
	HistoryStreamEnvelopeSchema,
	HistoryWatchOptionsSchema,
	InitOptionsSchema,
	InterruptOptionsSchema,
	InterruptResponseSchema,
	ListReportSchema,
	MockOptionsSchema,
	RunOptionsSchema,
	RunReportSchema,
	RunStreamEnvelopeSchema,
	SessionContextOptionsSchema,
	SessionContextSchema,
	SyncOptionsSchema,
	SyncReportSchema,
	UsageOptionsSchema,
	UsageReportSchema,
} from "./generated/zod.js";

export type {
	Capability,
	CapabilityMethod,
	FlagKind,
	OptionBinding,
	StdoutShape,
	UnlessResolution,
} from "./generated/capabilities.js";
export { CAPABILITIES } from "./generated/capabilities.js";
export type { CompactOptions } from "./generated/compact-options.js";
export type { CompactOutcome } from "./generated/compact-outcome.js";
export type { ConfigOptions } from "./generated/config-options.js";
export type { ConfigReport } from "./generated/config-report.js";
export type {
	ActionEvent,
	BatchReport,
	FailureKind,
	FallbackReport,
	FallThrough,
	OutputFormat,
	RunReport,
	RunResult,
	SessionReport,
	Status,
	Usage,
} from "./generated/contracts.js";
export type { DetectOptions } from "./generated/detect-options.js";
export type { DetectInfo, DetectReport } from "./generated/detection.js";
export type { DomainAudit } from "./generated/domain-audit.js";
export type { DomainDeclaration } from "./generated/domain-declaration.js";
export type { DomainExportOptions } from "./generated/domain-export-options.js";
export type { DomainInitReport } from "./generated/domain-init-report.js";
export type { DomainOptions } from "./generated/domain-options.js";
export type { DomainPutOptions } from "./generated/domain-put-options.js";
export type {
	CheckOutcome,
	CheckVerdict,
	ExportOutcome,
	ExportVerdict,
} from "./generated/export-verdict.js";
export type { GateOptions } from "./generated/gate-options.js";
export type { HistoryRecord } from "./generated/history.js";
export type { HistoryClearOptions } from "./generated/history-clear-options.js";
export type {
	HistoryClearDryRun,
	HistoryClearRemoved,
	HistoryClearReport,
} from "./generated/history-clear-report.js";
export type { HistoryLine } from "./generated/history-line.js";
export type {
	HistoryList,
	HistorySessionSummary,
} from "./generated/history-list.js";
export type {
	HistoryListOptions,
	HistoryWindow,
} from "./generated/history-list-options.js";
export type {
	HistoryLookup,
	HistoryLookupByLast,
	HistoryLookupBySession,
} from "./generated/history-lookup.js";
export type { HistoryMigrateOptions } from "./generated/history-migrate-options.js";
export type { HistoryMigrateReport } from "./generated/history-migrate-report.js";
export type {
	HistoryPointer,
	HistoryPointers,
} from "./generated/history-pointers.js";
export type { HistoryPointersOptions } from "./generated/history-pointers-options.js";
export type { HistoryReindexOptions } from "./generated/history-reindex-options.js";
export type {
	HistoryReindexReport,
	SegmentReindexSummary,
	UnreadableSessionFile,
} from "./generated/history-reindex-report.js";
export type {
	HistoryShowEntries,
	HistoryShowEntry,
	IncompleteHistoryRun,
} from "./generated/history-show-entries.js";
export type { HistoryStreamEnvelope } from "./generated/history-stream-envelope.js";
export type { HistoryWatchOptions } from "./generated/history-watch-options.js";
export type { InitOptions } from "./generated/init-options.js";
export type { InterruptOptions } from "./generated/interrupt-options.js";
export type { InterruptResponse } from "./generated/interrupt-response.js";
export type { MockOptions } from "./generated/mock-options.js";
export type { PermissionMode, RunOptions } from "./generated/options.js";
export type { RunStreamEnvelope } from "./generated/run-stream-envelope.js";
export type { SessionContext } from "./generated/session-context.js";
export type { SessionContextOptions } from "./generated/session-context-options.js";
export type { SyncOptions } from "./generated/sync-options.js";
export type { SyncReport } from "./generated/sync-report.js";
export type { UsageOptions } from "./generated/usage-options.js";
export type { UsageReport } from "./generated/usage-report.js";
export type Detection = DetectInfo;
export type {
	HarnessInfo,
	ListReport,
	ModeInfo,
} from "./generated/registry.js";
export * from "./generated/zod.js";

/**
 * Finished runs' records only.
 *
 * @deprecated `history show` also answers an in-flight run, so its output is
 * `HistoryShowEntries`; this names only the finished records it can carry.
 */
export type HistoryRecords = HistoryRecord[];
/**
 * Validates finished runs' records only; an in-flight entry fails it.
 *
 * @deprecated `history show`'s output is validated by
 * `HistoryShowEntriesSchema`, which also accepts an in-flight run.
 */
export const HistoryRecordsSchema: ZodType<HistoryRecords> =
	HistoryRecordSchema.array();

export type OneHarnessOptions = {
	executable?: string;
	executableArgs?: readonly string[];
	env?: Readonly<Record<string, string>>;
};

/**
 * Per-call controls for a streaming method (`runStream`, `historyWatch`).
 *
 * `signal` cancels the stream. Aborting it closes the line reader, signals
 * the oneharness child once (a run then cancels its harness and that
 * harness's descendants), waits for the child to exit and releases its pipes,
 * then settles a pending `next()` — without waiting for another line — by
 * rejecting it with `signal.reason`: by default a `DOMException` named
 * `AbortError`, exactly what `signal.throwIfAborted()` throws. Every later
 * `next()` resolves `{ done: true }`. A signal already aborted when the stream
 * is first read starts no subprocess and rejects that first `next()` the same
 * way. Aborting more than once is harmless.
 */
export type StreamRuntime = {
	signal?: AbortSignal;
};

/** Script for the shipped deterministic provider substitute. */
export type MockHarnessScript = {
	stdout?: string;
	stderr?: string;
	exitCode?: number;
	latencyMs?: number;
};

/**
 * Whether a `history()` entry is a run still in flight rather than a finished
 * run's record. Records carry no `type`; an in-flight entry's is `incomplete`.
 */
export function isIncompleteHistoryRun(
	entry: HistoryShowEntry,
): entry is IncompleteHistoryRun {
	return entry.type === "incomplete";
}

/** A non-zero exit from the oneharness subprocess. */
export class OneHarnessProcessError extends Error {
	constructor(
		message: string,
		readonly exitCode: number | null,
		readonly stderr: string,
	) {
		super(message);
		this.name = "OneHarnessProcessError";
	}
}

/** A history lookup or watch cursor that the CLI could not resolve. */
export class HistoryNotFoundError extends OneHarnessProcessError {
	constructor(message: string, exitCode: number | null, stderr: string) {
		super(message, exitCode, stderr);
		this.name = "HistoryNotFoundError";
	}
}

function parseContract<T>(
	schema: ZodType<T>,
	value: unknown,
	label: string,
): T {
	const parsed = schema.safeParse(value);
	if (parsed.success) return parsed.data;
	const details = parsed.error.issues
		.map((issue) => `${issue.path.join(".") || "<root>"}: ${issue.message}`)
		.join("; ");
	throw new Error(`${label}: ${details}`);
}

function executable(options: OneHarnessOptions): {
	command: string;
	prefix: string[];
} {
	if (options.executable)
		return {
			command: options.executable,
			prefix: [...(options.executableArgs ?? [])],
		};
	if (process.env.ONEHARNESS_BIN)
		return { command: process.env.ONEHARNESS_BIN, prefix: [] };
	const require = createRequire(import.meta.url);
	return {
		command: process.execPath,
		prefix: [require.resolve("oneharness-cli/bin/oneharness.js")],
	};
}

async function invokeWith(
	options: OneHarnessOptions,
	args: readonly string[],
	cwd?: string,
	acceptJsonOnNonzero = false,
	stdin?: string,
): Promise<unknown> {
	const bin = executable(options);
	return await new Promise((resolve, reject) => {
		const child = spawn(bin.command, [...bin.prefix, ...args], {
			cwd,
			env: { ...process.env, ...options.env },
			windowsHide: true,
		});
		let stdout = "";
		let stderr = "";
		child.stdout
			.setEncoding("utf8")
			.on("data", (chunk: string) => (stdout += chunk));
		child.stderr
			.setEncoding("utf8")
			.on("data", (chunk: string) => (stderr += chunk));
		child.on("error", reject);
		child.on("close", (code) => {
			if (code !== 0 && !acceptJsonOnNonzero)
				return reject(processError(code, stderr));
			try {
				resolve(JSON.parse(stdout));
			} catch (error) {
				if (code !== 0) return reject(processError(code, stderr));
				reject(new Error(`oneharness returned invalid JSON: ${String(error)}`));
			}
		});
		// A verb that reads a document from stdin is told it is complete by the
		// close; every other verb reads nothing, and is left as it was.
		if (stdin !== undefined) {
			child.stdin.on("error", reject);
			child.stdin.end(stdin);
		}
	});
}

/**
 * Invoke a capability whose stdout is text rather than a JSON contract, and
 * return it verbatim.
 *
 * `init` prints a confirmation line; `gate` and `mock` answer with a harness's
 * own native verdict, or with nothing when the call is allowed. None of the
 * three has a document to validate, so parsing one would be inventing a shape
 * the CLI does not promise.
 *
 * `stdin` carries the hook event for the two gate verbs, and closing it is what
 * tells them the event is complete.
 */
async function invokeText(
	options: OneHarnessOptions,
	args: readonly string[],
	stdin?: string,
): Promise<string> {
	const bin = executable(options);
	return await new Promise((resolve, reject) => {
		const child = spawn(bin.command, [...bin.prefix, ...args], {
			env: { ...process.env, ...options.env },
			windowsHide: true,
		});
		let stdout = "";
		let stderr = "";
		child.stdout
			.setEncoding("utf8")
			.on("data", (chunk: string) => (stdout += chunk));
		child.stderr
			.setEncoding("utf8")
			.on("data", (chunk: string) => (stderr += chunk));
		child.on("error", reject);
		child.on("close", (code) => {
			if (code !== 0) return reject(processError(code, stderr));
			resolve(stdout);
		});
		child.stdin.on("error", reject);
		child.stdin.end(stdin ?? "");
	});
}

function processError(
	code: number | null,
	stderr: string,
): OneHarnessProcessError {
	return new OneHarnessProcessError(
		`oneharness exited ${code}: ${stderr.trim()}`,
		code,
		stderr,
	);
}

function historyNotFound(error: unknown): error is OneHarnessProcessError {
	return (
		error instanceof OneHarnessProcessError &&
		(error.exitCode === 1 || error.stderr.includes("was not found"))
	);
}

function asHistoryNotFound(
	error: OneHarnessProcessError,
): HistoryNotFoundError {
	return new HistoryNotFoundError(error.message, error.exitCode, error.stderr);
}

/**
 * The caller's `StreamRuntime`, validated before anything is spawned like every
 * other input: an unknown key is a misspelling this SDK cannot honour, and a
 * `signal` that is not an `AbortSignal` could never cancel the stream. The
 * container itself is checked first: a number, boolean or array has no keys to
 * refuse, and would otherwise pass as "no signal" without a word.
 */
function streamSignal(runtime: StreamRuntime): AbortSignal | undefined {
	if (typeof runtime !== "object" || runtime === null || Array.isArray(runtime))
		throw new TypeError(
			"invalid oneharness stream runtime: expected an object",
		);
	for (const key of Object.keys(runtime))
		if (key !== "signal")
			throw new TypeError(
				`invalid oneharness stream runtime: unknown key ${key}`,
			);
	const { signal } = runtime;
	if (signal !== undefined && !(signal instanceof AbortSignal))
		throw new TypeError(
			"invalid oneharness stream runtime: signal must be an AbortSignal",
		);
	return signal;
}

async function* invokeStreamWith<T>(
	options: OneHarnessOptions,
	args: readonly string[],
	schema: ZodType<T>,
	label: string,
	cwd?: string,
	historyStream = false,
	signal?: AbortSignal,
): AsyncGenerator<T> {
	// Before anything is spawned: an aborted signal starts no subprocess.
	signal?.throwIfAborted();
	const bin = executable(options);
	const child = spawn(bin.command, [...bin.prefix, ...args], {
		cwd,
		env: { ...process.env, ...options.env },
		windowsHide: true,
	});
	let stderr = "";
	let spawnError: Error | undefined;
	let closed = false;
	child.stderr
		.setEncoding("utf8")
		.on("data", (chunk: string) => (stderr += chunk));
	const completion = new Promise<number | null>((resolve) => {
		child.once("error", (error) => {
			spawnError = error;
		});
		child.once("close", (code) => {
			closed = true;
			resolve(code);
		});
	});
	const lines = createInterface({
		input: child.stdout,
		crlfDelay: Number.POSITIVE_INFINITY,
	});
	// A pending read is an `await` inside this generator, and a generator's
	// `return()` queues behind it — so cancelling from outside has to settle
	// that await itself. Abort signals the subprocess and rejects `aborted`,
	// which every read races; the `finally` below then reaps it.
	let rejectAborted: (reason: unknown) => void = () => {};
	const aborted = new Promise<never>((_, reject) => {
		rejectAborted = reject;
	});
	aborted.catch(() => {});
	const onAbort = () => {
		lines.close();
		if (!closed) child.kill();
		rejectAborted(signal?.reason);
	};
	signal?.addEventListener("abort", onAbort, { once: true });
	const reader = lines[Symbol.asyncIterator]();
	try {
		for (;;) {
			// An abort while the consumer held the last envelope arrives here,
			// after the `yield`, where an already-settled read could win the race.
			signal?.throwIfAborted();
			const next = await Promise.race([reader.next(), aborted]);
			if (next.done) break;
			const line = next.value;
			if (line.trim() === "") continue;
			let value: unknown;
			try {
				value = JSON.parse(line);
			} catch (error) {
				throw new Error(`${label}: invalid JSON: ${String(error)}`);
			}
			yield parseContract(schema, value, label);
		}
		const code = await Promise.race([completion, aborted]);
		signal?.throwIfAborted();
		if (spawnError) throw spawnError;
		if (code !== 0) {
			const error = processError(code, stderr);
			if (historyStream && historyNotFound(error))
				throw asHistoryNotFound(error);
			throw error;
		}
	} finally {
		signal?.removeEventListener("abort", onAbort);
		lines.close();
		child.stdin.destroy();
		if (!closed) {
			// One SIGTERM makes the CLI cancel its harness and the harness's
			// descendants, then print a final report; a second makes it exit at
			// once, orphaning them. So an abort's signal is never repeated, and
			// stdout is drained rather than destroyed until the CLI has exited,
			// so that last write neither fails nor blocks the teardown.
			child.stdout.resume();
			if (!child.killed) child.kill();
			await completion;
		}
		child.stdout.destroy();
		child.stderr.destroy();
	}
}

function pushMany(
	args: string[],
	flag: string,
	values?: readonly string[],
): void {
	for (const value of values ?? []) args.push(flag, value);
}

/**
 * Does this binding put anything on the argv for `value`?
 *
 * This is the question `unless` asks, and asking it any other way is a bug: the
 * conflict a suppression encodes is clap's, and clap conflicts on a flag being
 * *present*. JavaScript truthiness is not that test — `{all: true, harnesses:
 * []}`, the shape a caller assembling options programmatically produces, sends
 * no `--harness` at all, yet an empty array is truthy, so reading it as truth
 * dropped `--all` and left the call with no selection to make.
 */
function rendersArgument(binding: OptionBinding, value: unknown): boolean {
	if (value === undefined || value === null) return false;
	switch (binding.kind) {
		case "repeated":
		case "trailing":
			return (value as readonly unknown[]).length > 0;
		case "key-value":
			return Object.keys(value as object).length > 0;
		case "switch":
			return Boolean(value);
		default:
			// A `positional` or `value` binding renders whatever it carries, an
			// empty string included — which is a present flag to clap.
			return true;
	}
}

/**
 * Does this value assert something, or merely occupy the key?
 *
 * Suppression asks whether a binding renders; refusing asks something narrower,
 * because a contradiction takes two positive answers. An empty value is not one.
 * `{system: ""}` does render `--system ""` — which is why it still suppresses the
 * `--system-file` clap refuses beside it — but an empty system prompt asks for
 * nothing, so a file beside it is a defaulted key next to a real choice rather
 * than a caller asking for two different things.
 */
function statesAChoice(binding: OptionBinding, value: unknown): boolean {
	if (!rendersArgument(binding, value)) return false;
	if (binding.kind === "value" || binding.kind === "positional")
		return String(value) !== "";
	return true;
}

/**
 * The one flag a history window renders: `--days N`, `--since D`, or
 * `--all-time`. The window is a single validated value, so exactly one of the
 * three is ever sent.
 */
function windowArguments(
	binding: OptionBinding,
	window: HistoryWindow,
): string[] {
	// `FlagKind::Window` serializes its spellings beside the binding, so a
	// window binding without them is a manifest this client cannot render.
	const flags = binding.window;
	if (flags === undefined)
		throw new Error(
			`the capability manifest's \`${binding.option}\` window binding names no flags`,
		);
	if (window === "allTime") return [flags.allTime];
	if ("since" in window) return [flags.since, window.since];
	return [flags.days, String(window.recent.days)];
}

/**
 * The input contract of each alternate form the manifest declares, by the
 * schema root that form names. A form naming a root with no row here does not
 * compile, so the manifest decides which contract a second form validates
 * against and this table only spells it.
 */
const ALTERNATE_INPUTS = {
	domain_history_lookup: DomainHistoryLookupSchema,
} as const;

/**
 * Render one capability's argv from its declared bindings.
 *
 * The client lists no flags of its own: `CAPABILITIES` says which option
 * renders which flag and how, so a flag added to the CLI reaches every method
 * as soon as the manifest binds it, and a method cannot quietly omit one. The
 * Rust-side gates hold that manifest to clap and to the option contracts, which
 * is what makes this table trustworthy enough to build calls from.
 */
function capabilityArguments(
	method: CapabilityMethod,
	options: object,
): string[] {
	// The options contracts are closed object types with no index signature, so
	// reading a declared binding's key needs this one widening. It is safe
	// because `every_bound_option_is_a_field_of_its_options_contract` proves in
	// Rust that each key named here is a field of the very contract Zod just
	// validated the value against.
	const input = options as Readonly<Record<string, unknown>>;
	const capability: Capability = CAPABILITIES[method];
	const args: string[] = [...capability.argv, ...capability.always];
	const positional: string[] = [];
	const trailing: string[] = [];
	const bound = new Map(
		capability.bindings.map((binding) => [binding.option, binding]),
	);
	for (const binding of capability.bindings) {
		// `a_suppressing_option_is_one_the_same_capability_binds` proves in Rust
		// that an `unless` always resolves here, so a missing entry is unreachable
		// rather than a case to render through.
		const suppressor =
			binding.unless === null ? null : bound.get(binding.unless);
		if (suppressor && rendersArgument(suppressor, input[suppressor.option])) {
			// What both halves asserting means is the manifest's question, not this
			// client's: `prefer` is a request with one meaning (`{session, last:
			// true}` is "the most recent"), `refuse` is a caller who asked for two
			// different things. Editing the second one out picks an answer silently,
			// which is how a turn gets billed to a harness nobody selected. So
			// `prefer` is the only waiver, and everything else refuses: an absent
			// annotation (a manifest older than the key) and a resolution added after
			// this client shipped both read as the recoverable half, because a
			// refusal the manifest meant to resolve is a message the caller can act
			// on and the reverse is not.
			if (
				(binding.unless_resolution ?? "refuse") !== "prefer" &&
				statesAChoice(binding, input[binding.option]) &&
				statesAChoice(suppressor, input[suppressor.option])
			)
				throw new Error(
					`invalid oneharness ${capability.argv.join(" ")} options: \`${binding.option}\` and \`${suppressor.option}\` are mutually exclusive, and this call sets both to values the CLI would send. Pass only the one you mean — resolving it here would run the call as something you did not ask for.`,
				);
			continue;
		}
		const value = input[binding.option];
		if (value === undefined || value === null) continue;
		switch (binding.kind) {
			case "positional":
				positional.push(String(value));
				break;
			case "value":
				args.push(binding.flag, String(value));
				break;
			case "repeated":
				// Zod validated this option against the contract, which types every
				// `repeated` binding as an array.
				pushMany(args, binding.flag, (value as unknown[]).map(String));
				break;
			case "switch":
				if (value) args.push(binding.flag);
				break;
			case "key-value":
				// Zod validated this option against the contract, which types every
				// `key-value` binding as an object.
				for (const [key, item] of Object.entries(
					value as Record<string, unknown>,
				))
					args.push(binding.flag, `${key}=${String(item)}`);
				break;
			case "trailing":
				// Zod validated this option against the contract, which types every
				// `trailing` binding as an array.
				trailing.push(...(value as unknown[]).map(String));
				break;
			case "window":
				// A `window` binding only ever names an option the contract types as
				// `HistoryWindow`, and Zod validated this value against that contract
				// before it reached here, so the assertion restates a checked shape.
				args.push(...windowArguments(binding, value as HistoryWindow));
				break;
		}
	}
	args.push(...positional);
	// After a `--` separator, so a passthrough argument that looks like a flag
	// reaches the harness instead of being read by oneharness.
	if (trailing.length > 0) args.push("--", ...trailing);
	return args;
}

export class OneHarness {
	constructor(private readonly options: OneHarnessOptions = {}) {}

	/**
	 * Validate options, render the capability's argv, invoke, validate stdout.
	 *
	 * Every JSON-returning method is this call with two schemas, so none of them
	 * can drift from the manifest in how it builds a command or in what it
	 * promises back.
	 */
	private async call<Options, Report>(
		method: CapabilityMethod,
		options: Options,
		optionsSchema: ZodType<Options>,
		reportSchema: ZodType<Report>,
		{
			acceptJsonOnNonzero = false,
			history = false,
			// The two labels a caller sees on a rejection. They default to the
			// verb, and are given explicitly where a method's wording predates
			// this shared path — those strings are what a consumer's error
			// handling already reads, so they are contract rather than prose.
			optionsLabel = `invalid oneharness ${CAPABILITIES[method].argv.join(" ")} options`,
			contractLabel = `invalid oneharness ${CAPABILITIES[method].argv.join(" ")} contract`,
			stdin,
		}: {
			acceptJsonOnNonzero?: boolean;
			history?: boolean;
			optionsLabel?: string;
			contractLabel?: string;
			/** The document the verb reads from stdin, built from its options. */
			stdin?: (input: Options) => string;
		} = {},
	): Promise<Report> {
		const input = parseContract(optionsSchema, options, optionsLabel);
		const args = capabilityArguments(method, input as object);
		const cwd = (input as { cwd?: string }).cwd;
		let value: unknown;
		try {
			value = await invokeWith(
				this.options,
				args,
				cwd,
				acceptJsonOnNonzero,
				stdin?.(input),
			);
		} catch (error) {
			if (history && historyNotFound(error)) throw asHistoryNotFound(error);
			throw error;
		}
		return parseContract(reportSchema, value, contractLabel);
	}

	async run(options: RunOptions): Promise<RunReport> {
		// `acceptJsonOnNonzero`, because a harness that fails is data in the
		// report rather than a failure of the call: the CLI still prints a whole
		// contract and exits non-zero to say some result was not `ok`.
		return await this.call("run", options, RunOptionsSchema, RunReportSchema, {
			acceptJsonOnNonzero: true,
			optionsLabel: "invalid oneharness run options",
			contractLabel: "invalid oneharness run contract",
		});
	}

	async runMock(
		harness: string,
		options: RunOptions,
		script: MockHarnessScript = {},
	): Promise<RunReport> {
		if (harness.length === 0) throw new Error("mock harness must not be empty");
		const input = parseContract(
			RunOptionsSchema,
			options,
			"invalid oneharness run options",
		);
		const env: Record<string, string> = { ...(input.env ?? {}) };
		if (script.stdout !== undefined) env.MOCK_STDOUT = script.stdout;
		if (script.stderr !== undefined) env.MOCK_STDERR = script.stderr;
		if (script.exitCode !== undefined) env.MOCK_EXIT = String(script.exitCode);
		if (script.latencyMs !== undefined)
			env.MOCK_SLEEP_MS = String(script.latencyMs);
		return await this.call(
			"run",
			{
				...input,
				harnesses: [harness],
				mockHarnesses: [harness],
				env,
			},
			RunOptionsSchema,
			RunReportSchema,
			{
				acceptJsonOnNonzero: true,
				optionsLabel: "invalid oneharness run options",
				contractLabel: "invalid oneharness run contract",
			},
		);
	}

	/**
	 * Run and yield each validated envelope as its line arrives. Pass
	 * `runtime.signal` to cancel; see {@link StreamRuntime} for what a pending
	 * `next()` settles with on abort.
	 */
	runStream(
		options: RunOptions,
		runtime: StreamRuntime = {},
	): AsyncGenerator<RunStreamEnvelope> {
		const input = parseContract(
			RunOptionsSchema,
			options,
			"invalid oneharness run options",
		);
		const signal = streamSignal(runtime);
		return invokeStreamWith(
			this.options,
			capabilityArguments("runStream", input),
			RunStreamEnvelopeSchema,
			"invalid oneharness run stream contract",
			input.cwd,
			false,
			signal,
		);
	}

	async list(): Promise<HarnessInfo[]> {
		const value = await invokeWith(
			this.options,
			capabilityArguments("list", {}),
		);
		return parseContract(
			ListReportSchema,
			value,
			"invalid oneharness list contract",
		).harnesses;
	}

	/**
	 * Probe harness binaries.
	 *
	 * The array overload is the long-standing shape and still means "these
	 * harnesses"; the options object is what reaches the rest of the verb's
	 * flags (`--all`, `--exclude`, `--bin`, the config layer).
	 */
	async detect(
		harnessesOrOptions: readonly string[] | DetectOptions = [],
	): Promise<Detection[]> {
		const options: DetectOptions = Array.isArray(harnessesOrOptions)
			? { harnesses: [...harnessesOrOptions] }
			: (harnessesOrOptions as DetectOptions);
		const report = await this.call(
			"detect",
			options,
			DetectOptionsSchema,
			DetectReportSchema,
			{
				optionsLabel: "invalid oneharness detect options",
				contractLabel: "invalid oneharness detect contract",
			},
		);
		return report.detected;
	}

	/** Store input without reading or replacing any stored version. */
	async domainPut(options: DomainPutOptions): Promise<void> {
		const input = parseContract(
			DomainPutOptionsSchema,
			options,
			"invalid oneharness domain put options",
		);
		const source = input.source;
		await invokeText(
			this.options,
			capabilityArguments("domainPut", {
				...input,
				source: source.kind === "stdin" ? "-" : resolve(source.path),
			}),
			source.kind === "stdin" ? source.input : undefined,
		);
	}

	async domainInit(options: DomainOptions): Promise<DomainInitReport> {
		return await this.call(
			"domainInit",
			options,
			DomainOptionsSchema,
			DomainInitReportSchema,
		);
	}

	async domainShow(options: DomainOptions): Promise<DomainDeclaration> {
		return await this.call(
			"domainShow",
			options,
			DomainOptionsSchema,
			DomainDeclarationSchema,
		);
	}

	async domainAudit(options: DomainOptions): Promise<DomainAudit> {
		return await this.call(
			"domainAudit",
			options,
			DomainOptionsSchema,
			DomainAuditSchema,
		);
	}

	/**
	 * Ask a domain's checks whether content may leave it.
	 *
	 * A `fail` is an answer, not a throw: the CLI exits non-zero and still
	 * prints the verdict, which names each check and its outcome and nothing of
	 * what a check printed. The content rides stdin, so it is on no argv.
	 */
	async domainExport(options: DomainExportOptions): Promise<ExportVerdict> {
		return await this.call(
			"domainExport",
			options,
			DomainExportOptionsSchema,
			ExportVerdictSchema,
			{
				acceptJsonOnNonzero: true,
				stdin: (input) =>
					JSON.stringify({
						content: input.content,
						history_ids: input.historyIds ?? [],
					}),
			},
		);
	}

	async config(options: ConfigOptions = {}): Promise<ConfigReport> {
		return await this.call(
			"config",
			options,
			ConfigOptionsSchema,
			ConfigReportSchema,
		);
	}

	async sync(options: SyncOptions = {}): Promise<SyncReport> {
		// `--check` exits non-zero when a file would change, which is the answer
		// rather than a failure, and the report says which files those are.
		return await this.call(
			"sync",
			options,
			SyncOptionsSchema,
			SyncReportSchema,
			{ acceptJsonOnNonzero: true },
		);
	}

	async usage(options: UsageOptions = {}): Promise<UsageReport> {
		return await this.call(
			"usage",
			options,
			UsageOptionsSchema,
			UsageReportSchema,
		);
	}

	/**
	 * Write a starter `oneharness.toml` and return where it landed.
	 *
	 * The one verb whose stdout is a human confirmation line rather than a JSON
	 * contract — the deliverable is the file — so the return is the resolved
	 * path the caller asked for, not a parsed document.
	 */
	async init(options: InitOptions = {}): Promise<string> {
		const input = parseContract(
			InitOptionsSchema,
			options,
			"invalid oneharness init options",
		);
		await invokeText(this.options, capabilityArguments("init", input));
		return input.path ?? "oneharness.toml";
	}

	/**
	 * Run the pre-tool gate over one harness hook event, as that harness's own
	 * runtime would.
	 *
	 * Returns the harness's native deny verdict, or `null` when the call is
	 * allowed through — which the CLI says by printing nothing at all, so an
	 * empty answer is the allow rather than a missing one.
	 */
	async gate(options: GateOptions): Promise<string | null> {
		const input = parseContract(
			GateOptionsSchema,
			options,
			"invalid oneharness gate options",
		);
		const verdict = await invokeText(
			this.options,
			capabilityArguments("gate", input),
			input.event,
		);
		return verdict.trim() === "" ? null : verdict;
	}

	/** The read-write sibling of {@link gate}, driven by a rules file. */
	async mock(options: MockOptions): Promise<string | null> {
		const input = parseContract(
			MockOptionsSchema,
			options,
			"invalid oneharness mock options",
		);
		const verdict = await invokeText(
			this.options,
			capabilityArguments("mock", input),
			input.event,
		);
		return verdict.trim() === "" ? null : verdict;
	}

	/**
	 * Compact a named session now, through its harness's own compaction of a
	 * fork; the name continues the fork only once that completes.
	 *
	 * Every outcome is an answer, not a throw: `cancelled`, `failed` and
	 * `unsupported` leave the session exactly as it was, and a non-zero exit
	 * still yields the outcome.
	 */
	async compact(options: CompactOptions): Promise<CompactOutcome> {
		return await this.call(
			"compact",
			options,
			CompactOptionsSchema,
			CompactOutcomeSchema,
			{ acceptJsonOnNonzero: true },
		);
	}

	/**
	 * Whether a named session's conversation can still be resumed, and its
	 * context size at its last model call, read from the harness's own stored
	 * conversation. Changes nothing.
	 *
	 * Both statuses are answers: `not-resumable` (nothing recorded, the
	 * conversation gone, or a harness whose store oneharness does not read)
	 * carries its `reason`, as does a `null` `context_tokens`.
	 */
	async sessionContext(
		options: SessionContextOptions,
	): Promise<SessionContext> {
		return await this.call(
			"sessionContext",
			options,
			SessionContextOptionsSchema,
			SessionContextSchema,
		);
	}

	/**
	 * Abort the in-flight turn of a `run --control` session, optionally
	 * redirecting it with `input`.
	 *
	 * A refusal is an answer, not a throw: the response says whether the abort
	 * was served and, when it was not, why — which is what a supervisor branches
	 * on. So a non-zero exit still yields the frame.
	 */
	async interrupt(options: InterruptOptions): Promise<InterruptResponse> {
		return await this.call(
			"interrupt",
			options,
			InterruptOptionsSchema,
			InterruptResponseSchema,
			{ acceptJsonOnNonzero: true },
		);
	}

	/**
	 * Resolve one history record or session.
	 *
	 * A run still in flight has no record yet: it is an `IncompleteHistoryRun`
	 * entry (`type: "incomplete"`) carrying its `run_id`, `harness` and the
	 * `events` so far.
	 */
	/** Domain history returns sealed JSONL unchanged, ignores format, and is readable only inside the domain. */
	async history(lookup: DomainHistoryLookup): Promise<string>;
	async history(
		lookup: HistoryLookup & { domain?: undefined },
	): Promise<HistoryShowEntries>;
	async history(lookup: HistoryLookup): Promise<HistoryShowEntries | string>;
	async history(lookup: HistoryLookup): Promise<HistoryShowEntries | string> {
		// Which form a lookup is, and what that form takes and returns, is the
		// manifest's declaration: the option naming the sealed form, its input
		// root and its text stdout all come from `CAPABILITIES.history.alternate`.
		// An untyped caller can hand over anything; only an object can set that
		// option, and everything else falls through to the contract's refusal.
		const form = CAPABILITIES.history.alternate;
		const named: unknown = lookup;
		const sealed =
			typeof named === "object" && named !== null && form.when in named
				? named
				: undefined;
		if (sealed?.[form.when] !== undefined) {
			const input = parseContract(
				ALTERNATE_INPUTS[form.options],
				lookup,
				"invalid oneharness history options",
			);
			return await invokeText(
				this.options,
				capabilityArguments("history", input),
			);
		}
		// The `--last`-suppresses-a-name rule is declared, not re-derived here:
		// the union deliberately accepts `{session, last: true}` and resolves it
		// to "the most recent", and the manifest binds `session` with
		// `unless: "last"` so the builder renders only `--last`. Rust, the
		// generated Zod, and this call therefore agree by construction.
		const ordinary = sealed
			? Object.fromEntries(
					Object.entries(lookup).filter(([key]) => key !== form.when),
				)
			: lookup;
		return await this.call(
			"history",
			ordinary,
			HistoryLookupSchema,
			HistoryShowEntriesSchema,
			{
				history: true,
				optionsLabel: "invalid oneharness history options",
				contractLabel: "invalid history contract",
			},
		);
	}

	async historyList(
		options: HistoryListOptions = {},
	): Promise<HistorySessionSummary[]> {
		return await this.call(
			"historyList",
			options,
			HistoryListOptionsSchema,
			HistoryListSchema,
			{
				optionsLabel: "invalid oneharness history list options",
				contractLabel: "invalid history list contract",
			},
		);
	}

	/**
	 * Remove history sessions.
	 *
	 * A dry run until `yes` is set, and the two answers are different documents:
	 * `dry_run` discriminates them, so a caller reads `removed` only from a run
	 * that removed something.
	 */
	async historyClear(
		options: HistoryClearOptions = {},
	): Promise<HistoryClearReport> {
		return await this.call(
			"historyClear",
			options,
			HistoryClearOptionsSchema,
			HistoryClearReportSchema,
		);
	}

	/** Rewrite legacy session files to the current record version. */
	async historyMigrate(
		options: HistoryMigrateOptions = {},
	): Promise<HistoryMigrateReport> {
		return await this.call(
			"historyMigrate",
			options,
			HistoryMigrateOptionsSchema,
			HistoryMigrateReportSchema,
		);
	}

	/**
	 * Index every session line the dated history index lacks: append one entry
	 * per run or event line its date's segment does not hold yet.
	 *
	 * Idempotent and append-only, and the only verb that reads every session
	 * file to build the index. The report names what was added per segment and
	 * every file that could not be read.
	 */
	async historyReindex(
		options: HistoryReindexOptions = {},
	): Promise<HistoryReindexReport> {
		return await this.call(
			"historyReindex",
			options,
			HistoryReindexOptionsSchema,
			HistoryReindexReportSchema,
		);
	}

	/**
	 * Read a run's pointer file (`historyPointerFile` on `run()`): one line per
	 * harness run begun with history on, naming where its session went.
	 *
	 * A missing file reads as empty; a torn or foreign line is counted in
	 * `skipped` rather than failing the read.
	 */
	async historyPointers(
		options: HistoryPointersOptions,
	): Promise<HistoryPointers> {
		return await this.call(
			"historyPointers",
			options,
			HistoryPointersOptionsSchema,
			HistoryPointersSchema,
		);
	}

	/**
	 * Yield each history record as it is recorded. Pass `runtime.signal` to
	 * cancel; see {@link StreamRuntime} for what a pending `next()` settles
	 * with on abort.
	 */
	historyWatch(
		options: HistoryWatchOptions = {},
		runtime: StreamRuntime = {},
	): AsyncGenerator<HistoryStreamEnvelope> {
		const input = parseContract(
			HistoryWatchOptionsSchema,
			options,
			"invalid oneharness history watch options",
		);
		const signal = streamSignal(runtime);
		return invokeStreamWith(
			this.options,
			capabilityArguments("historyWatch", input),
			HistoryStreamEnvelopeSchema,
			"invalid oneharness history watch contract",
			undefined,
			true,
			signal,
		);
	}
}
