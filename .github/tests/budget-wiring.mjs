// How this repository's CI saves its budget results for the budget-results
// job (nickderobertis/onebudgetspec-github-action, collect-only), and the
// check graph.test.mjs runs over it: the list below against the budgets files,
// Nx targets, justfile and workflows the repository really has.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { parse } from "yaml";
import { render, resolveJobs } from "../workflow-graph.mjs";

export const collector = "nickderobertis/onebudgetspec-github-action@v1";
export const collectJob = "budget-results";
export const collectPermissions = { contents: "read", actions: "read", "pull-requests": "write" };
// The checks main requires (branch protection), none of which may wait for budget-results.
export const requiredChecks = [
  "check (macos-latest)",
  "check (ubuntu-latest)",
  "check (windows-latest)",
  "deny",
  "llmlint",
  "pr-title",
];

const liveReason = (workflow) =>
  `measured only by the paid live workflow ${workflow}, in runs of its own that budget-results cannot collect from`;

// One entry per budgets file: the Nx target that measures it, the report that
// target saves, the CI steps that run it and the job uploading the report; or
// why this repository's pull request CI does not measure it.
export const budgetResults = {
  ".github/budgets.yaml": {
    budgets: ["oneharness-macos-jobs-per-run", "oneharness-macos-runs-per-change"],
    target: "github-workflows:budgets",
    report: "budget-reports/github-workflows.json",
    workflow: "ci.yml",
    job: "check",
    steps: ["just budgets-offline", "just budgets"],
  },
  "crates/oneharness-core/budgets.yaml": {
    budgets: ["oneharness-sealed-store-first-run-bytes", "oneharness-sealed-store-unchanged-run-bytes"],
    target: "oneharness-core:budgets",
    report: "budget-reports/oneharness-core.json",
    workflow: "ci.yml",
    job: "check",
    steps: ["just budgets-offline", "just budgets"],
  },
  "crates/change-capture-workload/budgets.yaml": {
    budgets: ["oneharness-change-capture-turn-seconds", "oneharness-change-capture-turn-storage-megabytes"],
    target: "change-capture-workload:budgets",
    report: "budget-reports/change-capture-workload.json",
    workflow: "ci.yml",
    job: "check",
    steps: ["just budgets-offline", "just budgets"],
  },
  "codex-thread-open/budgets.yaml": {
    budgets: ["codex-large-thread-open-seconds"],
    target: "codex-thread-open:budgets",
    report: "budget-reports/codex-thread-open.json",
    workflow: "ci.yml",
    job: "check",
    steps: ["just budgets-offline", "just budgets"],
    // The record comes from a real Codex, which the job installs first; where
    // the flag is not set, a machine without it checks nothing and says so.
    workload: { target: "codex-thread-open:measure", installs: "@openai/codex", required: "OH_THREAD_OPEN_REQUIRED" },
  },
  "pool-maintenance/budgets.yaml": {
    budgets: ["oneharness-pool-maintenance-seconds"],
    target: "pool-maintenance:budgets-host",
    report: "budget-reports/pool-maintenance.json",
    workflow: "ci.yml",
    job: "check",
    // The full sweep's step alone: only the release pull request measures it.
    steps: ["just budgets"],
  },
  "live/control/budgets.yaml": {
    budgets: ["codex-shared-server-rss-growth", "codex-run-overlay-added-seconds"],
    unmeasured: liveReason("e2e-control.yml"),
  },
  "live/pr-matrix/harness/codex/budgets.yaml": {
    budgets: [
      "codex-launch-network-bytes",
      "codex-usage-probe-network-bytes",
      "codex-live-suite-network-bytes",
    ],
    unmeasured: liveReason("e2e-codex.yml"),
  },
};

export const artifactName = (job) => `budget-check-results-${job}`;

const workingTreeFiles = (pattern) =>
  execFileSync("git", ["ls-files", "--cached", "--others", "--exclude-standard", "-z", "--", pattern], {
    encoding: "utf8",
  })
    .split("\0")
    .filter(Boolean);

