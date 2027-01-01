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
- **No model may be paid for and no login used**: a Codex that comes to need
  either is a question for the budget's owner, not a reason to add a credential.
