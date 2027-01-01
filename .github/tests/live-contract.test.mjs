import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, cpSync, writeFileSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { resolve, join } from "node:path";
import { execFile, execFileSync, spawnSync } from "node:child_process";
import { parse, stringify } from "yaml";
import { history } from "./history.mjs";
import { evaluate, workflows, triggered, resolveJobs } from "../workflow-graph.mjs";
import { unpinnedRun } from "../harness-pins.mjs";
import { tmpdir } from "node:os";
// A ci.yml copy runs its source's command; a CLI ci.yml pins is the source's
// install at that pin (harness-pins.mjs).
const command = (s) =>
  unpinnedRun(
    s
      .split("\n")
      .filter((l) => !l.trim().startsWith("#"))
      .join("\n"),
  );
// Paid Mac CLI execution requires hosted credentials and a Mac runner.
// Structural command/credential checks do not claim native execution.
// llmlint: ignore-block[shell_test_tiers_stay_split] The required offline real Git/Python workflow suite runs in github-workflows:test, measured about 10 seconds, with no installs or model calls; artifact installation remains in the separate integration tier.
test("consolidated Mac job retains real live commands and credential bindings from every workflow", () => {
  const ci = parse(readFileSync(".github/workflows/ci.yml", "utf8")).jobs.check;
  const names = [
    "claude",
    "codex",
    "opencode",
    "goose",
    "qwen",
    "crush",
    "copilot",
    "cursor",
    "schema",
    "variants",
    "control",
  ];
  for (const name of names) {
    const workflow = parse(
      readFileSync(`.github/workflows/e2e-${name}.yml`, "utf8"),
    );
    const original = workflow.jobs.live;
    const noSkip = original.env?.OH_E2E_NO_SKIP ?? workflow.env?.OH_E2E_NO_SKIP;
    assert.equal(noSkip, 1, `${name}: source workflow demands a no-skip run`);
    for (const step of original.steps.filter(
      (s) => s.run && (!s.if || evaluate(s.if, { runner: { os: "macOS" } })),
    )) {
      const copies = ci.steps.filter(
        (s) =>
          s.run &&
          command(s.run) === command(step.run) &&
          s.if?.includes(`outputs.${name} == 'true'`),
      );
      assert.equal(
        copies.length,
        1,
        `${name}: missing/duplicate command ${step.name}`,
      );
      // The no-skip/selector flags move from the source workflow or job onto
      // the consolidated step, so they never reach the check job's gate steps.
      const { OH_E2E_NO_SKIP, OH_E2E_VARIANTS_API_ONLY, OH_E2E_VARIANTS_RUN_OPENCODE,
        OH_E2E_VARIANTS_RUN_QWEN, ...credentials } = copies[0].env ?? {};
      assert.deepEqual(
        Object.keys(credentials).length ? credentials : undefined,
        step.env,
        `${name}: credential/model drift`,
      );
      if (/^\s*just live-/m.test(step.run))
        assert.equal(OH_E2E_NO_SKIP, noSkip, `${name}: live step must keep the no-skip demand`);
      const context = {
        matrix: { os: "macos-latest" },
        needs: { "macos-policy": { outputs: { macos_required: "true" } } },
        github: {
          repository: "nickderobertis/oneharness",
          event: {
            pull_request: { head: { repo: { full_name: "fork/repo" } } },
          },
        },
        steps: { "live-paths": { outputs: { [name]: "true" } } },
        runner: { os: "macOS" },
      };
      assert.equal(
        evaluate(copies[0].if, context),
        false,
        `${name}: fork must not receive live credentials`,
      );
      context.github.event.pull_request.head.repo.full_name = context.github.repository;
      assert.equal(evaluate(copies[0].if, context), true, `${name}: trusted selected lane must execute`);
      context.steps["live-paths"].outputs[name] = "false";
      assert.equal(evaluate(copies[0].if, context), false, `${name}: unselected lane must omit`);
    }
  }
  const variants = ci.steps.find((s) => s.run === "just live-variants");
  assert.equal(variants.env.OH_E2E_VARIANTS_API_ONLY, 1);
  assert.equal(variants.env.OH_E2E_VARIANTS_RUN_OPENCODE, "1");
  assert.equal(variants.env.OH_E2E_VARIANTS_RUN_QWEN, "0");
});
test("real path-routing subprocess reads workflow filters and routes turn control on every trusted PR", () => {
  const fixture = history();
  try {
    cpSync(".github/workflows", join(fixture.cwd, ".github/workflows"), {
      recursive: true,
    });
    const output = join(fixture.cwd, "outputs");
    writeFileSync(output, "");
    execFileSync(process.execPath, [resolve(".github/live-paths.mjs")], {
      cwd: fixture.cwd,
      env: {
        ...process.env,
        BASE_SHA: "base",
        HEAD_SHA: "version-only",
        GITHUB_OUTPUT: output,
      },
    });
    const flags = Object.fromEntries(
      readFileSync(output, "utf8")
        .trim()
        .split("\n")
        .map((s) => s.split("=")),
    );
    assert.equal(flags.claude, "true");
    assert.equal(flags.codex, "true");
    assert.equal(flags.variants, "false");
    assert.equal(flags.control, "true");
    const routed = (head) => {
      writeFileSync(output, "");
      execFileSync(process.execPath,[resolve(".github/live-paths.mjs")],{cwd:fixture.cwd,env:{...process.env,BASE_SHA:"base",HEAD_SHA:head,GITHUB_OUTPUT:output}});
      return Object.fromEntries(readFileSync(output,"utf8").trim().split("\n").map(s=>s.split("=")));
    };
    fixture.git("checkout","-q","base");
    mkdirSync(join(fixture.cwd,"src/commands"),{recursive:true});
    writeFileSync(join(fixture.cwd,"src/commands/interrupt.rs"),"fn changed() {}\n");
    fixture.git("add","src/commands/interrupt.rs");fixture.git("commit","-qm","source path");fixture.git("tag","path-source");
    const source=routed("path-source");
    assert.equal(source.claude,"true");assert.equal(source.codex,"true");assert.equal(source.variants,"true");assert.equal(source.control,"true");
    fixture.git("checkout","-q","base");
    mkdirSync(join(fixture.cwd,"crates/sdk-contract"),{recursive:true});
    writeFileSync(join(fixture.cwd,"crates/sdk-contract/excluded.md"),"excluded path\n");
    fixture.git("add","crates/sdk-contract/excluded.md");fixture.git("commit","-qm","excluded path");fixture.git("tag","path-excluded");
    const excluded=routed("path-excluded");
    assert.equal(excluded.claude,"false");assert.equal(excluded.codex,"false");assert.equal(excluded.variants,"false");assert.equal(excluded.control,"true");

  } finally {
    fixture.dispose();
  }
});
// llmlint: ignore-end[shell_test_tiers_stay_split]