const isObject = (value) => typeof value === "object" && value !== null && !Array.isArray(value);
// A targets map whose every target is an object with the shapes the check reads.
function targetsOf(targets, source) {
  if (targets === undefined) return {};
  if (!isObject(targets)) throw Error(`Invalid targets in ${source}. Next: make targets an object.`);
  for (const [name, target] of Object.entries(targets)) {
    const options = target?.options ?? {};
    const commands = options.commands ?? [];
    if (
      !isObject(target) ||
      !isObject(options) ||
      !["undefined", "boolean"].includes(typeof target.cache) ||
      !(target.outputs === undefined || (Array.isArray(target.outputs) && target.outputs.every((o) => typeof o === "string"))) ||
      !["undefined", "string"].includes(typeof options.command) ||
      !Array.isArray(commands) ||
      !commands.every((c) => typeof c === "string" || (isObject(c) && typeof c.command === "string"))
    )
      throw Error(
        `Invalid target ${name} in ${source}. Next: give it a boolean cache, string outputs, and string commands.`,
      );
  }
  return targets;
}

// The repository as the check reads it, each part replaceable by a test.
export function repository() {
  const budgetFiles = Object.fromEntries(
    workingTreeFiles("*budgets.yaml")
      .filter((file) => file.split("/").at(-1) === "budgets.yaml")
      .sort()
      .map((file) => {
        const document = parse(readFileSync(file, "utf8"));
        if (!Array.isArray(document?.budgets) || document.budgets.some((b) => typeof b?.id !== "string"))
          throw Error(`Invalid budgets file ${file}. Next: give it a budgets list whose entries each have an id.`);
        return [file, document.budgets.map((b) => b.id)];
      }),
  );
  const projects = Object.fromEntries(
    workingTreeFiles("*project.json")
      .filter((file) => file.split("/").at(-1) === "project.json")
      .map((file) => {
        const project = JSON.parse(readFileSync(file, "utf8"));
        if (typeof project?.name !== "string" || !project.name)
          throw Error(`Invalid Nx project ${file}. Next: give it a name.`);
        return [project.name, targetsOf(project.targets, file)];
      }),
  );
  return {
    budgetFiles,
    projects,
    targetDefaults: targetsOf(JSON.parse(readFileSync("nx.json", "utf8")).targetDefaults, "nx.json targetDefaults"),
    justfile: readFileSync("justfile", "utf8").replace(/\r\n/gu, "\n"),
  };
}

const commandsOf = (target) => {
  const options = target.options ?? {};
  const list = options.commands ?? (options.command === undefined ? [] : [options.command]);
  return list.map((c) => (typeof c === "string" ? c : c.command));
};
const measures = (command) => /\bonebudgetspec\s+check\b/u.test(command);
// The one report a check saves; none, or more than one, reads as no report.
const savedReport = (command) => {
  const saved = [...command.matchAll(/--save-results[ =](\S+)/gu)].map((m) => m[1]);
  return saved.length === 1 ? saved[0] : undefined;
};
const recipe = (justfile, name) =>
  justfile.match(new RegExp(`^${name}(?: [^\\n:]*)?:[^\\n]*\\n((?:[ \\t]+\\S.*\\n|\\n)*)`, "mu"))?.[1] ?? "";
const covers = (path, report) => {
  const directory = path.replace(/\/+$/u, "");
  return report === directory || report.startsWith(`${directory}/`);
};
const stepsOf = (workflows, file, job) => workflows[file]?.jobs?.[job]?.steps ?? [];
const globMatches = (pattern, name) =>
  new RegExp(`^${pattern.split("*").map((p) => p.replace(/[.+?^${}()|[\]\\]/gu, "\\$&")).join(".*")}$`, "u").test(name);

