import { expect, test } from "bun:test";
import { execFileSync, spawnSync } from "node:child_process";
import {
	copyFileSync,
	existsSync,
	mkdirSync,
	readFileSync,
	rmSync,
	symlinkSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { generatedFileMatches } from "../scripts/generated-file.mjs";
import {
	exactOptionalProperties,
	typescriptSchema,
} from "../scripts/typescript-generator.mjs";
import {
	generateZodModule,
	SDK_SCHEMA_ALIASES,
	SDK_SCHEMA_ROOTS,
} from "../scripts/zod-generator.mjs";
import { scratchSync } from "./scratch.mjs";
import { registerScratchCleanup } from "./scratch-hook.mjs";

// Whatever a test does with its scratch checkout, the framework takes it back.
registerScratchCleanup();

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../../..");
const sdkDirectory = "npm/oneharness-sdk";
const generatedDirectory = `${sdkDirectory}/src/generated`;
const lfSdkFile = /\.(?:m?js|ts|json)$/u;

test("SDK inputs stay LF under Windows checkout semantics", () => {
	const checkout = scratchSync("checkout");
	const checkoutInputs = execFileSync("git", ["ls-files", "--", sdkDirectory], {
		cwd: root,
		encoding: "utf8",
	})
		.trimEnd()
		.split("\n")
		.filter((path) => lfSdkFile.test(path));
	const generated = checkoutInputs.filter((path) =>
		path.startsWith(`${generatedDirectory}/`),
	);
	const authored = checkoutInputs.filter(
		(path) => !path.startsWith(`${generatedDirectory}/`),
	);

	execFileSync(
		"git",
		[
			"-c",
			"core.autocrlf=true",
			"-c",
			"core.eol=crlf",
			"checkout-index",
			`--prefix=${checkout.replaceAll("\\", "/")}/`,
			"--",
			...checkoutInputs,
		],
		{ cwd: root },
	);

	expect(generated.length).toBeGreaterThan(0);
	expect(authored.length).toBeGreaterThan(0);
	for (const path of checkoutInputs) {
		const content = readFileSync(resolve(checkout, path));
		expect(content.includes(Buffer.from("\r\n"))).toBe(false);
		expect(content.at(-1)).toBe("\n".charCodeAt(0));
	}
});

test("a missing generated contract is reported as stale", () => {
	const missing = resolve(
		tmpdir(),
		`oneharness-missing-${crypto.randomUUID()}`,
	);
	expect(generatedFileMatches(missing, Buffer.from("expected"))).toBe(false);
});

test("schema generation builds into the clone-root target directory", () => {
	// No entry point names a target directory of its own any more, so each
	// builds wherever `.cargo/config.toml` sends every cargo invocation in this
	// clone. Every one below is driven rather than a representative, because
	// each reaches cargo independently and so can regress on its own. Both
	// locations are cleared first because residue lies: a restored CI cache or
	// an older checkout's build can leave the legacy sub-directory standing, so
	// what is found there afterwards must be this run's doing to mean anything.
	const suffix = process.platform === "win32" ? ".exe" : "";
	const example = (name: string) => ({
		built: resolve(root, "target/debug/examples", `${name}${suffix}`),
		legacy: resolve(
			root,
			"target/sdk-schema-generator/debug/examples",
			`${name}${suffix}`,
		),
	});
	const sdkExample = example("generate_sdk_schema");
	const coreExample = example("generate_core_sdk_schema");
	const callers = [
		{
			command: "node",
			args: ["scripts/generate.mjs", "--check"],
			cwd: resolve(root, sdkDirectory),
			builds: sdkExample,
		},
		{
			command: "bash",
			args: ["scripts/check-capability-surface.sh"],
			cwd: root,
			builds: coreExample,
		},
		{
			command: "node",
			args: ["scripts/sdk-coverage.mjs"],
			cwd: root,
			builds: coreExample,
		},
		{
			command: "node",
			args: ["scripts/parity-audit.mjs", "--check"],
			cwd: root,
			builds: coreExample,
		},
	];
	const { CARGO_TARGET_DIR: _unset, ...env } = process.env;
	for (const { command, args, cwd, builds } of callers) {
		rmSync(builds.built, { force: true });
		rmSync(builds.legacy, { force: true });
		const run = spawnSync(command, args, { cwd, env, encoding: "utf8" });
		// Together, so a failure names the caller and carries what it printed.
		expect({ caller: args[0], status: run.status, stderr: run.stderr }).toEqual(
			{ caller: args[0], status: 0, stderr: "" },
		);
		expect(existsSync(builds.built)).toBe(true);
		expect(existsSync(builds.legacy)).toBe(false);
	}
	// Four real generator invocations, so they compile the workspace crates like
	// the stale-contract test below and need the same budget: what they assert
	// is where Cargo wrote, never how fast. bun's 5s default is under a cold
	// compile on a busy host.
}, 240_000);

test("generated optional properties remain exact-optional compatible", () => {
	expect(
		exactOptionalProperties(
			"export interface Options {\n  name?: string;\n  env?: {\n    [key: string]: string;\n  };\n}\n",
		),
	).toBe(
		"export interface Options {\n  name?: string | undefined;\n  env?: {\n    [key: string]: string;\n  } | undefined;\n}\n",
	);
	expect(() =>
		exactOptionalProperties("type Broken = {\n  value?: {\n"),
	).toThrow("generated optional property has no terminator");
	expect(() =>
		exactOptionalProperties("type Broken = {\n  value?: {\n"),
	).toThrow(
		"extend scripts/typescript-generator.mjs for this declaration shape, then rerun just sdk-generate",
	);
});

test("generated nested optional fields and array elements stay exact-optional compatible", () => {
	expect(
		exactOptionalProperties(
			"interface Nested {\n  env?: {\n    name?: string;\n  };\n  rows?: {\n    count?: number;\n  }[];\n}\n",
		),
	).toBe(
		"interface Nested {\n  env?: {\n    name?: string | undefined;\n  } | undefined;\n  rows?: {\n    count?: number | undefined;\n  }[] | undefined;\n}\n",
	);
});

test("multiline optional array unions terminate before the next field", () => {
	expect(
		exactOptionalProperties(
			"interface Nested {\n  rows?:\n    | {\n        count?: number;\n      }[]\n    | null;\n  next?: string;\n}\n",
		),
	).toBe(
		"interface Nested {\n  rows?:\n    | {\n        count?: number | undefined;\n      }[]\n    | null | undefined;\n  next?: string | undefined;\n}\n",
	);
});

test("TypeScript generation preserves unconstrained JSON values", () => {
	const unconstrained = { description: "any JSON value" };
	const transformed = typescriptSchema({
		type: "object",
		properties: { value: unconstrained },
		$defs: { Defined: unconstrained },
		oneOf: [unconstrained],
		anyOf: [unconstrained],
		allOf: [unconstrained],
		items: unconstrained,
		additionalProperties: unconstrained,
	});
	expect(transformed.properties.value.tsType).toBe("unknown");
	expect(transformed.$defs.Defined.tsType).toBe("unknown");
	expect(transformed.oneOf[0].tsType).toBe("unknown");
	expect(transformed.anyOf[0].tsType).toBe("unknown");
	expect(transformed.allOf[0].tsType).toBe("unknown");
	expect(transformed.items.tsType).toBe("unknown");
	expect(transformed.additionalProperties.tsType).toBe("unknown");
	expect(typescriptSchema(true)).toBe(true);
	expect(typescriptSchema([unconstrained])).toEqual([unconstrained]);
});

test("Zod generation is deterministic and encodes deliberate unknown-key behavior", () => {
	const bundle = {
		input: {
			title: "Input",
			type: "object",
			properties: { prompt: { type: "string", minLength: 1 } },
			required: ["prompt"],
			additionalProperties: false,
		},
		output: {
			title: "Output",
			type: "object",
			properties: {
				value: { type: "integer", minimum: 0 },
				requiredUnknown: true,
				optionalUnknown: true,
			},
			required: ["value", "requiredUnknown"],
		},
	};
	const roots = [
		{ key: "input", type: "Input", module: "input" },
		{ key: "output", type: "Output", module: "output" },
	];
	const first = generateZodModule(bundle, roots);
	expect(generateZodModule(bundle, roots)).toBe(first);
	expect(first).toContain("InputSchema: z.ZodType<Input> = z.strictObject");
	expect(first).toContain("OutputSchema: z.ZodType<Output> = z.looseObject");
	expect(first).toContain(
		'"value": z.int().gte(0).refine((value) => value !== undefined, { message: "Required" })',
	);
	expect(first).toContain(
		'"requiredUnknown": z.unknown().refine((value) => value !== undefined, { message: "Required" })',
	);
	expect(first).toContain('"optionalUnknown": z.unknown().optional()');
});

test("focused Zod generator covers the complete checked-in Rust schema bundle", () => {
	const bundle = JSON.parse(
		readFileSync(resolve(root, generatedDirectory, "schemas.json"), "utf8"),
	);
	const generated = generateZodModule(
		bundle,
		SDK_SCHEMA_ROOTS,
		SDK_SCHEMA_ALIASES,
	);
	for (const name of [
		"RunOptions",
		"HistoryLookup",
		"HistoryLookupBySession",
		"HistoryLookupByLast",
		"HistoryListOptions",
		"HistoryWatchOptions",
		"RunReport",
		"RunStreamEnvelope",
		"RunResult",
		"ActionEvent",
		"Usage",
		"HistoryRecord",
		"HistoryStreamEnvelope",
		"HistoryShowEntries",
		"HistoryList",
		"HistorySessionSummary",
		"ListReport",
		"DetectReport",
	]) {
		expect(generated).toContain(`export const ${name}Schema`);
	}
	// These three version-gated history unions (the third is `history show`'s
	// entry, a record or an in-flight run) expand into thousands of TypeScript
	// alternatives. Keep the runtime validators exact while making only their
	// compile-time assignment opaque; every smaller schema remains inferred and
	// checked directly against its generated type.
	expect(generated.match(/as unknown as z\.ZodType/g)).toHaveLength(3);
	expect(generated).toContain("as unknown as z.ZodType<HistoryLine>");
	expect(generated).toContain("as unknown as z.ZodType<HistoryRecord>");
	expect(generated).toContain("as unknown as z.ZodType<HistoryShowEntry>");
	expect(generated).toContain(
		"export const RunReportSchema: z.ZodType<RunReport>",
	);
	expect(generated).toContain(
		"export const RunStreamEnvelopeSchema: z.ZodType<RunStreamEnvelope>",
	);
	expect(generated).toContain(
		"export const HistoryStreamEnvelopeSchema: z.ZodType<HistoryStreamEnvelope>",
	);
	expect(generated).toContain("z.lazy(() => RunResultSchema)");
	expect(generated).toContain("z.record(z.string(), z.string())");
	const options = readFileSync(
		resolve(root, generatedDirectory, "options.ts"),
		"utf8",
	);
	expect(options).toContain("cwd?: string | undefined;");
	const contracts = readFileSync(
		resolve(root, generatedDirectory, "contracts.ts"),
		"utf8",
	);
	expect(contracts).toContain("input?: unknown | undefined;");
	expect(contracts).toContain("[k: string]: unknown;");
});

test("Zod generation rejects schema keywords it cannot enforce", () => {
	expect(() =>
		generateZodModule(
			{
				instant: {
					title: "Instant",
					type: "string",
					format: "date-time",
				},
			},
			[{ key: "instant", type: "Instant", module: "instant" }],
		),
	).toThrow("unsupported JSON Schema string format date-time");
});

test("Zod generation validates every supported schema boundary", () => {
	const render = (schema: object) =>
		generateZodModule({ boundary: schema }, [
			{ key: "boundary", type: "Boundary", module: "boundary" },
		]);
	const reject = (schema: object, message: string) =>
		expect(() => render(schema)).toThrow(message);

	reject(
		{ type: "string", minItems: 1 },
		"unsupported JSON Schema keyword boundary.minItems",
	);
	reject(
		{ type: "string", minItems: 1 },
		"extend scripts/zod-generator.mjs to enforce it, then rerun just sdk-generate",
	);
	// A string's length is measured in code points, not the UTF-16 code units
	// Zod's `.max()` counts, so the bound is generated as a spread instead.
	expect(render({ type: "string", minLength: 1, maxLength: 4 })).toContain(
		"z.string().min(1).refine((value) => [...value].length <= 4",
	);
	expect(
		render({ type: "string", not: { pattern: "[\\u0000-\\u001f]" } }),
	).toContain(
		'.refine((value) => !new RegExp("[\\\\u0000-\\\\u001f]", "u").test(value)',
	);
	for (const unsupported of [
		{ pattern: "a", minLength: 1 },
		{ minLength: 1 },
		true,
	]) {
		reject(
			{ type: "string", not: unsupported },
			"unsupported JSON Schema `not` at boundary.not",
		);
	}
	// A keyword no member of a nullable union claims would otherwise be filtered
	// away silently rather than enforced.
	reject(
		{ type: ["string", "null"], minItems: 1 },
		"unsupported JSON Schema keyword boundary.minItems",
	);
	expect(render({ type: ["string", "null"], not: { pattern: "x" } })).toContain(
		".test(value)",
	);
	reject({ $ref: "other.json" }, "unsupported non-local JSON Schema reference");
	reject(
		{ $ref: "#/$defs/not/a/name" },
		"unsupported JSON Schema definition name",
	);
	reject(
		{ type: "number", format: "decimal128" },
		"unsupported JSON Schema number format decimal128",
	);
	expect(
		render({
			type: "number",
			minimum: 1,
			maximum: 10,
			exclusiveMinimum: 0,
			exclusiveMaximum: 11,
			multipleOf: 0.5,
		}),
	).toContain("z.number().gte(1).lte(10).gt(0).lt(11).multipleOf(0.5)");
	reject({ type: "array" }, "array schema needs one items schema");
	reject(
		{ type: "array", items: [{ type: "string" }] },
		"array schema needs one items schema",
	);
	reject(
		{ type: "array", items: { type: "string" }, uniqueItems: true },
		"unsupported JSON Schema keyword boundary.uniqueItems",
	);
	reject(
		{ type: "object", minProperties: 1 },
		"unsupported JSON Schema object size constraint",
	);
	reject(
		{ type: "object", properties: {}, required: ["missing"] },
		"required property boundary.missing has no schema",
	);
	reject(
		{ type: "object", properties: { broken: undefined } },
		"property boundary.broken has no schema",
	);
	expect(
		render({
			type: "object",
			properties: { known: { type: "string" } },
			additionalProperties: { type: "boolean" },
		}),
	).toContain(".catchall(z.boolean())");
	reject(
		{ type: "object", properties: { broken: null } },
		"invalid JSON Schema node",
	);
	expect(render({ enum: ["one", "two"] })).toContain(
		'z.union([z.literal("one"), z.literal("two")])',
	);
	expect(
		render({ allOf: [{ type: "string" }, { enum: ["value"] }] }),
	).toContain('z.intersection(z.string(), z.literal("value"))');
	expect(render({ allOf: [] })).toContain("z.unknown()");
	// A rule that cuts across every branch is stated beside the branch list, not
	// restated inside each: JSON Schema ANDs keywords at one level, so the union
	// and its sibling constraints have to intersect rather than one winning.
	expect(
		render({
			oneOf: [{ type: "string" }, { type: "number" }],
			allOf: [{ enum: ["value", 1] }],
		}),
	).toContain(
		'z.intersection(z.union([z.string(), z.number()]), z.union([z.literal("value"), z.literal(1)]))',
	);
	expect(
		render({ anyOf: [{ type: "string" }], allOf: [{ enum: ["value"] }] }),
	).toContain('z.intersection(z.string(), z.literal("value"))');
	reject(
		{ oneOf: [{ type: "string" }], minItems: 1 },
		"unsupported JSON Schema keyword boundary.minItems",
	);
	reject({ type: "date" }, "unsupported JSON Schema type date");
	expect(() =>
		generateZodModule({}, [
			{ key: "missing", type: "Missing", module: "missing" },
		]),
	).toThrow("Rust schema bundle is missing missing");
	expect(() =>
		generateZodModule(
			{
				first: { type: "object", $defs: { Shared: { type: "string" } } },
				second: { type: "object", $defs: { Shared: { type: "number" } } },
			},
			[
				{ key: "first", type: "First", module: "first" },
				{ key: "second", type: "Second", module: "second" },
			],
		),
	).toThrow("conflicting Rust schemas named Shared");
	expect(() =>
		generateZodModule({ invalid: { type: "object", $defs: { Flag: true } } }, [
			{ key: "invalid", type: "Invalid", module: "invalid" },
		]),
	).toThrow("Rust schema definition invalid.Flag is not an object");
});

test("generator check reports a missing generated contract as stale", () => {
	const checkout = scratchSync("generate");

	execFileSync(
		"git",
		["checkout-index", `--prefix=${checkout.replaceAll("\\", "/")}/`, "-a"],
		{ cwd: root },
	);
	// The root Bun workspace installs isolated: each entry in the SDK's
	// `node_modules` is a relative link into the root `node_modules/.bun` store.
	// Linking the SDK's directory alone resolves on Linux, which follows a
	// relative link from where it physically lives, but not on Windows, which
	// resolves it from the junctioned path — `<checkout>/node_modules/.bun`. So
	// the copy gets both, laid out as the workspace it was copied from.
	for (const modules of ["node_modules", `${sdkDirectory}/node_modules`]) {
		symlinkSync(
			resolve(root, modules),
			resolve(checkout, modules),
			process.platform === "win32" ? "junction" : "dir",
		);
	}
	// The copy's own `.cargo/config.toml` would build it into `<checkout>/target`
	// from cold — every run a full compile of the dependency graph, which overran
	// this test's budget on a loaded host. So the run is pointed at this clone's
	// own target directory, already warm from `generate:check` (the Python SDK's
	// test does the same); only the workspace crates, whose source path differs,
	// rebuild here. That the copy's own `target` never appears is what proves
	// the generator honoured the inherited directory rather than its config.
	const missing = resolve(checkout, generatedDirectory, "zod.ts");
	copyFileSync(resolve(root, generatedDirectory, "zod.ts"), missing);
	rmSync(missing);
	const result = spawnSync(
		"node",
		[`${sdkDirectory}/scripts/generate.mjs`, "--check"],
		{
			cwd: checkout,
			env: { ...process.env, CARGO_TARGET_DIR: resolve(root, "target") },
			encoding: "utf8",
		},
	);

	expect(result.status).toBe(1);
	expect(existsSync(resolve(checkout, "target"))).toBe(false);
	expect(result.stderr.trim()).toBe(
		"generated SDK contracts are stale; run just sdk-generate",
	);
	expect(existsSync(missing)).toBe(false);
	// Still a real generator invocation, so it builds the workspace crates; the
	// budget covers that on a busy CI host, not a cold compile of everything.
}, 120_000);

test("the parity audit reads the gate composition from a Windows checkout", () => {
	// Git rewrites every unpinned text file to CRLF on a Windows checkout
	// (core.autocrlf=true), the justfile among them, and the audit reads the
	// `check` recipe's `-t <targets>` list out of it. Check the tree out under
	// those rules here, so the one platform whose checkout this is need not be
	// the only place a line-ending assumption can fail.
	const checkout = scratchSync("crlf-parity");
	execFileSync(
		"git",
		[
			"-c",
			"core.autocrlf=true",
			"-c",
			"core.eol=crlf",
			"checkout-index",
			`--prefix=${checkout.replaceAll("\\", "/")}/`,
			"-a",
		],
		{ cwd: root },
	);
	expect(readFileSync(resolve(checkout, "justfile"), "utf8")).toContain(
		'check tier="affected":\r\n',
	);
	// Warm builds from this clone's own target directory, as the test above does.
	const result = spawnSync("node", ["scripts/parity-audit.mjs", "--check"], {
		cwd: checkout,
		env: { ...process.env, CARGO_TARGET_DIR: resolve(root, "target") },
		encoding: "utf8",
	});
	expect({ status: result.status, stderr: result.stderr }).toEqual({
		status: 0,
		stderr: "",
	});
}, 120_000);

test("SDK packing reports a missing Cargo version without a stack trace", () => {
	const checkout = scratchSync("pack");
	mkdirSync(resolve(checkout, "scripts"));
	copyFileSync(
		resolve(root, "scripts/sdk-pack.mjs"),
		resolve(checkout, "scripts/sdk-pack.mjs"),
	);
	writeFileSync(
		resolve(checkout, "Cargo.toml"),
		'[package]\nname = "broken"\n',
	);

	try {
		execFileSync(process.execPath, ["scripts/sdk-pack.mjs"], {
			cwd: checkout,
			stdio: "pipe",
		});
		throw new Error("sdk-pack unexpectedly accepted a missing version");
	} catch (error) {
		if (!(error instanceof Error) || !("stderr" in error)) throw error;
		const stderr = String(error.stderr);
		expect(stderr).toContain("Cargo.toml has no [package] version");
		expect(stderr).toContain("restore the root manifest");
		expect(stderr).not.toContain("at file:");
	}
});