// The thread-open workload is selected by Nx, not by a list of paths: the real
// `just budgets-offline` and `just budgets` selections, asked of the real graph.
// llmlint: ignore-block[shell_test_tiers_stay_split] The task's own acceptance criterion places this proof in this file, run by github-workflows:test, and only the real Nx graph can answer what a change selects. It asks Nx for project names, runs no target, and takes about 4 seconds.
test("every change that can move a Codex thread's opening selects its budget, and a release selects it whatever changed", async () => {
  const budgeted = (...selection) =>
    new Promise((done, failed) => {
      execFile("bash", ["scripts/nx", "show", "projects", "--json", "--withTarget", "budgets", ...selection], { encoding: "utf8" }, (error, stdout, stderr) =>
        error ? failed(Error(`${selection.join(" ")}: ${stderr}`)) : done(JSON.parse(stdout.slice(stdout.indexOf("[")))),
      );
    });
  const justfile = readFileSync("justfile", "utf8");
  assert.match(justfile, /nx affected --base="\$base" -t budgets\r?\n/u);
  const everywhere = justfile.match(/nx run-many --all --exclude=(\S+) -t budgets,budgets-host/u);
  assert.ok(everywhere, "just budgets selects every project but the ones it names");
  const changed = (file) => budgeted("--affected", `--files=${file}`);
  for (const files of [
    ["crates/oneharness-core/src/io/app_server.rs", "crates/oneharness-core/src/domain/dialogue.rs", "crates/oneharness-core/src/domain/history.rs"],
    ["src/main.rs", ".harness-cli-versions", "codex-thread-open/thread_open_workload.py"],
  ])
    for (const [file, projects] of await Promise.all(files.map(async (f) => [f, await changed(f)])))
      assert.ok(projects.includes("codex-thread-open"), `${file} does not select codex-thread-open's budgets: ${projects}`);
  const [unrelated, release] = await Promise.all([changed("pool-maintenance/measure.sh"), budgeted(`--exclude=${everywhere[1].replaceAll("'", "")}`)]);
  assert.ok(!unrelated.includes("codex-thread-open"), "an unrelated change does not pay for the workload");
  assert.ok(release.includes("codex-thread-open"), "a release pull request runs it");
});
// llmlint: ignore-end[shell_test_tiers_stay_split]