// Every way a budget over a workload of its own can stop measuring it: the
// workload gone, run for an old result, no longer run first, or run before (or
// without) the CLI it drives.
function workloadFailures(entry, target, projects, job) {
  const failures = [];
  const { target: workload, installs, required } = entry.workload;
  const steps = job?.steps ?? [];
  const [project, name] = workload.split(":");
  const measure = projects[project]?.[name];
  if (!measure) failures.push(`${workload}, the workload ${entry.target} reads, is not an Nx target`);
  else if (measure.cache !== false) failures.push(`${workload} may be replayed from cache; it needs cache: false`);
  const needs = (target.dependsOn ?? []).map((d) => (typeof d === "string" && !d.includes(":") ? `${project}:${d}` : d));
  if (!needs.includes(workload)) failures.push(`${entry.target} no longer runs ${workload} first: its dependsOn does not name it`);
  const install = steps.findIndex(
    (s) => s.run?.includes(`${installs}@`) && /\bnpm install -g\b/u.test(s.run) && s.if === "matrix.os == 'ubuntu-latest'",
  );
  if (install < 0) failures.push(`${entry.workflow}/${entry.job} no longer installs ${installs} on ubuntu-latest, which ${workload} drives`);
  for (const run of entry.steps) {
    const index = steps.findIndex((s) => s.run?.trim() === run);
    if (index < 0) continue;
    if (index < install) failures.push(`${run} runs before ${installs} is installed, which ${workload} drives`);
    if (String(steps[index].env?.[required] ?? job.env?.[required]) !== "1") failures.push(`${run} does not set ${required}=1, so a missing ${installs} would pass unmeasured`);
  }
  return failures;
}

// Every way the saving side can drift from the list: one message per drift.
export function savingFailures({ list = budgetResults, budgetFiles, projects, targetDefaults, justfile, workflows }) {
  const failures = [];
  for (const file of Object.keys(budgetFiles))
    if (!list[file]) failures.push(`budgets file ${file} is not in the budget results list`);
  for (const [file, entry] of Object.entries(list)) {
    const ids = budgetFiles[file];
    if (!ids) {
      failures.push(`the budget results list names ${file}, which is not a budgets file here`);
      continue;
    }
    for (const id of ids)
      if (!entry.budgets.includes(id)) failures.push(`budget ${id} (${file}) is not in the budget results list`);
    for (const id of entry.budgets)
      if (!ids.includes(id)) failures.push(`the budget results list names ${id}, which ${file} does not hold`);
    if (entry.unmeasured !== undefined) {
      if (!entry.unmeasured.trim()) failures.push(`${file} is listed as not measured without a reason`);
      continue;
    }
    const [project, targetName] = entry.target.split(":");
    const target = projects[project]?.[targetName];
    if (!target) {
      failures.push(`${entry.target}, which measures ${file}, is not an Nx target`);
      continue;
    }
    const command = commandsOf(target).find((c) => measures(c) && c.includes(file));
    if (!command) failures.push(`${entry.target} no longer runs onebudgetspec check over ${file}`);
    else if (savedReport(command) !== entry.report)
      failures.push(`${entry.target} no longer saves its report: its check needs --save-results ${entry.report}`);
    if (entry.workload) failures.push(...workloadFailures(entry, target, projects, workflows[entry.workflow]?.jobs?.[entry.job]));
    const cached = target.cache ?? targetDefaults[targetName]?.cache ?? false;
    if (cached && !(target.outputs ?? []).includes(`{workspaceRoot}/${entry.report}`))
      failures.push(`${entry.target} is cached but its outputs do not name {workspaceRoot}/${entry.report}, so a cached run would not restore its report`);
    const steps = stepsOf(workflows, entry.workflow, entry.job);
    let last = -1;
    for (const run of entry.steps) {
      const index = steps.findIndex((s) => s.run?.trim() === run);
      if (index < 0) failures.push(`${entry.workflow}/${entry.job} has no step running ${run}, which measures ${file}`);
      last = Math.max(last, index);
      const name = run.match(/^just (\S+)$/u)?.[1];
      const targets = [...recipe(justfile, name ?? "").matchAll(/ -t (\S+)/gu)].flatMap((m) => m[1].split(","));
      if (!name || !targets.includes(targetName))
        failures.push(`${run} does not run the ${targetName} target that measures ${file}`);
    }
    const uploads = steps
      .map((step, index) => ({ step, index }))
      .filter(({ step }) => step.uses?.startsWith("actions/upload-artifact@") && step.with?.name === artifactName(entry.job));
    if (!uploads.length) {
      failures.push(`${entry.workflow}/${entry.job} uploads no ${artifactName(entry.job)} artifact holding ${entry.report}`);
      continue;
    }
    for (const { step, index } of uploads) {
      if (index < last) failures.push(`${entry.workflow}/${entry.job} uploads ${artifactName(entry.job)} before the step measuring ${file}`);
      if (typeof step.with.path !== "string" || !covers(step.with.path, entry.report))
        failures.push(`${entry.workflow}/${entry.job}'s ${artifactName(entry.job)} upload does not hold ${entry.report}`);
      if (!/\balways\(\)/u.test(step.if ?? ""))
        failures.push(`${entry.workflow}/${entry.job}'s ${artifactName(entry.job)} upload is skipped after a failure; its if needs always()`);
    }
  }
  const listedTargets = new Set(Object.values(list).map((e) => e.target).filter(Boolean));
  for (const [project, targets] of Object.entries(projects))
    for (const [name, target] of Object.entries(targets))
      for (const command of commandsOf(target).filter(measures))
        if (!listedTargets.has(`${project}:${name}`))
          failures.push(`${project}:${name} runs ${command}, which the budget results list does not name`);
        else if (!savedReport(command)?.startsWith("budget-reports/"))
          failures.push(`${project}:${name} runs ${command}, which saves no report under budget-reports/`);
  for (const line of justfile.split("\n").filter(measures))
    if (!savedReport(line)?.startsWith("budget-reports/"))
      failures.push(`the justfile runs ${line.trim()}, which saves no report under budget-reports/`);
  const listedSteps = new Set(
    Object.values(list).flatMap((e) => (e.steps ?? []).map((run) => `${e.workflow}/${e.job}/${run}`)),
  );
  for (const [file, workflow] of Object.entries(workflows))
    for (const [job, spec] of Object.entries(workflow.jobs))
      for (const step of spec.steps ?? [])
        if (/^just budgets(-offline)?\b/mu.test(step.run ?? "") && !listedSteps.has(`${file}/${job}/${step.run.trim()}`))
          failures.push(`${file}/${job} runs ${step.run.trim()}, which the budget results list does not name`);
  return failures;
}

