import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { compile } from "json-schema-to-typescript";
import { format } from "prettier";
// Not published (`files` is dist + README), so reaching the repo's shared
// generator wrapper here is safe: this script only ever runs from a checkout.
import { schemaBundle } from "../../../crates/sdk-contract/sdk-generator.mjs";
import { generatedFileMatches } from "./generated-file.mjs";
import {
	exactOptionalProperties,
	typescriptSchema,
} from "./typescript-generator.mjs";
import {
	generateZodModule,
	SDK_SCHEMA_ALIASES,
	SDK_SCHEMA_ROOTS,
} from "./zod-generator.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");
const out = resolve(root, "npm/oneharness-sdk/src/generated");
mkdirSync(out, { recursive: true });

const normalizeNewlines = (value) => value.replace(/\r\n?/gu, "\n");
const generatedBytes = (value) =>
	Buffer.from(`${normalizeNewlines(value).replace(/\n*$/u, "")}\n`, "utf8");
const readonlyArrayProperties = (declarations, schema) => {
	let output = declarations;
	for (const [name, property] of Object.entries(schema.properties ?? {})) {
		if (property?.type !== "array") continue;
		const escaped = name.replace(/[.*+?^${}()|[\]\\]/gu, "\\$&");
		const pattern = new RegExp(`^(\\s*${escaped}\\?: )([^;]+\\[\\]);$`, "mu");
		if (!pattern.test(output)) {
			throw new Error(
				`generated RunOptions array ${name} was not found in TypeScript output; update the Rust schema or extend scripts/generate.mjs for the new declaration shape, then rerun just sdk-generate`,
			);
		}
		output = output.replace(pattern, "$1readonly $2;");
	}
	return output;
};
const bundle = schemaBundle({
	script: "sdk-generate",
	crate: "oneharness-sdk-contract",
	example: "generate_sdk_schema",
	cwd: root,
	rerun: "just sdk-generate",
	reviver: (_key, value) =>
		typeof value === "string" ? normalizeNewlines(value) : value,
});
/**
 * Every contract module this package publishes, in one table.
 *
 * A root added to `sdk_schema::bundle` becomes a generated module by adding a
 * row here — the alternative, a hand-written `compile()` block per contract, is
 * what let ten verbs' option and report types go unwritten while the bundle
 * already carried them.
 *
 * `output` marks a contract oneharness *emits*: those are widened by
 * `typescriptSchema` so an additive field a newer CLI sends is `unknown` rather
 * than a type error, which is the same forward-compatibility the Zod side
 * preserves. An input contract is fully specified by definition, so it compiles
 * as written and stays strict.
 */
