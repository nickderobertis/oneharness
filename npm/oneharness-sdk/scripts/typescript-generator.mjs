import ts from "typescript";

const schemaMetadataKeys = new Set([
	"$defs",
	"$schema",
	"description",
	"examples",
	"title",
]);

/** @param {any} schema @returns {any} */
export const typescriptSchema = (schema) => {
	if (!schema || typeof schema !== "object" || Array.isArray(schema))
		return schema;
	const output = { ...schema };
	for (const keyword of ["properties", "$defs"]) {
		if (!schema[keyword] || typeof schema[keyword] !== "object") continue;
		output[keyword] = Object.fromEntries(
			Object.entries(schema[keyword]).map(([name, value]) => [
				name,
				typescriptSchema(value),
			]),
		);
	}
	for (const keyword of ["oneOf", "anyOf", "allOf"]) {
		if (Array.isArray(schema[keyword])) {
			output[keyword] = schema[keyword].map(typescriptSchema);
		}
	}
	if (schema.items && !Array.isArray(schema.items)) {
		output.items = typescriptSchema(schema.items);
	}
	if (
		schema.additionalProperties &&
		typeof schema.additionalProperties === "object"
	) {
		output.additionalProperties = typescriptSchema(schema.additionalProperties);
	}
	if (Object.keys(schema).every((key) => schemaMetadataKeys.has(key))) {
		output.tsType = "unknown";
	}
	return output;
};

/** @param {string} declarations @returns {string} */
export const exactOptionalProperties = (declarations) => {
	const source = ts.createSourceFile(
		"generated.ts",
		declarations,
		ts.ScriptTarget.Latest,
		true,
		ts.ScriptKind.TS,
	);
	/** @type {number[]} */
	const positions = [];
	/** @param {ts.Node} node */
	const visit = (node) => {
		if (ts.isPropertySignature(node) && node.questionToken && node.type) {
			if (!declarations.slice(node.type.end, node.end).trim().startsWith(";")) {
				throw new Error(
					`generated optional property has no terminator: ${node.getText(source)}; update the Rust schema or extend scripts/typescript-generator.mjs for this declaration shape, then rerun just sdk-generate`,
				);
			}
			positions.push(node.type.end);
		}
		ts.forEachChild(node, visit);
	};
	visit(source);
	let output = declarations;
	for (const position of positions.sort((left, right) => right - left)) {
		output = `${output.slice(0, position)} | undefined${output.slice(position)}`;
	}
	return output;
};