// Every way the collecting side can drift: what runs budget-results, when, with
// what, and whether anything waits for it.
export function collectingFailures({ list = budgetResults, workflows, pushWorkflow = "budget-history.yml" }) {
  const failures = [];
  const artifacts = [...new Set(Object.values(list).filter((e) => e.job).map((e) => artifactName(e.job)))];
  const uploaders = [...new Set(Object.values(list).filter((e) => e.job).map((e) => `${e.workflow}/${e.job}`))];
  const pullRequestWorkflows = [...new Set(Object.values(list).filter((e) => e.workflow).map((e) => e.workflow))];
  const checkJob = (file, job, spec) => {
    const where = `${file}/${job}`;
    if (spec["runs-on"] !== "ubuntu-latest") failures.push(`${where} must run on ubuntu-latest`);
    const permissions = spec.permissions ?? {};
    if (JSON.stringify(Object.entries(permissions).sort()) !== JSON.stringify(Object.entries(collectPermissions).sort()))
      failures.push(`${where} must hold exactly ${JSON.stringify(collectPermissions)}, not ${JSON.stringify(permissions)}`);
    const steps = spec.steps ?? [];
    if (steps.some((s) => s.run !== undefined)) failures.push(`${where} must run no command of its own, budget commands included`);
    const action = steps.find((s) => s.uses?.startsWith("nickderobertis/onebudgetspec-github-action@"));
    if (!action) {
      failures.push(`${where} does not run ${collector}`);
      return;
    }
    if (action.uses !== collector) failures.push(`${where} runs ${action.uses}, not ${collector}`);
    if (String(action.with?.["collect-only"]) !== "true") failures.push(`${where} must be collect-only`);
    const pattern = action.with?.["saved-results-artifacts"];
    for (const name of artifacts)
      if (typeof pattern !== "string" || !globMatches(pattern, name))
        failures.push(`${where} does not read the ${name} upload`);
    const group = spec.concurrency?.group;
    if (spec.concurrency?.["cancel-in-progress"] !== false)
      failures.push(`${where} must set concurrency cancel-in-progress: false`);
    return group;
  };
  const sha = (n) => String(n).repeat(40);
  const groupFor = (group, n, pr) =>
    render(group, {
      github: {
        sha: sha(n),
        event_name: pr ? "pull_request" : "push",
        event: { pull_request: pr ? { number: pr } : undefined },
      },
    });
  for (const file of pullRequestWorkflows) {
    const spec = workflows[file]?.jobs?.[collectJob];
    if (!spec) {
      failures.push(`${file} has no ${collectJob} job`);
      continue;
    }
    const where = `${file}/${collectJob}`;
    const needs = typeof spec.needs === "string" ? [spec.needs] : spec.needs ?? [];
    for (const uploader of uploaders.filter((u) => u.startsWith(`${file}/`)))
      if (!needs.includes(uploader.slice(file.length + 1))) failures.push(`${where} does not run after ${uploader}`);
    const group = checkJob(file, collectJob, spec);
    if (group !== undefined && groupFor(group, 1, 7) === groupFor(group, 1, 8))
      failures.push(`${where}'s concurrency group is shared by two pull requests`);
    const pullRequest = { event: "pull_request", action: "synchronize", branch: "main", paths: ["src/main.rs"], macosRequired: false, releaseOnly: false };
    for (const result of ["success", "failure", "cancelled", "skipped"]) {
      const outcomes = Object.fromEntries(needs.map((n) => [n, { result }]));
      let rows = [];
      try {
        rows = resolveJobs(file, { ...pullRequest, outcomes }, workflows);
      } catch (error) {
        failures.push(`${where} cannot be resolved: ${error.message}`);
      }
      if (!rows.some((r) => r.job === collectJob)) failures.push(`${where} does not run when ${needs.join(", ")} ended ${result}`);
    }
  }
  const push = workflows[pushWorkflow];
  if (!push) failures.push(`${pushWorkflow}, which collects on every push to main, is missing`);
  else {
    const events = typeof push.on === "object" && !Array.isArray(push.on) ? push.on : {};
    if (JSON.stringify(Object.keys(events)) !== '["push"]' || JSON.stringify(events.push?.branches) !== '["main"]')
      failures.push(`${pushWorkflow} must run on push to main alone`);
    if (JSON.stringify(Object.keys(push.jobs)) !== JSON.stringify([collectJob]))
      failures.push(`${pushWorkflow} must hold the ${collectJob} job alone`);
    const spec = push.jobs[collectJob];
    if (spec) {
      if (spec.needs !== undefined || spec.if !== undefined) failures.push(`${pushWorkflow}/${collectJob} must need no other job and run on every push`);
      const jobGroup = checkJob(pushWorkflow, collectJob, spec);
      for (const [level, group, cancel] of [
        ["workflow", push.concurrency?.group, push.concurrency?.["cancel-in-progress"]],
        ["job", jobGroup, false],
      ]) {
        if (typeof group !== "string" || groupFor(group, 1) === groupFor(group, 2))
          failures.push(`${pushWorkflow}'s ${level} concurrency group is shared by two pushes, so one can cancel or replace the other`);
        if (cancel !== false) failures.push(`${pushWorkflow}'s ${level} concurrency must set cancel-in-progress: false`);
      }
    }
  }
  for (const [file, workflow] of Object.entries(workflows))
    for (const [job, spec] of Object.entries(workflow.jobs)) {
      const needs = typeof spec.needs === "string" ? [spec.needs] : spec.needs ?? [];
      if (needs.includes(collectJob)) failures.push(`${file}/${job} waits for ${collectJob}, which must gate nothing`);
    }
  if (requiredChecks.includes(collectJob)) failures.push(`${collectJob} is a required check`);
  return failures;
}