const CONTRACT_MODULES = Object.freeze([
	{
		module: "domain-history-lookup",
		key: "domain_history_lookup",
		type: "DomainHistoryLookup",
	},
	{
		module: "domain-put-options",
		key: "domain_put_options",
		type: "DomainPutOptions",
	},
	{ module: "domain-options", key: "domain_options", type: "DomainOptions" },
	{
		module: "domain-init-report",
		key: "domain_init_report",
		type: "DomainInitReport",
		output: true,
	},
	{
		module: "domain-declaration",
		key: "domain_declaration",
		type: "DomainDeclaration",
		output: true,
	},
	{
		module: "domain-audit",
		key: "domain_audit",
		title: true,
		type: "DomainAudit",
		output: true,
	},
	{
		module: "domain-export-options",
		key: "domain_export_options",
		type: "DomainExportOptions",
	},
	{
		module: "export-verdict",
		key: "export_verdict",
		type: "ExportVerdict",
		output: true,
	},
	{ module: "contracts", key: "run_report", type: "RunReport", output: true },
	{
		module: "run-stream-envelope",
		key: "run_stream_envelope",
		type: "RunStreamEnvelope",
		output: true,
	},
	{ module: "options", key: "run_options", type: "RunOptions", arrays: true },
	{ module: "history-lookup", key: "history_lookup", type: "HistoryLookup" },
	{
		module: "history-list-options",
		key: "history_list_options",
		type: "HistoryListOptions",
	},
	{
		module: "history-watch-options",
		key: "history_watch_options",
		type: "HistoryWatchOptions",
	},
	{
		module: "history",
		key: "history_record",
		type: "HistoryRecord",
		output: true,
	},
	{
		module: "history-line",
		key: "history_line",
		type: "HistoryLine",
		output: true,
	},
	{
		module: "history-stream-envelope",
		key: "history_stream_envelope",
		type: "HistoryStreamEnvelope",
		output: true,
	},
	// The two array roots carry no title of their own, so the compiler would
	// name them after their element type; `title` is what keeps the exported
	// name the one the client imports.
	{
		module: "history-show-entries",
		key: "history_show_entries",
		type: "HistoryShowEntries",
		output: true,
		title: true,
	},
	{
		module: "history-list",
		key: "history_list",
		type: "HistoryList",
		output: true,
		title: true,
	},
	{
		module: "registry",
		key: "list_report",
		type: "ListReport",
		output: true,
		banner: "oneharness",
	},
	{
		module: "detection",
		key: "detect_report",
		type: "DetectReport",
		output: true,
		banner: "oneharness",
	},
	{ module: "detect-options", key: "detect_options", type: "DetectOptions" },
	{ module: "config-options", key: "config_options", type: "ConfigOptions" },
	{
		module: "config-report",
		key: "config_report",
		type: "ConfigReport",
		output: true,
	},
	{ module: "sync-options", key: "sync_options", type: "SyncOptions" },
	{
		module: "sync-report",
		key: "sync_report",
		type: "SyncReport",
		output: true,
	},
	{ module: "init-options", key: "init_options", type: "InitOptions" },
	{ module: "usage-options", key: "usage_options", type: "UsageOptions" },
	{
		module: "usage-report",
		key: "usage_report",
		type: "UsageReport",
		output: true,
	},
	{ module: "gate-options", key: "gate_options", type: "GateOptions" },
	{ module: "mock-options", key: "mock_options", type: "MockOptions" },
	{
		module: "interrupt-options",
		key: "interrupt_options",
		type: "InterruptOptions",
	},
	{
		// The Rust type is `ControlResponse` — the frame the control socket
		// speaks, which `interrupt` happens to print. `title` renames it after
		// the capability's contract so the exported name matches the root the
		// Zod module imports, as it does for every other row.
		module: "interrupt-response",
		key: "interrupt_response",
		type: "InterruptResponse",
		output: true,
		title: true,
	},
	{
		module: "compact-options",
		key: "compact_options",
		type: "CompactOptions",
	},
	{
		module: "compact-outcome",
		key: "compact_outcome",
		type: "CompactOutcome",
		output: true,
	},
	{
		module: "session-context-options",
		key: "session_context_options",
		type: "SessionContextOptions",
	},
	{
		module: "session-context",
		key: "session_context",
		type: "SessionContext",
		output: true,
	},
	{
		module: "history-clear-options",
		key: "history_clear_options",
		type: "HistoryClearOptions",
	},
	{
		module: "history-clear-report",
		key: "history_clear_report",
		type: "HistoryClearReport",
		output: true,
	},
	{
		module: "history-migrate-options",
		key: "history_migrate_options",
		type: "HistoryMigrateOptions",
	},
	{
		module: "history-migrate-report",
		key: "history_migrate_report",
		type: "HistoryMigrateReport",
		output: true,
	},
	{
		module: "history-reindex-options",
		key: "history_reindex_options",
		type: "HistoryReindexOptions",
	},
	{
		module: "history-reindex-report",
		key: "history_reindex_report",
		type: "HistoryReindexReport",
		output: true,
	},
	{
		module: "history-pointers-options",
		key: "history_pointers_options",
		type: "HistoryPointersOptions",
	},
	{
		module: "history-pointers",
		key: "history_pointers",
		type: "HistoryPointers",
		output: true,
	},
]);

// The two lists above map a schema root to a module and a type name; the
// capability manifest is what says which roots must be there at all. Checking
// only that a listed root exists leaves the other direction open — a capability
// whose option or output root nobody added generates an SDK with no type for
// it, and the client then has nothing to validate against. So the manifest is
// the source, and a row here is the mapping rather than the decision.
{
	const typed = new Set([
		...CONTRACT_MODULES.map((contract) => contract.key),
		...SDK_SCHEMA_ROOTS.map((entry) => entry.key),
	]);
	const missing = [
		...new Set(
			bundle.capabilities
				.flatMap((capability) => [
					capability.options,
					capability.output,
					// A second form's roots are held to the same lists as the first's.
					capability.alternate?.options ?? null,
					capability.alternate?.output ?? null,
				])
				.filter((key) => key !== null && !typed.has(key)),
		),
	];
	if (missing.length > 0) {
		throw new Error(
			`the capability manifest names schema root(s) no generated module covers: ${missing.join(", ")}. Add a row to CONTRACT_MODULES in scripts/generate.mjs and to SDK_SCHEMA_ROOTS in scripts/zod-generator.mjs, then rerun just sdk-generate`,
		);
	}
}

/** @param {(typeof CONTRACT_MODULES)[number]} contract */
async function compileContract(contract) {
	const source = bundle[contract.key];
	if (source === undefined) {
		throw new Error(
			`sdk_schema::bundle emits no root \`${contract.key}\`; add it there or drop the row from CONTRACT_MODULES in scripts/generate.mjs, then rerun just sdk-generate`,
		);
	}
	const prepared = contract.output ? typescriptSchema(source) : source;
	const schema = contract.title
		? { ...prepared, title: contract.type }
		: prepared;
	const declarations = await compile(schema, contract.type, {
		bannerComment: `/* Generated from ${contract.banner ?? "oneharness-core"}. Do not edit. */`,
		additionalProperties: true,
		// An array bound is the runtime validator's to enforce (Zod `.min`/`.max`);
		// a tuple-typed declaration would not accept the array Zod infers.
		ignoreMinAndMaxItems: true,
		style: { endOfLine: "lf" },
	});
	return exactOptionalProperties(
		contract.arrays
			? readonlyArrayProperties(declarations, source)
			: declarations,
	);
}