// The Mac check runs the suite on every trusted PR (above), so a nightly run
// would re-spend six harnesses' paid calls on a result nobody reads.
test("turn control runs for a control-path PR and a manual dispatch, and never on a schedule", () => {
  const all = workflows();
  const control = all["e2e-control.yml"];
  assert.equal("schedule" in control.on, false, "e2e-control.yml must declare no schedule");
  assert.deepEqual(Object.keys(control.jobs), ["live"], "e2e-control.yml: only the live suite remains");
  const base = { action: "synchronize", branch: "main", paths: [], fork: false, publish: "off", manual: false, macosRequired: false, releaseOnly: false };
  const lanes = (scenario, input = {}) =>
    triggered(control, scenario)
      ? resolveJobs("e2e-control.yml", scenario, all, [], input).map((row) => `${row.job}@${row.runner}`)
      : [];
  assert.ok(control.on.pull_request.paths.length > 0);
  for (const path of control.on.pull_request.paths)
    assert.deepEqual(lanes({ ...base, event: "pull_request", paths: [path] }), ["live@ubuntu-latest"], `PR touching ${path}`);
  assert.deepEqual(lanes({ ...base, event: "pull_request", paths: ["README.md"] }), [], "a PR off the control path");
  assert.deepEqual(lanes({ ...base, event: "pull_request", paths: ["src/commands/interrupt.rs"], fork: true }), [], "a fork PR");
  const dispatch = { ...base, event: "workflow_dispatch", action: "" };
  assert.deepEqual(lanes(dispatch), ["live@ubuntu-latest"]);
  assert.deepEqual(lanes(dispatch, { os: "all" }), ["live@ubuntu-latest", "live@macos-latest"]);
  assert.deepEqual(lanes({ ...base, event: "schedule", action: "cron" }), [], "a scheduled run");
});

test("live variants preflight accepts the actual consolidated graph and rejects selector drift", () => {
  const cwd = mkdtempSync(join(process.env.ONEPIPELINE_NODE_SCRATCH_DIR ?? tmpdir(), "variants-routing-"));
  try {
    const ci = parse(readFileSync(".github/workflows/ci.yml", "utf8"));
    const path = join(cwd, "ci.yml");
    const workflowPath = join(cwd, "variants.yml");
    const workflowText = readFileSync(".github/workflows/e2e-variants.yml", "utf8");
    writeFileSync(workflowPath, workflowText);
    const run = () => spawnSync(process.execPath, [
      resolve(".github/variants-routing.mjs"), "--workflow",
      workflowPath, "--ci", path,
    ], { encoding: "utf8" });
    writeFileSync(path, stringify(ci));
    assert.equal(run().status, 0);
    const variantsStep = ci.jobs.check.steps.find((s) => s.run === "just live-variants");
    variantsStep.env.OH_E2E_VARIANTS_RUN_OPENCODE = "0";
    writeFileSync(path, stringify(ci));
    const failed = run();
    assert.notEqual(failed.status, 0);
    assert.match(failed.stderr, /Mac CI: preserve OpenCode variant selector/);
    variantsStep.env.OH_E2E_VARIANTS_RUN_OPENCODE = "1";
    writeFileSync(path, stringify(ci));
    assert.equal(run().status, 0);
    for (const invalid of [null, { jobs: {} }, { jobs: { check: { env: {}, steps: [{} , { if: 7 }] } } }]) {
      writeFileSync(path, stringify(invalid));
      const invalidRun = run();
      assert.notEqual(invalidRun.status, 0);
      assert.match(invalidRun.stderr, /Invalid .*?(mapping|steps)/);
    }
    writeFileSync(path, stringify(ci));
    for (const include of [null, {}, [null], [{ os: "ubuntu-latest", run_opencode: 1, run_qwen: "1" }]]) {
      writeFileSync(workflowPath, stringify({ jobs: { live: { strategy: { matrix: { include } } } } }));
      const invalidRun = run();
      assert.notEqual(invalidRun.status, 0);
      assert.match(invalidRun.stderr, /Invalid variants matrix/);
    }
    writeFileSync(workflowPath, workflowText);
    assert.equal(run().status, 0);
    const missing = spawnSync(process.execPath, [resolve(".github/variants-routing.mjs")], { encoding: "utf8" });
    assert.notEqual(missing.status, 0);
    assert.match(missing.stderr, /--workflow requires a workflow file path/);
  } finally { rmSync(cwd, { recursive: true, force: true }); }
});
test("a pinned Mac copy matches its source, but a swapped, dropped or floating install does not", () => {
  const ci = parse(readFileSync(".github/workflows/ci.yml", "utf8")).jobs.check;
  const source = parse(readFileSync(".github/workflows/e2e-copilot.yml", "utf8")).jobs.live.steps
    .find((s) => s.name === "Install Copilot CLI");
  const copy = ci.steps.find((s) => s.name === "Install Copilot CLI" && s.if?.includes("outputs.copilot == 'true'"));
  assert.match(copy.run, /@github\/copilot@\d+\.\d+\.\d+/, "ci.yml's Copilot install is no longer pinned");
  assert.equal(command(copy.run), command(source.run));
  const pinned = /@github\/copilot@\d+\.\d+\.\d+/;
  for (const drifted of [
    copy.run.replace(pinned, "@github/copilot-fork@1.0.114"),
    copy.run.replace(/npm install -g .*\n/, ""),
    copy.run.replace(pinned, "@github/copilot@latest"),
  ]) {
    assert.notEqual(drifted, copy.run);
    assert.notEqual(command(drifted), command(source.run), `accepted drifted copy: ${drifted}`);
  }
});
