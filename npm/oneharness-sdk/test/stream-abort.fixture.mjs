// Cancels each streaming method under real Node and reports what it left.
//
// Bun's `process.getActiveResourcesInfo()` is a stub that always answers `[]`,
// so the handle accounting a consumer's Node process sees is only observable
// here. `sdk.test.ts` bundles the SDK, runs this file with `node`, and asserts
// on the JSON it prints. Every child the SDK starts is seen through Node's
// `child_process` diagnostics channel — an observer, not a substitute — so its
// PID can be probed after the abort.
//
// argv: <bundled sdk> <oneharness binary> <mock harness> <empty history dir>
// (the harness's run log is written beside that history dir)
import { channel } from "node:diagnostics_channel";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { pathToFileURL } from "node:url";

const args = process.argv.slice(2);
if (args.length !== 4 || args.some((arg) => arg.trim() === "")) {
	process.stderr.write(
		`usage: stream-abort.fixture.mjs <bundled sdk> <oneharness binary> <mock harness> <empty history dir>; got ${JSON.stringify(args)}\n`,
	);
	process.exit(2);
}
const [sdkPath, binary, mock, historyDir] = args;
const harnessLog = join(dirname(historyDir), "harness.log");
const HARNESS_SLEEP_MS = 3_000;
const { OneHarness } = await import(pathToFileURL(sdkPath).href);
const client = new OneHarness({
	executable: binary,
	env: { ONEHARNESS_NO_CONFIG: "1" },
});

// Node's first `spawn` opens this process's own `process.stderr` (a pipe when
// the test runs us), whatever the caller does. It is not a handle the SDK
// opened, so both standard streams are opened before any baseline is read.
void process.stdout;
void process.stderr;

// The channel publishes before the child is spawned, so its `pid` is read
// later, from the `ChildProcess` itself.
/** @type {import("node:child_process").ChildProcess[]} */
let spawned = [];
channel("child_process").subscribe((message) => {
	spawned.push(message.process);
});

// Both streams are quiet without doubling oneharness: the watch reads a history
// that records nothing, and the run's harness — the paid boundary, the only
// thing doubled — sleeps and writes nothing.
const streams = {
	historyWatch: (signal) =>
		client.historyWatch({ allProjects: true, historyDir }, { signal }),
	runStream: (signal) =>
		client.runStream(
			{
				prompt: "stay quiet",
				harnesses: ["opencode"],
				mode: "bypass",
				env: {
					MOCK_SLEEP_MS: String(HARNESS_SLEEP_MS),
					MOCK_LOG_FILE: harnessLog,
				},
				bins: { opencode: mock },
			},
			{ signal },
		),
};

/** The handles a child process holds: its process wrap and its pipes. */
function childHandles() {
	const counts = { ProcessWrap: 0, PipeWrap: 0 };
	for (const name of process.getActiveResourcesInfo())
		if (name in counts) counts[name] += 1;
	return counts;
}

/**
 * The child handles once libuv has finished closing what the SDK closed.
 *
 * A handle Node closes leaves the list in the loop's close phase, which runs
 * after the microtasks that settle the stream's promise; one timer tick is the
 * next point at which a consumer's own code could observe it.
 */
async function settledHandles() {
	await sleep(0);
	return childHandles();
}

function running(pid) {
	// A child with no pid never started; probing `undefined` would read as gone.
	if (typeof pid !== "number") throw new Error("a started child has no pid");
	try {
		process.kill(pid, 0);
		return true;
	} catch {
		return false;
	}
}

const report = {};
for (const [method, start] of Object.entries(streams)) {
	spawned = [];
	const before = childHandles();
	const controller = new AbortController();
	const stream = start(controller.signal);
	const pending = stream.next();
	if (method === "runStream") {
		// CLI startup can exceed a fixed delay on Windows CI; cancellation must
		// happen after the harness starts to prove the CLI tears it down.
		const deadline = performance.now() + 10_000;
		while (true) {
			let log = "";
			try {
				log = readFileSync(harnessLog, "utf8");
			} catch (error) {
				if (error.code !== "ENOENT") throw error;
			}
			if (log === "S\n") break;
			if (log !== "" || performance.now() >= deadline)
				throw new Error(`harness did not become ready for abort: ${JSON.stringify(log)}`);
			await sleep(20);
		}
	} else {
		await sleep(500);
	}
	const startedBeforeAbort = spawned.length;
	controller.abort();
	const guard = sleep(10_000).then(() => "pending");
	const settled = await Promise.race([
		pending.then(
			(value) => ({ resolved: value }),
			(error) => ({
				rejected: error?.name,
				isReason: error === controller.signal.reason,
			}),
		),
		guard,
	]);
	let secondAbort = "ok";
	try {
		controller.abort();
	} catch (error) {
		secondAbort = String(error);
	}
	report[method] = {
		startedBeforeAbort,
		settled,
		running: spawned.map(({ pid }) => pid).filter(running),
		before,
		after: await settledHandles(),
		secondAbort,
	};

	spawned = [];
	const already = new AbortController();
	already.abort();
	const refused = await Promise.race([
		start(already.signal)
			.next()
			.then(
				(value) => ({ resolved: value }),
				(error) => ({
					rejected: error?.name,
					isReason: error === already.signal.reason,
				}),
			),
		sleep(2_000).then(() => "pending"),
	]);
	report[method].alreadyAborted = { spawned: spawned.length, refused };
}
// The CLI's own teardown must reach the harness it started: the mock logs `S`
// on start and `E` only once its sleep ends, so a harness the abort orphaned
// shows `E` after its sleep would have run out.
await sleep(HARNESS_SLEEP_MS + 1_000);
report.runStream.harnessLog = readFileSync(harnessLog, "utf8");
process.stdout.write(`${JSON.stringify(report)}\n`);
// A leaked child or pipe would otherwise keep this process alive; the report
// above has already said so.
process.exit(0);