/** @type {Record<string, Buffer>} */
const contractFiles = {};
for (const contract of CONTRACT_MODULES) {
	contractFiles[`${contract.module}.ts`] = generatedBytes(
		await compileContract(contract),
	);
}
/**
 * The capability manifest, as data the client builds argv from.
 *
 * Emitting it rather than restating it in `index.ts` is what makes a method's
 * argv the same declaration the audit and the Rust-side gates read: a flag
 * cannot be bound in the manifest and forgotten by the client, because the
 * client never lists flags at all.
 */
const capabilitiesModule = await format(
	`/* Generated from oneharness-core. Do not edit. */
export type FlagKind =
	| "positional"
	| "value"
	| "repeated"
	| "switch"
	| "key-value"
	| "trailing"
	| "window";

/** The three spellings a \`window\` binding renders exactly one of. */
export type WindowFlags = {
	readonly days: string;
	readonly since: string;
	readonly allTime: string;
};

/**
 * What both members of a suppressed pair rendering an argument means.
 *
 * Absent — a manifest older than the annotation — is \`refuse\`, the safe half:
 * a contradiction reported is recoverable, a contradiction edited out is a call
 * that ran as something the caller never asked for.
 */
export type UnlessResolution = "refuse" | "prefer";

/** One SDK option and the CLI flag it renders to. */
export type OptionBinding = {
	readonly option: string;
	/** Empty for a positional or trailing binding, which have no flag. */
	readonly flag: string;
	readonly kind: FlagKind;
	/** Another option that suppresses this one when it renders an argument. */
	readonly unless: string | null;
	/** Only present beside an \`unless\`, which it says how to resolve. */
	readonly unless_resolution?: UnlessResolution;
	/** Only present on a \`window\` binding: the flag each window renders. */
	readonly window?: WindowFlags;
};

/** How a verb's stdout reaches a caller. */
export type StdoutShape = "json" | "jsonl" | "text";

/**
 * A second form of one capability: a call that sets \`when\` takes \`options\`
 * and reads stdout as \`stdout\`, validating against \`output\` when there is one.
 */
export type AlternateForm = {
	readonly when: string;
	readonly options: string;
	readonly output: string | null;
	readonly stdout: StdoutShape;
};

/** One thing the CLI can do, and how this client reaches it. */
export type Capability = {
	readonly method: string;
	readonly argv: readonly string[];
	readonly options: string | null;
	readonly output: string | null;
	readonly stdout: StdoutShape;
	readonly stdin: boolean;
	readonly rust: string;
	readonly always: readonly string[];
	readonly bindings: readonly OptionBinding[];
	readonly uncovered: readonly { readonly flag: string; readonly reason: string }[];
	/** Only present on a capability with a second form. */
	readonly alternate?: AlternateForm;
};

/**
 * Every capability the CLI declares, keyed by method. \`as const\` keeps each
 * key a literal so \`CapabilityMethod\` is the union of method names rather
 * than \`string\`, and \`satisfies\` holds every entry to \`Capability\` without
 * widening the literals an annotation would.
 */
export const CAPABILITIES = ${JSON.stringify(
		Object.fromEntries(
			bundle.capabilities.map((capability) => [capability.method, capability]),
		),
		null,
		1,
	)} as const satisfies Record<string, Capability>;

export type CapabilityMethod = keyof typeof CAPABILITIES;
`,
	{ parser: "typescript", endOfLine: "lf", useTabs: true },
);
const zod = await format(
	generateZodModule(bundle, SDK_SCHEMA_ROOTS, SDK_SCHEMA_ALIASES),
	{
		parser: "typescript",
		endOfLine: "lf",
		printWidth: 120,
		tabWidth: 2,
		useTabs: false,
	},
);
const files = {
	"schemas.json": generatedBytes(JSON.stringify(bundle, null, 2)),
	...contractFiles,
	"capabilities.ts": generatedBytes(capabilitiesModule),
	"zod.ts": generatedBytes(zod),
};
let stale = false;
for (const [name, content] of Object.entries(files)) {
	const path = resolve(out, name);
	if (process.argv.includes("--check")) {
		if (!generatedFileMatches(path, content)) stale = true;
	} else writeFileSync(path, content);
}
if (stale) {
	console.error("generated SDK contracts are stale; run just sdk-generate");
	process.exit(1);
}
