# AGENTS (codex-thread-open)

Subtree rules for the workload behind `codex-large-thread-open-seconds`: how
long a dispatched Codex turn waits for the thread it resumes.

- **The figure is the run's own.** Each measured turn is a resumed `oneharness
  run --control` on the shared app-server, and its time is the `startup` its
  history record carries. A time taken any other way (`PooledSession`, a
  hand-written client) says nothing about a dispatched turn.
- **The state is the cause, not the bulk.** What made an open slow is the number
  of compactions behind a thread, each of them a fork, times the records they
  hold; the thread's own size, other threads' rows and the database's size do
  not move it. A change to the lineage must still fail the limit with
  `excludeTurns` left out of `thread/resume` (`domain::dialogue::without_turns`).
- **A run that says nothing about the budget is an error, never a figure**:
  `thread_open_record.py` refuses it, for the writer and the reader alike.
- **`measure` needs the pinned Codex** (`.harness-cli-versions`) on Linux, as
  `codex` or `OH_THREAD_OPEN_CODEX`. Elsewhere it says nothing was measured;
  `OH_THREAD_OPEN_REQUIRED=1`, which ci.yml sets, makes that a failure.
- No model is paid for and no login is used: the home's only provider is the
  stand-in in `thread_open_codex.py`.
