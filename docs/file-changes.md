# File changes of a turn

While an agent works, oneharness notices every change to the files under the
turn's working directory, however it was made (an edit tool, a shell command, a
script, a formatter), and records it as an event of the turn. It does this for
every harness, wherever run history is recorded.

It compares git snapshots of the directory: one as the turn starts, one each
time a tool call ends, one as the turn ends. The snapshots run beside the turn,
so the agent waits only for the last one, and use an index and an object
directory of their own: your index, commits, stashes and files are never
touched, and no git hook or content filter runs, whichever git configuration
names it.

## The event

An ordinary event of the turn, whose `kind` is `files_changed`. It has one
number (`index`), the same in the live stream, in the history and in the final
report. `oneharness_core::domain::file_changes` declares its shape; Rust
consumers import the types from there.

- `started_at`, `finished_at`: the window in which the change was seen, from the
  start of one snapshot to the end of the next. Neighbouring windows overlap.
- `input`: the summary, small whatever changed.
- `output`: one unified diff in git's format, of the files whose content was
  kept, or `null` when none was.

| `input` field | meaning |
| --- | --- |
| `files` | at most 200 of the changed files |
| `files_total` | how many changed, listed or not |
| `added`, `removed` | lines, over every changed file, listed or not |
| `tool_call_ids` | every call that was open at some moment of the window: often several, sometimes none, never a claim about which one made the change |
| `unavailable` | `null`, or why the changes could not be read; `files` is then empty |

| `files[]` field | meaning |
| --- | --- |
| `path` | relative to the turn's working directory |
| `old_path` | the path a renamed file had before, else `null` |
| `status` | `added`, `modified`, `deleted` or `renamed` |
| `added`, `removed` | the file's lines, `null` for a binary file |
| `omitted` | `null`, or why the file's content is not in the diff |

| `omitted` | the content was left out because |
| --- | --- |
| `binary` | the file is binary |
| `too_large` | the event's diff was full of smaller files' content, or the file's was too large by itself |
| `session_limit` | the history session already holds all the diff it may |

| `unavailable` | the changes could not be read because |
| --- | --- |
| `not_a_repository` | the directory is outside git and larger than the ones covered there |
| `too_slow` | a snapshot took more than 10 seconds; no later change of the turn is recorded |
| `failed` | git could not take or compare the snapshots; the next window starts afresh, unless its first snapshot fails too, as it does where a content filter or hook cannot be turned off: then no later change of the turn is recorded |

A later release may add a word to `status`, `omitted` or `unavailable`: show a
word you do not know as text.

A run that does not stream, and a turn driven over HTTP, do not show when their
calls began and ended. Such a turn has one event for all it changed, with no
`tool_call_ids`.

Outside git, a directory of at most 1,000 files and 10 MB is covered the same
way, through a private repository in temporary storage.

## What it cannot tell

**A change by another process is recorded too.** Anything else that writes in
the working directory during the turn (a second agent, an editor, a watcher)
cannot be told apart from the agent.

Not recorded:

- files git ignores, and files outside the working directory;
- a change undone before the next snapshot;
- a change made before the first snapshot has read the file, or by a background
  process after the turn has ended;
- edits inside a submodule or a nested repository. A commit inside a submodule
  shows as a one-line change of its id;
- a commit, checkout or stash that leaves the files as they were: it changes no
  file.

A changed Git LFS file may show as its pointer replaced by its content, because
content filters do not run.

## What is kept, and for how long

**The history holds file content.** The diffs are part of the session's history
file and last as long as it does: until someone deletes it
(`oneharness history clear`). oneharness never deletes history by itself.

- One event carries at most 256 KiB of diff, filled from the smallest file's
  diff up, so a large file loses only its own content.
- One history session carries at most 16 MiB of diff over all its events.
- File lists and line counts are kept in every case and do not count toward
  either limit, and nothing bounds all sessions together.
- Binary content is never kept.

**Credentials.** Before an event is written anywhere or handed to a caller, its
diff and file names pass through `onemessagebus::Redactor`, holding the values
of the credential-named variables of oneharness's own environment and of the one
it gives the agent. It masks those values, and what it recognises as a
credential by its shape or by the name it is assigned to. A secret it cannot
recognise, such as one read from an ignored file under an ordinary name, is
stored as it is. This covers file changes only, no other event.

**Temporary files.** Snapshots live in a directory of the host's temporary
directory that only you can read, removed when the turn ends. One left by a
killed run is removed by the next run that records changes; one whose run still
works never is.

**Sealed runs.** Snapshots stay in the run's live area and are gone before it is
archived. The whole event goes only into the domain's encrypted store; everyone
outside gets its kind and size.

## Turning it off

```toml
history_file_changes = false
```

The key defaults to `true`, layers like `history` does, and has
`ONEHARNESS_HISTORY_FILE_CHANGES` as its environment form. There is no flag.
Without run history nothing is recorded, and no snapshot is taken.

Recording never fails a turn or changes its result.
