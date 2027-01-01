/* Generated from oneharness-core. Do not edit. */

/**
 * One entry of `history show`'s answer: a finished run's record, or a run still
 * in flight.
 */
export type HistoryShowEntry =
  | ((
      | {
          error?: null | undefined;
          [k: string]: unknown;
        }
      | ({
          error: string;
          schema_version:
            | "1.3"
            | "1.4"
            | "1.5"
            | "1.6"
            | "1.7"
            | "1.8"
            | "1.9"
            | "1.10"
            | "1.11"
            | "1.12"
            | "1.13"
            | "1.14"
            | "1.15"
            | "1.16";
          [k: string]: unknown;
        } & (
          | {
              status?: "nonzero" | "timeout" | "cancelled" | "spawn-error" | "skipped" | undefined;
              [k: string]: unknown;
            }
          | {
              failure_kind: "tool_deferred";
              [k: string]: unknown;
            }
        ))
    ) &
      (
        | {
            work?: null | undefined;
            [k: string]: unknown;
          }
        | {
            schema_version: "1.7" | "1.8" | "1.9" | "1.10" | "1.11" | "1.12" | "1.13" | "1.14" | "1.15" | "1.16";
            status?: "nonzero" | "timeout" | "cancelled" | undefined;
            work: "done" | "none";
            [k: string]: unknown;
          }
      ) &
      (
        | {
            observed_model?: null | undefined;
            [k: string]: unknown;
          }
        | {
            observed_model: string;
            schema_version: "1.8" | "1.9" | "1.10" | "1.11" | "1.12" | "1.13" | "1.14" | "1.15" | "1.16";
            [k: string]: unknown;
          }
      ) &
      (
        | {
            startup?: null | undefined;
            [k: string]: unknown;
          }
        | {
            schema_version: "1.16";
            startup: {
              [k: string]: unknown;
            };
            [k: string]: unknown;
          }
      ) &
      (
        | {
            skills?: never | undefined;
            [k: string]: unknown;
          }
        | {
            schema_version: "1.13" | "1.14" | "1.15" | "1.16";
            skills: {
              [k: string]: unknown;
            }[];
            [k: string]: unknown;
          }
      ) &
      (
        | {
            status?: "ok" | "nonzero" | "timeout" | "spawn-error" | "skipped" | "planned" | undefined;
            [k: string]: unknown;
          }
        | {
            schema_version:
              | "1.4"
              | "1.5"
              | "1.6"
              | "1.7"
              | "1.8"
              | "1.9"
              | "1.10"
              | "1.11"
              | "1.12"
              | "1.13"
              | "1.14"
              | "1.15"
              | "1.16";
            [k: string]: unknown;
          }
      ) &
      (
        | {
            failure_kind?: null | "auth" | "rate_limit" | "model_not_found" | "quota" | "tool_deferred" | undefined;
            schema_version: "1.0" | "1.1" | "1.2" | "1.3" | "1.4";
            [k: string]: unknown;
          }
        | {
            failure_kind?:
              null | "auth" | "rate_limit" | "model_not_found" | "quota" | "session_not_found" | "tool_deferred" | undefined;
            schema_version: "1.5";
            [k: string]: unknown;
          }
        | {
            failure_kind?:
              | null
              | "auth"
              | "rate_limit"
              | "model_not_found"
              | "quota"
              | "session_not_found"
              | "tool_deferred"
              | "untrusted_directory"
              | "input_too_large" | undefined;
            schema_version: "1.6" | "1.7";
            [k: string]: unknown;
          }
        | {
            failure_kind?:
              | null
              | "auth"
              | "rate_limit"
              | "model_not_found"
              | "quota"
              | "session_not_found"
              | "tool_deferred"
              | "untrusted_directory"
              | "input_too_large"
              | "model_mismatch" | undefined;
            schema_version: "1.8";
            [k: string]: unknown;
          }
        | {
            failure_kind?:
              | null
              | "auth"
              | "rate_limit"
              | "model_not_found"
              | "quota"
              | "session_not_found"
              | "tool_deferred"
              | "untrusted_directory"
              | "input_too_large"
              | "model_mismatch"
              | "server_overloaded" | undefined;
            schema_version: "1.9";
            [k: string]: unknown;
          }
        | {
            failure_kind?:
              | null
              | "auth"
              | "rate_limit"
              | "model_not_found"
              | "quota"
              | "session_not_found"
              | "tool_deferred"
              | "untrusted_directory"
              | "input_too_large"
              | "model_mismatch"
              | "server_overloaded"
              | "app_server_lost" | undefined;
            schema_version: "1.10" | "1.11";
            [k: string]: unknown;
          }
        | {
            failure_kind?:
              | null
              | "auth"
              | "rate_limit"
              | "model_not_found"
              | "quota"
              | "session_not_found"
              | "tool_deferred"
              | "untrusted_directory"
              | "input_too_large"
              | "model_mismatch"
              | "server_overloaded"
              | "app_server_lost"
              | "unsupported_input" | undefined;
            schema_version: "1.12" | "1.13";
            [k: string]: unknown;
          }
        | {
            failure_kind?:
              | null
              | "billing"
              | "auth"
              | "rate_limit"
              | "model_not_found"
              | "quota"
              | "session_not_found"
              | "tool_deferred"
              | "untrusted_directory"
              | "input_too_large"
              | "model_mismatch"
              | "server_overloaded"
              | "app_server_lost"
              | "unsupported_input" | undefined;
            schema_version: "1.14";
            [k: string]: unknown;
          }
        | {
            failure_kind?:
              | null
              | "billing"
              | "sandbox"
              | "auth"
              | "rate_limit"
              | "model_not_found"
              | "quota"
              | "session_not_found"
              | "tool_deferred"
              | "untrusted_directory"
              | "input_too_large"
              | "model_mismatch"
              | "server_overloaded"
              | "app_server_lost"
              | "unsupported_input" | undefined;
            schema_version: "1.15" | "1.16";
            [k: string]: unknown;
          }
      ) &
      (
        | (({
            domain?: string | null | undefined;
            duration_ms: number;
            /**
             * Best-effort normalized failure text for a run that did not succeed: the
             * harness's own diagnostic as oneharness captured it on stderr, or
             * oneharness's own message when it generated one (a spawn failure, a
             * timeout, a binary that is not installed). This is the *only* place a
             * record quotes the process's own bytes, and it is deliberately narrow —
             * trimmed, bounded to [`ERROR_MAX`] characters, and written only for a run
             * that failed. `failure_kind` says what class of failure it was; this says
             * what the harness actually reported, which is what an operator reads when
             * the class is unclassified. Never derived from stdout, so it can never
             * stand in for provider output the run did not produce. Omitted on the wire
             * when absent, and gated to [`FIRST_ERROR_SCHEMA_VERSION`].
             */
            error?: string | null | undefined;
            /**
             * Best-effort normalized tool-call events; `null` when the harness exposes
             * no machine-readable trace.
             */
            events:
              | (
                  | (ActionEvent &
                      (
                        | {
                            tool_call_id: string;
                            [k: string]: unknown;
                          }
                        | {
                            chars: number;
                            [k: string]: unknown;
                          }
                      ))
                  | (ActionEvent & {
                      kind?: "tool_result" | undefined;
                      [k: string]: unknown;
                    })
                  | (ActionEvent & {
                      kind?: "message" | "reasoning" | "files_changed" | undefined;
                      [k: string]: unknown;
                    })
                )[]
              | null;
            exit_code: number | null;
            /**
             * Best-effort classified failure reason (see [`FailureKind`]); `null` when
             * unclassified.
             */
            failure_kind: FailureKind | null;
            finished_at: string | null;
            /**
             * Canonical harness id (e.g. `claude-code`).
             */
            harness: string;
            harness_id: string;
            /**
             * Globally unique, time-ordered record id. This is also the cursor accepted
             * by `history watch --after` and the exact id accepted by history lookup.
             */
            history_id: string;
            labels?: HistoryLabels | undefined;
            /**
             * The model this run **requested** — the value oneharness put on the
             * harness's model flag or protocol frame — if any. Copied from
             * [`RunResult::model`], so it keeps meaning the requested model even where
             * `observed_model` below is present.
             */
            model: string | null;
            model_ms: number;
            /**
             * The human-meaningful session name (see [`session_name`]); repeated on
             * every record so a reader can resolve a session by name from any line.
             */
            name: string;
            /**
             * The model the harness **itself** reported the conversation would run
             * under, read off its own protocol before any token was spent — for codex
             * over `app-server`, `result.model` of the `thread/start` /
             * `thread/resume` response. Copied from [`RunResult::observed_model`]:
             * never inferred and never copied from `model`, and omitted on the wire on
             * every path that reports none.
             *
             * On a completed app-server turn the two agree, because a turn whose
             * reported model differed from the requested one was refused before it
             * ran (`model_mismatch`) — so a completed record's `model` is what codex
             * ran, and the record can no longer say one model while another was
             * billed. They differ only on such a refused record, and where no model
             * was requested at all. Gated to [`FIRST_MODEL_OBSERVATION_SCHEMA_VERSION`].
             */
            observed_model?: string | null | undefined;
            observed_tool_ms?: never | undefined;
            /**
             * The normalized approval mode requested for the run.
             */
            permission_mode: "read-only" | "plan" | "default" | "edit" | "auto" | "bypass";
            /**
             * The project directory the run operated in (the real path, not the
             * on-disk slug), so the list view can show where a session ran.
             */
            project: string;
            /**
             * The prompt this harness run received (its own, on a batch run; else the
             * run's single prompt).
             */
            prompt: string;
            schema_version:
              | "1.2"
              | "1.3"
              | "1.4"
              | "1.5"
              | "1.6"
              | "1.7"
              | "1.8"
              | "1.9"
              | "1.10"
              | "1.11"
              | "1.12"
              | "1.13"
              | "1.14"
              | "1.15"
              | "1.16";
            /**
             * The oneharness session id this run belongs to (the history file's stem).
             */
            session: string;
            /**
             * The harness's own continuation id, when it exposed one; `null` otherwise.
             */
            session_id: string | null;
            /**
             * The required skills this run delivered, one record per skill in the
             * order the run named them: which `SKILL.md` and through which channel.
             * Copied from [`RunResult::skills`]; omitted on the wire when empty.
             * Gated to [`FIRST_REQUIRED_SKILLS_SCHEMA_VERSION`].
             */
            skills?: SkillDelivery[] | undefined;
            started_at: string;
            /**
             * How the turn started: when its app-server was ready, when its thread was
             * asked for and opened, and when Codex began it. Copied from
             * [`RunResult::startup`]; omitted on the wire for a run with no such
             * steps. Gated to [`FIRST_STARTUP_SCHEMA_VERSION`].
             */
            startup?: TurnStartup | null | undefined;
            status: Status;
            /**
             * Best-effort final assistant text; `null` when extraction was impossible.
             */
            text: string | null;
            text_chars?: number | null | undefined;
            /**
             * How `text` was extracted; `null` when absent.
             */
            text_source: string | null;
            time_to_first_token_ms?: number | null | undefined;
            /**
             * RFC3339 UTC instant the record was written (append time).
             */
            timestamp: string;
            tool_ms: number;
            usage: Usage;
            variant?: string | null | undefined;
            /**
             * What a run that failed with **nothing to classify** has to show for
             * itself: [`RunWork::Done`] where the harness recorded a tool call or billed
             * usage, [`RunWork::None`] where nothing says it got that far. Copied from
             * [`RunResult::work`] — one value with one source, like every signal here —
             * and omitted on the wire on every other run, since a success raises the
             * question and a classified failure has already answered it.
             *
             * This is the field that tells apart, for a reader of the record, the two
             * things an unexplained failure can be: a candidate that never got started,
             * and one that ran the task and lost. Without it both are a `nonzero` line with a
             * null `failure_kind` and empty accounting, and a chain that stopped at the
             * first reads exactly like a chain that stopped at the second. Gated to
             * [`FIRST_WORK_EVIDENCE_SCHEMA_VERSION`].
             */
            work?: RunWork | null | undefined;
            [k: string]: unknown;
          } & (
            | {
                schema_version?: "1.14" | "1.15" | "1.16" | undefined;
                [k: string]: unknown;
              }
            | {
                domain?: null | undefined;
                event?: {
                  category?: null | undefined;
                  chars?: null | undefined;
                  [k: string]: unknown;
                } | undefined;
                events?:
                  | {
                      category?: null | undefined;
                      chars?: null | undefined;
                      [k: string]: unknown;
                    }[]
                  | null | undefined;
                text_chars?: null | undefined;
                [k: string]: unknown;
              }
          )) &
            (
              | {
                  domain: string;
                  [k: string]: unknown;
                }
              | {
                  events?:
                    | (
                        | {
                            kind?: "message" | "reasoning" | "tool_result" | "files_changed" | undefined;
                            [k: string]: unknown;
                          }
                        | {
                            tool_call_id: string;
                            [k: string]: unknown;
                          }
                      )[]
                    | null | undefined;
                  [k: string]: unknown;
                }
            ))
        | ({
            domain?: string | null | undefined;
            duration_ms: number;
            /**
             * Best-effort normalized failure text for a run that did not succeed: the
             * harness's own diagnostic as oneharness captured it on stderr, or
             * oneharness's own message when it generated one (a spawn failure, a
             * timeout, a binary that is not installed). This is the *only* place a
             * record quotes the process's own bytes, and it is deliberately narrow —
             * trimmed, bounded to [`ERROR_MAX`] characters, and written only for a run
             * that failed. `failure_kind` says what class of failure it was; this says
             * what the harness actually reported, which is what an operator reads when
             * the class is unclassified. Never derived from stdout, so it can never
             * stand in for provider output the run did not produce. Omitted on the wire
             * when absent, and gated to [`FIRST_ERROR_SCHEMA_VERSION`].
             */
            error?: string | null | undefined;
            /**
             * Best-effort normalized tool-call events; `null` when the harness exposes
             * no machine-readable trace.
             */
            events:
              | ((
                  | (ActionEvent & {
                      duration_ms: number;
                      finished_at: string;
                      kind: "tool_call";
                      started_at: string;
                      status: "completed";
                      tool_call_id: string;
                      [k: string]: unknown;
                    })
                  | (ActionEvent & {
                      duration_ms: number;
                      finished_at: string;
                      kind: "tool_call";
                      started_at: string;
                      status: "failed";
                      tool_call_id: string;
                      [k: string]: unknown;
                    })
                  | (ActionEvent & {
                      kind: "tool_call";
                      started_at: string;
                      status: "timeout";
                      tool_call_id: string;
                      [k: string]: unknown;
                    })
                  | (ActionEvent & {
                      kind: "tool_call";
                      started_at: string;
                      status: "interrupted";
                      tool_call_id: string;
                      [k: string]: unknown;
                    })
                  | (ActionEvent & {
                      kind?: "tool_result" | undefined;
                      [k: string]: unknown;
                    })
                  | (ActionEvent & {
                      kind?: "message" | "reasoning" | "files_changed" | undefined;
                      [k: string]: unknown;
                    })
                ) & {
                  timing_source?: never | undefined;
                  [k: string]: unknown;
                })[]
              | null;
            exit_code: number | null;
            /**
             * Best-effort classified failure reason (see [`FailureKind`]); `null` when
             * unclassified.
             */
            failure_kind: FailureKind | null;
            finished_at: string | null;
            /**
             * Canonical harness id (e.g. `claude-code`).
             */
            harness: string;
            harness_id?: string | undefined;
            /**
             * Globally unique, time-ordered record id. This is also the cursor accepted
             * by `history watch --after` and the exact id accepted by history lookup.
             */
            history_id: string;
            labels?: HistoryLabels1 | undefined;
            /**
             * The model this run **requested** — the value oneharness put on the
             * harness's model flag or protocol frame — if any. Copied from
             * [`RunResult::model`], so it keeps meaning the requested model even where
             * `observed_model` below is present.
             */
            model: string | null;
            model_ms: number;
            /**
             * The human-meaningful session name (see [`session_name`]); repeated on
             * every record so a reader can resolve a session by name from any line.
             */
            name: string;
            /**
             * The model the harness **itself** reported the conversation would run
             * under, read off its own protocol before any token was spent — for codex
             * over `app-server`, `result.model` of the `thread/start` /
             * `thread/resume` response. Copied from [`RunResult::observed_model`]:
             * never inferred and never copied from `model`, and omitted on the wire on
             * every path that reports none.
             *
             * On a completed app-server turn the two agree, because a turn whose
             * reported model differed from the requested one was refused before it
             * ran (`model_mismatch`) — so a completed record's `model` is what codex
             * ran, and the record can no longer say one model while another was
             * billed. They differ only on such a refused record, and where no model
             * was requested at all. Gated to [`FIRST_MODEL_OBSERVATION_SCHEMA_VERSION`].
             */
            observed_model?: string | null | undefined;
            observed_tool_ms?: never | undefined;
            /**
             * The normalized approval mode requested for the run.
             */
            permission_mode: "read-only" | "plan" | "default" | "edit" | "auto" | "bypass";
            /**
             * The project directory the run operated in (the real path, not the
             * on-disk slug), so the list view can show where a session ran.
             */
            project: string;
            /**
             * The prompt this harness run received (its own, on a batch run; else the
             * run's single prompt).
             */
            prompt: string;
            schema_version: "1.0" | "1.1";
            /**
             * The oneharness session id this run belongs to (the history file's stem).
             */
            session: string;
            /**
             * The harness's own continuation id, when it exposed one; `null` otherwise.
             */
            session_id: string | null;
            /**
             * The required skills this run delivered, one record per skill in the
             * order the run named them: which `SKILL.md` and through which channel.
             * Copied from [`RunResult::skills`]; omitted on the wire when empty.
             * Gated to [`FIRST_REQUIRED_SKILLS_SCHEMA_VERSION`].
             */
            skills?: SkillDelivery[] | undefined;
            started_at: string;
            /**
             * How the turn started: when its app-server was ready, when its thread was
             * asked for and opened, and when Codex began it. Copied from
             * [`RunResult::startup`]; omitted on the wire for a run with no such
             * steps. Gated to [`FIRST_STARTUP_SCHEMA_VERSION`].
             */
            startup?: TurnStartup | null | undefined;
            status: Status;
            /**
             * Best-effort final assistant text; `null` when extraction was impossible.
             */
            text: string | null;
            text_chars?: number | null | undefined;
            /**
             * How `text` was extracted; `null` when absent.
             */
            text_source: string | null;
            time_to_first_token_ms?: number | null | undefined;
            /**
             * RFC3339 UTC instant the record was written (append time).
             */
            timestamp: string;
            tool_ms: number;
            usage: Usage1;
            variant?: string | null | undefined;
            /**
             * What a run that failed with **nothing to classify** has to show for
             * itself: [`RunWork::Done`] where the harness recorded a tool call or billed
             * usage, [`RunWork::None`] where nothing says it got that far. Copied from
             * [`RunResult::work`] — one value with one source, like every signal here —
             * and omitted on the wire on every other run, since a success raises the
             * question and a classified failure has already answered it.
             *
             * This is the field that tells apart, for a reader of the record, the two
             * things an unexplained failure can be: a candidate that never got started,
             * and one that ran the task and lost. Without it both are a `nonzero` line with a
             * null `failure_kind` and empty accounting, and a chain that stopped at the
             * first reads exactly like a chain that stopped at the second. Gated to
             * [`FIRST_WORK_EVIDENCE_SCHEMA_VERSION`].
             */
            work?: RunWork | null | undefined;
            [k: string]: unknown;
          } & (
            | {
                schema_version?: "1.14" | "1.15" | "1.16" | undefined;
                [k: string]: unknown;
              }
            | {
                domain?: null | undefined;
                event?: {
                  category?: null | undefined;
                  chars?: null | undefined;
                  [k: string]: unknown;
                } | undefined;
                events?:
                  | {
                      category?: null | undefined;
                      chars?: null | undefined;
                      [k: string]: unknown;
                    }[]
                  | null | undefined;
                text_chars?: null | undefined;
                [k: string]: unknown;
              }
          ))
        | ({
            domain?: string | null | undefined;
            duration_ms: number | null;
            /**
             * Best-effort normalized failure text for a run that did not succeed: the
             * harness's own diagnostic as oneharness captured it on stderr, or
             * oneharness's own message when it generated one (a spawn failure, a
             * timeout, a binary that is not installed). This is the *only* place a
             * record quotes the process's own bytes, and it is deliberately narrow —
             * trimmed, bounded to [`ERROR_MAX`] characters, and written only for a run
             * that failed. `failure_kind` says what class of failure it was; this says
             * what the harness actually reported, which is what an operator reads when
             * the class is unclassified. Never derived from stdout, so it can never
             * stand in for provider output the run did not produce. Omitted on the wire
             * when absent, and gated to [`FIRST_ERROR_SCHEMA_VERSION`].
             */
            error?: string | null | undefined;
            /**
             * Best-effort normalized tool-call events; `null` when the harness exposes
             * no machine-readable trace.
             */
            events:
              | (
                  | {
                      kind?: "files_changed" | undefined;
                      [k: string]: unknown;
                    }
                  | {
                      finished_at?: null | undefined;
                      started_at?: null | undefined;
                      [k: string]: unknown;
                    }
                )[]
              | null;
            exit_code: number | null;
            /**
             * Best-effort classified failure reason (see [`FailureKind`]); `null` when
             * unclassified.
             */
            failure_kind: FailureKind | null;
            finished_at: null;
            /**
             * Canonical harness id (e.g. `claude-code`).
             */
            harness: string;
            harness_id: string;
            /**
             * Globally unique, time-ordered record id. This is also the cursor accepted
             * by `history watch --after` and the exact id accepted by history lookup.
             */
            history_id: string;
            labels?: HistoryLabels2 | undefined;
            /**
             * The model this run **requested** — the value oneharness put on the
             * harness's model flag or protocol frame — if any. Copied from
             * [`RunResult::model`], so it keeps meaning the requested model even where
             * `observed_model` below is present.
             */
            model: string | null;
            model_ms?: never | undefined;
            /**
             * The human-meaningful session name (see [`session_name`]); repeated on
             * every record so a reader can resolve a session by name from any line.
             */
            name: string;
            /**
             * The model the harness **itself** reported the conversation would run
             * under, read off its own protocol before any token was spent — for codex
             * over `app-server`, `result.model` of the `thread/start` /
             * `thread/resume` response. Copied from [`RunResult::observed_model`]:
             * never inferred and never copied from `model`, and omitted on the wire on
             * every path that reports none.
             *
             * On a completed app-server turn the two agree, because a turn whose
             * reported model differed from the requested one was refused before it
             * ran (`model_mismatch`) — so a completed record's `model` is what codex
             * ran, and the record can no longer say one model while another was
             * billed. They differ only on such a refused record, and where no model
             * was requested at all. Gated to [`FIRST_MODEL_OBSERVATION_SCHEMA_VERSION`].
             */
            observed_model?: string | null | undefined;
            observed_tool_ms?: never | undefined;
            /**
             * The normalized approval mode requested for the run.
             */
            permission_mode: "read-only" | "plan" | "default" | "edit" | "auto" | "bypass";
            /**
             * The project directory the run operated in (the real path, not the
             * on-disk slug), so the list view can show where a session ran.
             */
            project: string;
            /**
             * The prompt this harness run received (its own, on a batch run; else the
             * run's single prompt).
             */
            prompt: string;
            schema_version:
              | "1.2"
              | "1.3"
              | "1.4"
              | "1.5"
              | "1.6"
              | "1.7"
              | "1.8"
              | "1.9"
              | "1.10"
              | "1.11"
              | "1.12"
              | "1.13"
              | "1.14"
              | "1.15"
              | "1.16";
            /**
             * The oneharness session id this run belongs to (the history file's stem).
             */
            session: string;
            /**
             * The harness's own continuation id, when it exposed one; `null` otherwise.
             */
            session_id: string | null;
            /**
             * The required skills this run delivered, one record per skill in the
             * order the run named them: which `SKILL.md` and through which channel.
             * Copied from [`RunResult::skills`]; omitted on the wire when empty.
             * Gated to [`FIRST_REQUIRED_SKILLS_SCHEMA_VERSION`].
             */
            skills?: SkillDelivery[] | undefined;
            started_at?: never | undefined;
            /**
             * How the turn started: when its app-server was ready, when its thread was
             * asked for and opened, and when Codex began it. Copied from
             * [`RunResult::startup`]; omitted on the wire for a run with no such
             * steps. Gated to [`FIRST_STARTUP_SCHEMA_VERSION`].
             */
            startup?: TurnStartup | null | undefined;
            status: "ok" | "planned";
            /**
             * Best-effort final assistant text; `null` when extraction was impossible.
             */
            text: string | null;
            text_chars?: number | null | undefined;
            /**
             * How `text` was extracted; `null` when absent.
             */
            text_source: string | null;
            time_to_first_token_ms?: never | undefined;
            /**
             * RFC3339 UTC instant the record was written (append time).
             */
            timestamp: string;
            tool_ms?: never | undefined;
            usage: Usage2;
            variant?: string | null | undefined;
            /**
             * What a run that failed with **nothing to classify** has to show for
             * itself: [`RunWork::Done`] where the harness recorded a tool call or billed
             * usage, [`RunWork::None`] where nothing says it got that far. Copied from
             * [`RunResult::work`] — one value with one source, like every signal here —
             * and omitted on the wire on every other run, since a success raises the
             * question and a classified failure has already answered it.
             *
             * This is the field that tells apart, for a reader of the record, the two
             * things an unexplained failure can be: a candidate that never got started,
             * and one that ran the task and lost. Without it both are a `nonzero` line with a
             * null `failure_kind` and empty accounting, and a chain that stopped at the
             * first reads exactly like a chain that stopped at the second. Gated to
             * [`FIRST_WORK_EVIDENCE_SCHEMA_VERSION`].
             */
            work?: RunWork | null | undefined;
            [k: string]: unknown;
          } & (
            | {
                schema_version?: "1.14" | "1.15" | "1.16" | undefined;
                [k: string]: unknown;
              }
            | {
                domain?: null | undefined;
                event?: {
                  category?: null | undefined;
                  chars?: null | undefined;
                  [k: string]: unknown;
                } | undefined;
                events?:
                  | {
                      category?: null | undefined;
                      chars?: null | undefined;
                      [k: string]: unknown;
                    }[]
                  | null | undefined;
                text_chars?: null | undefined;
                [k: string]: unknown;
              }
          ))
        | ({
            domain?: string | null | undefined;
            duration_ms: number;
            /**
             * Best-effort normalized failure text for a run that did not succeed: the
             * harness's own diagnostic as oneharness captured it on stderr, or
             * oneharness's own message when it generated one (a spawn failure, a
             * timeout, a binary that is not installed). This is the *only* place a
             * record quotes the process's own bytes, and it is deliberately narrow —
             * trimmed, bounded to [`ERROR_MAX`] characters, and written only for a run
             * that failed. `failure_kind` says what class of failure it was; this says
             * what the harness actually reported, which is what an operator reads when
             * the class is unclassified. Never derived from stdout, so it can never
             * stand in for provider output the run did not produce. Omitted on the wire
             * when absent, and gated to [`FIRST_ERROR_SCHEMA_VERSION`].
             */
            error?: string | null | undefined;
            /**
             * Best-effort normalized tool-call events; `null` when the harness exposes
             * no machine-readable trace.
             */
            events: ActionEvent[] | null;
            exit_code: number | null;
            /**
             * Best-effort classified failure reason (see [`FailureKind`]); `null` when
             * unclassified.
             */
            failure_kind: FailureKind | null;
            finished_at: null;
            /**
             * Canonical harness id (e.g. `claude-code`).
             */
            harness: string;
            harness_id: string;
            /**
             * Globally unique, time-ordered record id. This is also the cursor accepted
             * by `history watch --after` and the exact id accepted by history lookup.
             */
            history_id: string;
            labels?: HistoryLabels3 | undefined;
            /**
             * The model this run **requested** — the value oneharness put on the
             * harness's model flag or protocol frame — if any. Copied from
             * [`RunResult::model`], so it keeps meaning the requested model even where
             * `observed_model` below is present.
             */
            model: string | null;
            model_ms?: never | undefined;
            /**
             * The human-meaningful session name (see [`session_name`]); repeated on
             * every record so a reader can resolve a session by name from any line.
             */
            name: string;
            /**
             * The model the harness **itself** reported the conversation would run
             * under, read off its own protocol before any token was spent — for codex
             * over `app-server`, `result.model` of the `thread/start` /
             * `thread/resume` response. Copied from [`RunResult::observed_model`]:
             * never inferred and never copied from `model`, and omitted on the wire on
             * every path that reports none.
             *
             * On a completed app-server turn the two agree, because a turn whose
             * reported model differed from the requested one was refused before it
             * ran (`model_mismatch`) — so a completed record's `model` is what codex
             * ran, and the record can no longer say one model while another was
             * billed. They differ only on such a refused record, and where no model
             * was requested at all. Gated to [`FIRST_MODEL_OBSERVATION_SCHEMA_VERSION`].
             */
            observed_model?: string | null | undefined;
            observed_tool_ms: number;
            /**
             * The normalized approval mode requested for the run.
             */
            permission_mode: "read-only" | "plan" | "default" | "edit" | "auto" | "bypass";
            /**
             * The project directory the run operated in (the real path, not the
             * on-disk slug), so the list view can show where a session ran.
             */
            project: string;
            /**
             * The prompt this harness run received (its own, on a batch run; else the
             * run's single prompt).
             */
            prompt: string;
            schema_version:
              | "1.2"
              | "1.3"
              | "1.4"
              | "1.5"
              | "1.6"
              | "1.7"
              | "1.8"
              | "1.9"
              | "1.10"
              | "1.11"
              | "1.12"
              | "1.13"
              | "1.14"
              | "1.15"
              | "1.16";
            /**
             * The oneharness session id this run belongs to (the history file's stem).
             */
            session: string;
            /**
             * The harness's own continuation id, when it exposed one; `null` otherwise.
             */
            session_id: string | null;
            /**
             * The required skills this run delivered, one record per skill in the
             * order the run named them: which `SKILL.md` and through which channel.
             * Copied from [`RunResult::skills`]; omitted on the wire when empty.
             * Gated to [`FIRST_REQUIRED_SKILLS_SCHEMA_VERSION`].
             */
            skills?: SkillDelivery[] | undefined;
            started_at?: never | undefined;
            /**
             * How the turn started: when its app-server was ready, when its thread was
             * asked for and opened, and when Codex began it. Copied from
             * [`RunResult::startup`]; omitted on the wire for a run with no such
             * steps. Gated to [`FIRST_STARTUP_SCHEMA_VERSION`].
             */
            startup?: TurnStartup | null | undefined;
            status: Status;
            /**
             * Best-effort final assistant text; `null` when extraction was impossible.
             */
            text: string | null;
            text_chars?: number | null | undefined;
            /**
             * How `text` was extracted; `null` when absent.
             */
            text_source: string | null;
            time_to_first_token_ms?: never | undefined;
            /**
             * RFC3339 UTC instant the record was written (append time).
             */
            timestamp: string;
            tool_ms?: never | undefined;
            usage: Usage3;
            variant?: string | null | undefined;
            /**
             * What a run that failed with **nothing to classify** has to show for
             * itself: [`RunWork::Done`] where the harness recorded a tool call or billed
             * usage, [`RunWork::None`] where nothing says it got that far. Copied from
             * [`RunResult::work`] — one value with one source, like every signal here —
             * and omitted on the wire on every other run, since a success raises the
             * question and a classified failure has already answered it.
             *
             * This is the field that tells apart, for a reader of the record, the two
             * things an unexplained failure can be: a candidate that never got started,
             * and one that ran the task and lost. Without it both are a `nonzero` line with a
             * null `failure_kind` and empty accounting, and a chain that stopped at the
             * first reads exactly like a chain that stopped at the second. Gated to
             * [`FIRST_WORK_EVIDENCE_SCHEMA_VERSION`].
             */
            work?: RunWork | null | undefined;
            [k: string]: unknown;
          } & (
            | {
                schema_version?: "1.14" | "1.15" | "1.16" | undefined;
                [k: string]: unknown;
              }
            | {
                domain?: null | undefined;
                event?: {
                  category?: null | undefined;
                  chars?: null | undefined;
                  [k: string]: unknown;
                } | undefined;
                events?:
                  | {
                      category?: null | undefined;
                      chars?: null | undefined;
                      [k: string]: unknown;
                    }[]
                  | null | undefined;
                text_chars?: null | undefined;
                [k: string]: unknown;
              }
          ))
        | ({
            domain?: string | null | undefined;
            duration_ms: number | null;
            /**
             * Best-effort normalized failure text for a run that did not succeed: the
             * harness's own diagnostic as oneharness captured it on stderr, or
             * oneharness's own message when it generated one (a spawn failure, a
             * timeout, a binary that is not installed). This is the *only* place a
             * record quotes the process's own bytes, and it is deliberately narrow —
             * trimmed, bounded to [`ERROR_MAX`] characters, and written only for a run
             * that failed. `failure_kind` says what class of failure it was; this says
             * what the harness actually reported, which is what an operator reads when
             * the class is unclassified. Never derived from stdout, so it can never
             * stand in for provider output the run did not produce. Omitted on the wire
             * when absent, and gated to [`FIRST_ERROR_SCHEMA_VERSION`].
             */
            error?: string | null | undefined;
            /**
             * Best-effort normalized tool-call events; `null` when the harness exposes
             * no machine-readable trace.
             */
            events: ActionEvent[] | null;
            exit_code: number | null;
            /**
             * Best-effort classified failure reason (see [`FailureKind`]); `null` when
             * unclassified.
             */
            failure_kind: FailureKind | null;
            finished_at: null;
            /**
             * Canonical harness id (e.g. `claude-code`).
             */
            harness: string;
            harness_id: string;
            /**
             * Globally unique, time-ordered record id. This is also the cursor accepted
             * by `history watch --after` and the exact id accepted by history lookup.
             */
            history_id: string;
            labels?: HistoryLabels4 | undefined;
            /**
             * The model this run **requested** — the value oneharness put on the
             * harness's model flag or protocol frame — if any. Copied from
             * [`RunResult::model`], so it keeps meaning the requested model even where
             * `observed_model` below is present.
             */
            model: string | null;
            model_ms?: never | undefined;
            /**
             * The human-meaningful session name (see [`session_name`]); repeated on
             * every record so a reader can resolve a session by name from any line.
             */
            name: string;
            /**
             * The model the harness **itself** reported the conversation would run
             * under, read off its own protocol before any token was spent — for codex
             * over `app-server`, `result.model` of the `thread/start` /
             * `thread/resume` response. Copied from [`RunResult::observed_model`]:
             * never inferred and never copied from `model`, and omitted on the wire on
             * every path that reports none.
             *
             * On a completed app-server turn the two agree, because a turn whose
             * reported model differed from the requested one was refused before it
             * ran (`model_mismatch`) — so a completed record's `model` is what codex
             * ran, and the record can no longer say one model while another was
             * billed. They differ only on such a refused record, and where no model
             * was requested at all. Gated to [`FIRST_MODEL_OBSERVATION_SCHEMA_VERSION`].
             */
            observed_model?: string | null | undefined;
            observed_tool_ms?: never | undefined;
            /**
             * The normalized approval mode requested for the run.
             */
            permission_mode: "read-only" | "plan" | "default" | "edit" | "auto" | "bypass";
            /**
             * The project directory the run operated in (the real path, not the
             * on-disk slug), so the list view can show where a session ran.
             */
            project: string;
            /**
             * The prompt this harness run received (its own, on a batch run; else the
             * run's single prompt).
             */
            prompt: string;
            schema_version:
              | "1.2"
              | "1.3"
              | "1.4"
              | "1.5"
              | "1.6"
              | "1.7"
              | "1.8"
              | "1.9"
              | "1.10"
              | "1.11"
              | "1.12"
              | "1.13"
              | "1.14"
              | "1.15"
              | "1.16";
            /**
             * The oneharness session id this run belongs to (the history file's stem).
             */
            session: string;
            /**
             * The harness's own continuation id, when it exposed one; `null` otherwise.
             */
            session_id: string | null;
            /**
             * The required skills this run delivered, one record per skill in the
             * order the run named them: which `SKILL.md` and through which channel.
             * Copied from [`RunResult::skills`]; omitted on the wire when empty.
             * Gated to [`FIRST_REQUIRED_SKILLS_SCHEMA_VERSION`].
             */
            skills?: SkillDelivery[] | undefined;
            started_at?: never | undefined;
            /**
             * How the turn started: when its app-server was ready, when its thread was
             * asked for and opened, and when Codex began it. Copied from
             * [`RunResult::startup`]; omitted on the wire for a run with no such
             * steps. Gated to [`FIRST_STARTUP_SCHEMA_VERSION`].
             */
            startup?: TurnStartup | null | undefined;
            status: "nonzero" | "timeout" | "cancelled" | "spawn-error" | "skipped";
            /**
             * Best-effort final assistant text; `null` when extraction was impossible.
             */
            text: string | null;
            text_chars?: number | null | undefined;
            /**
             * How `text` was extracted; `null` when absent.
             */
            text_source: string | null;
            time_to_first_token_ms?: never | undefined;
            /**
             * RFC3339 UTC instant the record was written (append time).
             */
            timestamp: string;
            tool_ms?: never | undefined;
            usage: Usage4;
            variant?: string | null | undefined;
            /**
             * What a run that failed with **nothing to classify** has to show for
             * itself: [`RunWork::Done`] where the harness recorded a tool call or billed
             * usage, [`RunWork::None`] where nothing says it got that far. Copied from
             * [`RunResult::work`] — one value with one source, like every signal here —
             * and omitted on the wire on every other run, since a success raises the
             * question and a classified failure has already answered it.
             *
             * This is the field that tells apart, for a reader of the record, the two
             * things an unexplained failure can be: a candidate that never got started,
             * and one that ran the task and lost. Without it both are a `nonzero` line with a
             * null `failure_kind` and empty accounting, and a chain that stopped at the
             * first reads exactly like a chain that stopped at the second. Gated to
             * [`FIRST_WORK_EVIDENCE_SCHEMA_VERSION`].
             */
            work?: RunWork | null | undefined;
            [k: string]: unknown;
          } & (
            | {
                schema_version?: "1.14" | "1.15" | "1.16" | undefined;
                [k: string]: unknown;
              }
            | {
                domain?: null | undefined;
                event?: {
                  category?: null | undefined;
                  chars?: null | undefined;
                  [k: string]: unknown;
                } | undefined;
                events?:
                  | {
                      category?: null | undefined;
                      chars?: null | undefined;
                      [k: string]: unknown;
                    }[]
                  | null | undefined;
                text_chars?: null | undefined;
                [k: string]: unknown;
              }
          ))
        | ({
            domain?: string | null | undefined;
            duration_ms: number;
            /**
             * Best-effort normalized failure text for a run that did not succeed: the
             * harness's own diagnostic as oneharness captured it on stderr, or
             * oneharness's own message when it generated one (a spawn failure, a
             * timeout, a binary that is not installed). This is the *only* place a
             * record quotes the process's own bytes, and it is deliberately narrow —
             * trimmed, bounded to [`ERROR_MAX`] characters, and written only for a run
             * that failed. `failure_kind` says what class of failure it was; this says
             * what the harness actually reported, which is what an operator reads when
             * the class is unclassified. Never derived from stdout, so it can never
             * stand in for provider output the run did not produce. Omitted on the wire
             * when absent, and gated to [`FIRST_ERROR_SCHEMA_VERSION`].
             */
            error?: string | null | undefined;
            /**
             * Best-effort normalized tool-call events; `null` when the harness exposes
             * no machine-readable trace.
             */
            events: ActionEvent[] | null;
            exit_code: number | null;
            /**
             * Best-effort classified failure reason (see [`FailureKind`]); `null` when
             * unclassified.
             */
            failure_kind: FailureKind | null;
            finished_at: null;
            /**
             * Canonical harness id (e.g. `claude-code`).
             */
            harness: string;
            harness_id: string;
            /**
             * Globally unique, time-ordered record id. This is also the cursor accepted
             * by `history watch --after` and the exact id accepted by history lookup.
             */
            history_id: string;
            labels?: HistoryLabels5 | undefined;
            /**
             * The model this run **requested** — the value oneharness put on the
             * harness's model flag or protocol frame — if any. Copied from
             * [`RunResult::model`], so it keeps meaning the requested model even where
             * `observed_model` below is present.
             */
            model: string | null;
            model_ms?: never | undefined;
            /**
             * The human-meaningful session name (see [`session_name`]); repeated on
             * every record so a reader can resolve a session by name from any line.
             */
            name: string;
            /**
             * The model the harness **itself** reported the conversation would run
             * under, read off its own protocol before any token was spent — for codex
             * over `app-server`, `result.model` of the `thread/start` /
             * `thread/resume` response. Copied from [`RunResult::observed_model`]:
             * never inferred and never copied from `model`, and omitted on the wire on
             * every path that reports none.
             *
             * On a completed app-server turn the two agree, because a turn whose
             * reported model differed from the requested one was refused before it
             * ran (`model_mismatch`) — so a completed record's `model` is what codex
             * ran, and the record can no longer say one model while another was
             * billed. They differ only on such a refused record, and where no model
             * was requested at all. Gated to [`FIRST_MODEL_OBSERVATION_SCHEMA_VERSION`].
             */
            observed_model?: string | null | undefined;
            observed_tool_ms?: never | undefined;
            /**
             * The normalized approval mode requested for the run.
             */
            permission_mode: "read-only" | "plan" | "default" | "edit" | "auto" | "bypass";
            /**
             * The project directory the run operated in (the real path, not the
             * on-disk slug), so the list view can show where a session ran.
             */
            project: string;
            /**
             * The prompt this harness run received (its own, on a batch run; else the
             * run's single prompt).
             */
            prompt: string;
            schema_version:
              | "1.3"
              | "1.4"
              | "1.5"
              | "1.6"
              | "1.7"
              | "1.8"
              | "1.9"
              | "1.10"
              | "1.11"
              | "1.12"
              | "1.13"
              | "1.14"
              | "1.15"
              | "1.16";
            /**
             * The oneharness session id this run belongs to (the history file's stem).
             */
            session: string;
            /**
             * The harness's own continuation id, when it exposed one; `null` otherwise.
             */
            session_id: string | null;
            /**
             * The required skills this run delivered, one record per skill in the
             * order the run named them: which `SKILL.md` and through which channel.
             * Copied from [`RunResult::skills`]; omitted on the wire when empty.
             * Gated to [`FIRST_REQUIRED_SKILLS_SCHEMA_VERSION`].
             */
            skills?: SkillDelivery[] | undefined;
            started_at: string;
            /**
             * How the turn started: when its app-server was ready, when its thread was
             * asked for and opened, and when Codex began it. Copied from
             * [`RunResult::startup`]; omitted on the wire for a run with no such
             * steps. Gated to [`FIRST_STARTUP_SCHEMA_VERSION`].
             */
            startup?: TurnStartup | null | undefined;
            status: "nonzero" | "timeout" | "cancelled" | "spawn-error" | "skipped";
            /**
             * Best-effort final assistant text; `null` when extraction was impossible.
             */
            text: string | null;
            text_chars?: number | null | undefined;
            /**
             * How `text` was extracted; `null` when absent.
             */
            text_source: string | null;
            time_to_first_token_ms?: number | null | undefined;
            /**
             * RFC3339 UTC instant the record was written (append time).
             */
            timestamp: string;
            tool_ms?: never | undefined;
            usage: Usage5;
            variant?: string | null | undefined;
            /**
             * What a run that failed with **nothing to classify** has to show for
             * itself: [`RunWork::Done`] where the harness recorded a tool call or billed
             * usage, [`RunWork::None`] where nothing says it got that far. Copied from
             * [`RunResult::work`] — one value with one source, like every signal here —
             * and omitted on the wire on every other run, since a success raises the
             * question and a classified failure has already answered it.
             *
             * This is the field that tells apart, for a reader of the record, the two
             * things an unexplained failure can be: a candidate that never got started,
             * and one that ran the task and lost. Without it both are a `nonzero` line with a
             * null `failure_kind` and empty accounting, and a chain that stopped at the
             * first reads exactly like a chain that stopped at the second. Gated to
             * [`FIRST_WORK_EVIDENCE_SCHEMA_VERSION`].
             */
            work?: RunWork | null | undefined;
            [k: string]: unknown;
          } & (
            | {
                schema_version?: "1.14" | "1.15" | "1.16" | undefined;
                [k: string]: unknown;
              }
            | {
                domain?: null | undefined;
                event?: {
                  category?: null | undefined;
                  chars?: null | undefined;
                  [k: string]: unknown;
                } | undefined;
                events?:
                  | {
                      category?: null | undefined;
                      chars?: null | undefined;
                      [k: string]: unknown;
                    }[]
                  | null | undefined;
                text_chars?: null | undefined;
                [k: string]: unknown;
              }
          ))
        | ({
            domain?: string | null | undefined;
            duration_ms: number | null;
            /**
             * Best-effort normalized failure text for a run that did not succeed: the
             * harness's own diagnostic as oneharness captured it on stderr, or
             * oneharness's own message when it generated one (a spawn failure, a
             * timeout, a binary that is not installed). This is the *only* place a
             * record quotes the process's own bytes, and it is deliberately narrow —
             * trimmed, bounded to [`ERROR_MAX`] characters, and written only for a run
             * that failed. `failure_kind` says what class of failure it was; this says
             * what the harness actually reported, which is what an operator reads when
             * the class is unclassified. Never derived from stdout, so it can never
             * stand in for provider output the run did not produce. Omitted on the wire
             * when absent, and gated to [`FIRST_ERROR_SCHEMA_VERSION`].
             */
            error?: string | null | undefined;
            /**
             * Best-effort normalized tool-call events; `null` when the harness exposes
             * no machine-readable trace.
             */
            events:
              | (ActionEvent & {
                  timing_source?: never | undefined;
                  [k: string]: unknown;
                })[]
              | null;
            exit_code: number | null;
            /**
             * Best-effort classified failure reason (see [`FailureKind`]); `null` when
             * unclassified.
             */
            failure_kind: FailureKind | null;
            finished_at: null;
            /**
             * Canonical harness id (e.g. `claude-code`).
             */
            harness: string;
            harness_id?: string | undefined;
            /**
             * Globally unique, time-ordered record id. This is also the cursor accepted
             * by `history watch --after` and the exact id accepted by history lookup.
             */
            history_id: string;
            labels?: HistoryLabels6 | undefined;
            /**
             * The model this run **requested** — the value oneharness put on the
             * harness's model flag or protocol frame — if any. Copied from
             * [`RunResult::model`], so it keeps meaning the requested model even where
             * `observed_model` below is present.
             */
            model: string | null;
            model_ms?: never | undefined;
            /**
             * The human-meaningful session name (see [`session_name`]); repeated on
             * every record so a reader can resolve a session by name from any line.
             */
            name: string;
            /**
             * The model the harness **itself** reported the conversation would run
             * under, read off its own protocol before any token was spent — for codex
             * over `app-server`, `result.model` of the `thread/start` /
             * `thread/resume` response. Copied from [`RunResult::observed_model`]:
             * never inferred and never copied from `model`, and omitted on the wire on
             * every path that reports none.
             *
             * On a completed app-server turn the two agree, because a turn whose
             * reported model differed from the requested one was refused before it
             * ran (`model_mismatch`) — so a completed record's `model` is what codex
             * ran, and the record can no longer say one model while another was
             * billed. They differ only on such a refused record, and where no model
             * was requested at all. Gated to [`FIRST_MODEL_OBSERVATION_SCHEMA_VERSION`].
             */
            observed_model?: string | null | undefined;
            observed_tool_ms?: never | undefined;
            /**
             * The normalized approval mode requested for the run.
             */
            permission_mode: "read-only" | "plan" | "default" | "edit" | "auto" | "bypass";
            /**
             * The project directory the run operated in (the real path, not the
             * on-disk slug), so the list view can show where a session ran.
             */
            project: string;
            /**
             * The prompt this harness run received (its own, on a batch run; else the
             * run's single prompt).
             */
            prompt: string;
            schema_version: "1.0" | "1.1";
            /**
             * The oneharness session id this run belongs to (the history file's stem).
             */
            session: string;
            /**
             * The harness's own continuation id, when it exposed one; `null` otherwise.
             */
            session_id: string | null;
            /**
             * The required skills this run delivered, one record per skill in the
             * order the run named them: which `SKILL.md` and through which channel.
             * Copied from [`RunResult::skills`]; omitted on the wire when empty.
             * Gated to [`FIRST_REQUIRED_SKILLS_SCHEMA_VERSION`].
             */
            skills?: SkillDelivery[] | undefined;
            started_at?: never | undefined;
            /**
             * How the turn started: when its app-server was ready, when its thread was
             * asked for and opened, and when Codex began it. Copied from
             * [`RunResult::startup`]; omitted on the wire for a run with no such
             * steps. Gated to [`FIRST_STARTUP_SCHEMA_VERSION`].
             */
            startup?: TurnStartup | null | undefined;
            status: "nonzero" | "timeout" | "cancelled" | "spawn-error" | "skipped";
            /**
             * Best-effort final assistant text; `null` when extraction was impossible.
             */
            text: string | null;
            text_chars?: number | null | undefined;
            /**
             * How `text` was extracted; `null` when absent.
             */
            text_source: string | null;
            time_to_first_token_ms?: never | undefined;
            /**
             * RFC3339 UTC instant the record was written (append time).
             */
            timestamp: string;
            tool_ms?: never | undefined;
            usage: Usage6;
            variant?: string | null | undefined;
            /**
             * What a run that failed with **nothing to classify** has to show for
             * itself: [`RunWork::Done`] where the harness recorded a tool call or billed
             * usage, [`RunWork::None`] where nothing says it got that far. Copied from
             * [`RunResult::work`] — one value with one source, like every signal here —
             * and omitted on the wire on every other run, since a success raises the
             * question and a classified failure has already answered it.
             *
             * This is the field that tells apart, for a reader of the record, the two
             * things an unexplained failure can be: a candidate that never got started,
             * and one that ran the task and lost. Without it both are a `nonzero` line with a
             * null `failure_kind` and empty accounting, and a chain that stopped at the
             * first reads exactly like a chain that stopped at the second. Gated to
             * [`FIRST_WORK_EVIDENCE_SCHEMA_VERSION`].
             */
            work?: RunWork | null | undefined;
            [k: string]: unknown;
          } & (
            | {
                schema_version?: "1.14" | "1.15" | "1.16" | undefined;
                [k: string]: unknown;
              }
            | {
                domain?: null | undefined;
                event?: {
                  category?: null | undefined;
                  chars?: null | undefined;
                  [k: string]: unknown;
                } | undefined;
                events?:
                  | {
                      category?: null | undefined;
                      chars?: null | undefined;
                      [k: string]: unknown;
                    }[]
                  | null | undefined;
                text_chars?: null | undefined;
                [k: string]: unknown;
              }
          ))
        | ({
            domain?: string | null | undefined;
            duration_ms: number | null;
            /**
             * Best-effort normalized failure text for a run that did not succeed: the
             * harness's own diagnostic as oneharness captured it on stderr, or
             * oneharness's own message when it generated one (a spawn failure, a
             * timeout, a binary that is not installed). This is the *only* place a
             * record quotes the process's own bytes, and it is deliberately narrow —
             * trimmed, bounded to [`ERROR_MAX`] characters, and written only for a run
             * that failed. `failure_kind` says what class of failure it was; this says
             * what the harness actually reported, which is what an operator reads when
             * the class is unclassified. Never derived from stdout, so it can never
             * stand in for provider output the run did not produce. Omitted on the wire
             * when absent, and gated to [`FIRST_ERROR_SCHEMA_VERSION`].
             */
            error?: string | null | undefined;
            /**
             * Best-effort normalized tool-call events; `null` when the harness exposes
             * no machine-readable trace.
             */
            events:
              | ((
                  | {
                      kind?: "files_changed" | undefined;
                      [k: string]: unknown;
                    }
                  | {
                      finished_at?: null | undefined;
                      started_at?: null | undefined;
                      [k: string]: unknown;
                    }
                ) & {
                  timing_source?: never | undefined;
                  [k: string]: unknown;
                })[]
              | null;
            exit_code: number | null;
            /**
             * Best-effort classified failure reason (see [`FailureKind`]); `null` when
             * unclassified.
             */
            failure_kind: FailureKind | null;
            finished_at: null;
            /**
             * Canonical harness id (e.g. `claude-code`).
             */
            harness: string;
            harness_id?: string | undefined;
            /**
             * Globally unique, time-ordered record id. This is also the cursor accepted
             * by `history watch --after` and the exact id accepted by history lookup.
             */
            history_id: string;
            labels?: HistoryLabels7 | undefined;
            /**
             * The model this run **requested** — the value oneharness put on the
             * harness's model flag or protocol frame — if any. Copied from
             * [`RunResult::model`], so it keeps meaning the requested model even where
             * `observed_model` below is present.
             */
            model: string | null;
            model_ms?: never | undefined;
            /**
             * The human-meaningful session name (see [`session_name`]); repeated on
             * every record so a reader can resolve a session by name from any line.
             */
            name: string;
            /**
             * The model the harness **itself** reported the conversation would run
             * under, read off its own protocol before any token was spent — for codex
             * over `app-server`, `result.model` of the `thread/start` /
             * `thread/resume` response. Copied from [`RunResult::observed_model`]:
             * never inferred and never copied from `model`, and omitted on the wire on
             * every path that reports none.
             *
             * On a completed app-server turn the two agree, because a turn whose
             * reported model differed from the requested one was refused before it
             * ran (`model_mismatch`) — so a completed record's `model` is what codex
             * ran, and the record can no longer say one model while another was
             * billed. They differ only on such a refused record, and where no model
             * was requested at all. Gated to [`FIRST_MODEL_OBSERVATION_SCHEMA_VERSION`].
             */
            observed_model?: string | null | undefined;
            observed_tool_ms?: never | undefined;
            /**
             * The normalized approval mode requested for the run.
             */
            permission_mode: "read-only" | "plan" | "default" | "edit" | "auto" | "bypass";
            /**
             * The project directory the run operated in (the real path, not the
             * on-disk slug), so the list view can show where a session ran.
             */
            project: string;
            /**
             * The prompt this harness run received (its own, on a batch run; else the
             * run's single prompt).
             */
            prompt: string;
            schema_version: "1.0" | "1.1";
            /**
             * The oneharness session id this run belongs to (the history file's stem).
             */
            session: string;
            /**
             * The harness's own continuation id, when it exposed one; `null` otherwise.
             */
            session_id: string | null;
            /**
             * The required skills this run delivered, one record per skill in the
             * order the run named them: which `SKILL.md` and through which channel.
             * Copied from [`RunResult::skills`]; omitted on the wire when empty.
             * Gated to [`FIRST_REQUIRED_SKILLS_SCHEMA_VERSION`].
             */
            skills?: SkillDelivery[] | undefined;
            started_at?: never | undefined;
            /**
             * How the turn started: when its app-server was ready, when its thread was
             * asked for and opened, and when Codex began it. Copied from
             * [`RunResult::startup`]; omitted on the wire for a run with no such
             * steps. Gated to [`FIRST_STARTUP_SCHEMA_VERSION`].
             */
            startup?: TurnStartup | null | undefined;
            status: "ok" | "planned";
            /**
             * Best-effort final assistant text; `null` when extraction was impossible.
             */
            text: string | null;
            text_chars?: number | null | undefined;
            /**
             * How `text` was extracted; `null` when absent.
             */
            text_source: string | null;
            time_to_first_token_ms?: never | undefined;
            /**
             * RFC3339 UTC instant the record was written (append time).
             */
            timestamp: string;
            tool_ms?: never | undefined;
            usage: Usage7;
            variant?: string | null | undefined;
            /**
             * What a run that failed with **nothing to classify** has to show for
             * itself: [`RunWork::Done`] where the harness recorded a tool call or billed
             * usage, [`RunWork::None`] where nothing says it got that far. Copied from
             * [`RunResult::work`] — one value with one source, like every signal here —
             * and omitted on the wire on every other run, since a success raises the
             * question and a classified failure has already answered it.
             *
             * This is the field that tells apart, for a reader of the record, the two
             * things an unexplained failure can be: a candidate that never got started,
             * and one that ran the task and lost. Without it both are a `nonzero` line with a
             * null `failure_kind` and empty accounting, and a chain that stopped at the
             * first reads exactly like a chain that stopped at the second. Gated to
             * [`FIRST_WORK_EVIDENCE_SCHEMA_VERSION`].
             */
            work?: RunWork | null | undefined;
            [k: string]: unknown;
          } & (
            | {
                schema_version?: "1.14" | "1.15" | "1.16" | undefined;
                [k: string]: unknown;
              }
            | {
                domain?: null | undefined;
                event?: {
                  category?: null | undefined;
                  chars?: null | undefined;
                  [k: string]: unknown;
                } | undefined;
                events?:
                  | {
                      category?: null | undefined;
                      chars?: null | undefined;
                      [k: string]: unknown;
                    }[]
                  | null | undefined;
                text_chars?: null | undefined;
                [k: string]: unknown;
              }
          ))
        | ({
            domain?: string | null | undefined;
            duration_ms: number | null;
            /**
             * Best-effort normalized failure text for a run that did not succeed: the
             * harness's own diagnostic as oneharness captured it on stderr, or
             * oneharness's own message when it generated one (a spawn failure, a
             * timeout, a binary that is not installed). This is the *only* place a
             * record quotes the process's own bytes, and it is deliberately narrow —
             * trimmed, bounded to [`ERROR_MAX`] characters, and written only for a run
             * that failed. `failure_kind` says what class of failure it was; this says
             * what the harness actually reported, which is what an operator reads when
             * the class is unclassified. Never derived from stdout, so it can never
             * stand in for provider output the run did not produce. Omitted on the wire
             * when absent, and gated to [`FIRST_ERROR_SCHEMA_VERSION`].
             */
            error?: string | null | undefined;
            events:
              | {
                  index: number;
                  input: unknown;
                  kind: string;
                  name: string | null;
                  output: string | null;
                  [k: string]: unknown;
                }[]
              | null;
            exit_code: number | null;
            /**
             * Best-effort classified failure reason (see [`FailureKind`]); `null` when
             * unclassified.
             */
            failure_kind: FailureKind | null;
            finished_at?: string | null | undefined;
            /**
             * Canonical harness id (e.g. `claude-code`).
             */
            harness: string;
            harness_id: string;
            /**
             * Globally unique, time-ordered record id. This is also the cursor accepted
             * by `history watch --after` and the exact id accepted by history lookup.
             */
            history_id: string;
            labels?: HistoryLabels8 | undefined;
            /**
             * The model this run **requested** — the value oneharness put on the
             * harness's model flag or protocol frame — if any. Copied from
             * [`RunResult::model`], so it keeps meaning the requested model even where
             * `observed_model` below is present.
             */
            model: string | null;
            model_ms?: number | null | undefined;
            /**
             * The human-meaningful session name (see [`session_name`]); repeated on
             * every record so a reader can resolve a session by name from any line.
             */
            name: string;
            /**
             * The model the harness **itself** reported the conversation would run
             * under, read off its own protocol before any token was spent — for codex
             * over `app-server`, `result.model` of the `thread/start` /
             * `thread/resume` response. Copied from [`RunResult::observed_model`]:
             * never inferred and never copied from `model`, and omitted on the wire on
             * every path that reports none.
             *
             * On a completed app-server turn the two agree, because a turn whose
             * reported model differed from the requested one was refused before it
             * ran (`model_mismatch`) — so a completed record's `model` is what codex
             * ran, and the record can no longer say one model while another was
             * billed. They differ only on such a refused record, and where no model
             * was requested at all. Gated to [`FIRST_MODEL_OBSERVATION_SCHEMA_VERSION`].
             */
            observed_model?: string | null | undefined;
            /**
             * Union of tool intervals observed at the stdout pipe. Unlike `tool_ms`,
             * this is not provider-measured and has no model-latency counterpart.
             */
            observed_tool_ms?: number | null | undefined;
            /**
             * The normalized approval mode requested for the run.
             */
            permission_mode: "read-only" | "plan" | "default" | "edit" | "auto" | "bypass";
            /**
             * The project directory the run operated in (the real path, not the
             * on-disk slug), so the list view can show where a session ran.
             */
            project: string;
            /**
             * The prompt this harness run received (its own, on a batch run; else the
             * run's single prompt).
             */
            prompt: string;
            schema_version: "0.1" | "0.2";
            /**
             * The oneharness session id this run belongs to (the history file's stem).
             */
            session: string;
            /**
             * The harness's own continuation id, when it exposed one; `null` otherwise.
             */
            session_id: string | null;
            /**
             * The required skills this run delivered, one record per skill in the
             * order the run named them: which `SKILL.md` and through which channel.
             * Copied from [`RunResult::skills`]; omitted on the wire when empty.
             * Gated to [`FIRST_REQUIRED_SKILLS_SCHEMA_VERSION`].
             */
            skills?: SkillDelivery[] | undefined;
            /**
             * UTC invocation bounds and monotonic time attribution. The provider/tool
             * split is conservative when a transcript has tool calls but lacks native
             * boundaries: the observed invocation interval is attributed to the union
             * of those calls, never double-counted.
             */
            started_at?: string | null | undefined;
            /**
             * How the turn started: when its app-server was ready, when its thread was
             * asked for and opened, and when Codex began it. Copied from
             * [`RunResult::startup`]; omitted on the wire for a run with no such
             * steps. Gated to [`FIRST_STARTUP_SCHEMA_VERSION`].
             */
            startup?: TurnStartup | null | undefined;
            status: Status;
            /**
             * Best-effort final assistant text; `null` when extraction was impossible.
             */
            text: string | null;
            text_chars?: number | null | undefined;
            /**
             * How `text` was extracted; `null` when absent.
             */
            text_source: string | null;
            time_to_first_token_ms?: number | null | undefined;
            /**
             * RFC3339 UTC instant the record was written (append time).
             */
            timestamp: string;
            tool_ms?: number | null | undefined;
            usage: Usage8;
            variant?: string | null | undefined;
            /**
             * What a run that failed with **nothing to classify** has to show for
             * itself: [`RunWork::Done`] where the harness recorded a tool call or billed
             * usage, [`RunWork::None`] where nothing says it got that far. Copied from
             * [`RunResult::work`] — one value with one source, like every signal here —
             * and omitted on the wire on every other run, since a success raises the
             * question and a classified failure has already answered it.
             *
             * This is the field that tells apart, for a reader of the record, the two
             * things an unexplained failure can be: a candidate that never got started,
             * and one that ran the task and lost. Without it both are a `nonzero` line with a
             * null `failure_kind` and empty accounting, and a chain that stopped at the
             * first reads exactly like a chain that stopped at the second. Gated to
             * [`FIRST_WORK_EVIDENCE_SCHEMA_VERSION`].
             */
            work?: RunWork | null | undefined;
            [k: string]: unknown;
          } & (
            | {
                schema_version?: "1.14" | "1.15" | "1.16" | undefined;
                [k: string]: unknown;
              }
            | {
                domain?: null | undefined;
                event?: {
                  category?: null | undefined;
                  chars?: null | undefined;
                  [k: string]: unknown;
                } | undefined;
                events?:
                  | {
                      category?: null | undefined;
                      chars?: null | undefined;
                      [k: string]: unknown;
                    }[]
                  | null | undefined;
                text_chars?: null | undefined;
                [k: string]: unknown;
              }
          ))
      ))
  | IncompleteHistoryRun;
/**
 * Content-free classification of tool activity.
 */
export type ToolCategory = "shell" | "read" | "edit" | "search" | "web" | "agent" | "other";
export type ToolCallStatus = "completed" | "failed" | "timeout" | "interrupted";
/**
 * How a normalized tool interval was obtained.
 */
export type TimingSource = "provider_measured" | "stdout_observed";
/**
 * The normalized, closed set of failure reasons oneharness can classify from a
 * harness's output. It is the single source for the `failure_kind` contract
 * value: serialized as the snake_case token a consumer reads in the report
 * (`auth`, `rate_limit`, `model_not_found`, `quota`, `session_not_found`,
 * `tool_deferred`, `server_overloaded`, `app_server_lost`), so the wire shape is unchanged — modeling it as an enum
 * keeps a misspelled or invalid kind unrepresentable and gives every
 * producer/consumer (classifier, `is_failure`, the fallback fall-through rule,
 * the report, history) one definition to share instead of scattered string
 * literals.
 */
export type FailureKind =
  | "billing"
  | "sandbox"
  | "auth"
  | "rate_limit"
  | "model_not_found"
  | "quota"
  | "session_not_found"
  | "tool_deferred"
  | "untrusted_directory"
  | "input_too_large"
  | "model_mismatch"
  | "server_overloaded"
  | "app_server_lost"
  | "unsupported_input";
/**
 * The outcome of attempting to run one harness.
 */
export type Status = "ok" | "nonzero" | "timeout" | "cancelled" | "spawn-error" | "skipped" | "planned";
/**
 * Whether a candidate's normalized result carries **evidence it did the task's
 * work** — the first thing [`startup_failure_reason`] consults.
 *
 * Two independent witnesses, either of which is decisive:
 *
 * - **Tool events.** A recorded tool call is the harness acting on the task.
 * - **Usage accounting.** [`Usage::reports_billed_work`][billed] — the same definition
 *   `signals::record_work_evidence` reads a raw harness record with, and it answers
 *   in this same type, so the two readings of "billed" are one contract with one
 *   implementation.
 *
 * It is also a **published reading**, not only an internal one: a run that
 * failed with nothing to classify carries it as [`RunResult::work`] and in its
 * history record, because there the question "did this candidate do anything?"
 * is the only one left. One type for both, so the value a reader sees is the
 * same value the fall-through verdict consulted.
 *
 * [billed]: crate::domain::signals::Usage::reports_billed_work
 */
export type RunWork = "done" | "none";
export type HistoryShowEntries = HistoryShowEntry[];

/**
 * One normalized action a harness took, harness-agnostic so a single consumer
 * assertion works across harnesses. Sealed events omit content-bearing fields.
 */
export interface ActionEvent {
  category?: ToolCategory | null | undefined;
  chars?: number | null | undefined;
  /**
   * Monotonic elapsed tool time. `None` means no terminal boundary was seen.
   */
  duration_ms: number | null;
  finished_at: string | null;
  /**
   * Position of this event within the run, so "did X before Y" is
   * expressible from a stable ordering (also array order). It counts every
   * kind, so tool calls interleaved with `message`/`reasoning` events do not
   * carry contiguous indexes; count tool calls by `kind`, not by `index`.
   */
  index: number;
  /**
   * Structured, tool-shaped arguments (the command string, the file path),
   * so a consumer asserts on specific args without re-parsing; `null` when the
   * event carries none (e.g. a `tool_result`).
   */
  input?: unknown | undefined;
  /**
   * The kind of event: `tool_call` (the model invoked a tool),
   * `tool_result` (the observation returned to the model), `message` (the
   * agent's own text, in `output`), `reasoning` (its reasoning text, in
   * `output`) or `files_changed` (what changed on disk under the working
   * directory during a window of the turn, however it was changed and by
   * whichever process: a summary in `input`, a unified diff in `output`).
   * A `message` or `reasoning` event is one finished item, never a token
   * delta. Left open for future kinds rather than an enum, so a new
   * shape never breaks the field — a consumer counting tool calls filters on
   * it (see [`ActionEvent::is_tool_activity`]).
   */
  kind: string;
  /**
   * Normalized tool name where knowable (e.g. `bash`, `Edit`); `null` when
   * the harness did not name the tool. A `tool_result` carries the name of
   * the `tool_call` it answers (matched by `tool_call_id`) when that call
   * was seen earlier in the same run, else `null`.
   */
  name?: string | null | undefined;
  /**
   * The result/observation text, when the trace exposes it; `null` otherwise.
   */
  output?: string | null | undefined;
  /**
   * UTC interval bounds for tool execution, populated on history records. On
   * a `files_changed` event, the window its change was seen in, always
   * present.
   */
  started_at: string | null;
  /**
   * Terminal tool state, populated on history tool-call events. On a
   * `tool_result` it is the outcome the harness reported for the call:
   * `failed` when the result is marked an error (a Claude Code / Qwen
   * `is_error: true` block), else `completed`; `null` when the harness
   * reports no error state for its results, and in a history record with
   * no tool timing, which makes no tool-state claim on any event.
   */
  status: ToolCallStatus | null;
  /**
   * Provenance for the tool interval. Omitted when timing is unavailable.
   */
  timing_source?: TimingSource | null | undefined;
  /**
   * Stable call identity within the session. Present on tool calls and their
   * matching results when the provider exposes an identity; history fills a
   * deterministic run-local identity for providers that do not.
   */
  tool_call_id?: string | null | undefined;
  [k: string]: unknown;
}
/**
 * Caller-supplied metadata used to select related task-graph records.
 * Omitted on the wire when empty for additive compatibility.
 */
export interface HistoryLabels {
  [k: string]: string;
}
/**
 * One required skill as a run delivered it ([`RunResult::skills`]).
 *
 * Each field's schema constraint states the rule [`SkillDelivery::well_formed`]
 * applies when a record is read back (history), so a generated SDK validator
 * and the runtime refuse the same record. No pattern ends in a bare `$`:
 * Python's `re` lets that match before a final newline, so the name ends in a
 * lookahead for the true end and the digest's length is fixed.
 */
export interface SkillDelivery {
  /**
   * How the agent's context came to hold it: `system` (the harness's
   * system channel), `prompt` (the user turn), or `session` (the resumed
   * session already held it, so this turn added no copy).
   */
  delivery: "system" | "prompt" | "session";
  /**
   * The skill's name, as the run required it.
   */
  name: string;
  /**
   * Lowercase hex SHA-256 of that `SKILL.md`'s bytes.
   */
  sha256: string;
  /**
   * The absolute path of the `SKILL.md` delivered.
   */
  skill_md: string;
  [k: string]: unknown;
}
/**
 * How a turn started: the instants its steps ended, each in whole
 * milliseconds after the run's `started_at`, in the order the steps happen.
 *
 * Measured for a Codex turn oneharness drives over an app-server, shared or
 * its own, and absent from every other run, which has no such steps. An
 * instant a failed turn never reached is absent, and so is the whole object
 * when it reached none.
 */
export interface TurnStartup {
  /**
   * Connected to an app-server that answered `initialize`.
   */
  server_ready_ms?: number | null | undefined;
  /**
   * `thread/start` or `thread/resume` sent.
   */
  thread_open_sent_ms?: number | null | undefined;
  /**
   * Its answer, naming the open thread, read.
   */
  thread_opened_ms?: number | null | undefined;
  /**
   * Codex said the turn began (`turn/started`).
   */
  turn_started_ms?: number | null | undefined;
  [k: string]: unknown;
}
/**
 * Best-effort token/cost accounting (every field `null` when unreported).
 */
export interface Usage {
  /**
   * Prompt tokens served from the provider's prompt cache (a cheap read of a
   * previously-written prefix), when the harness reports them. `None` when the
   * harness does not surface cache counts — never `0` as a guess.
   */
  cache_read_tokens: number | null;
  /**
   * Prompt tokens written to the provider's prompt cache (a.k.a. cache
   * creation), when the harness reports them. `None` when not surfaced.
   */
  cache_write_tokens: number | null;
  /**
   * Total cost in USD, when the harness reports it (often absent on
   * subscription auth, where there is no per-call dollar figure).
   */
  cost_usd: number | null;
  /**
   * Prompt/input tokens billed, when the harness reports them.
   */
  input_tokens: number | null;
  /**
   * Completion/output tokens billed, when the harness reports them.
   */
  output_tokens: number | null;
  [k: string]: unknown;
}
/**
 * Caller-supplied metadata used to select related task-graph records.
 * Omitted on the wire when empty for additive compatibility.
 */
export interface HistoryLabels1 {
  [k: string]: string;
}
/**
 * Best-effort token/cost accounting (every field `null` when unreported).
 */
export interface Usage1 {
  /**
   * Prompt tokens served from the provider's prompt cache (a cheap read of a
   * previously-written prefix), when the harness reports them. `None` when the
   * harness does not surface cache counts — never `0` as a guess.
   */
  cache_read_tokens: number | null;
  /**
   * Prompt tokens written to the provider's prompt cache (a.k.a. cache
   * creation), when the harness reports them. `None` when not surfaced.
   */
  cache_write_tokens: number | null;
  /**
   * Total cost in USD, when the harness reports it (often absent on
   * subscription auth, where there is no per-call dollar figure).
   */
  cost_usd: number | null;
  /**
   * Prompt/input tokens billed, when the harness reports them.
   */
  input_tokens: number | null;
  /**
   * Completion/output tokens billed, when the harness reports them.
   */
  output_tokens: number | null;
  [k: string]: unknown;
}
/**
 * Caller-supplied metadata used to select related task-graph records.
 * Omitted on the wire when empty for additive compatibility.
 */
export interface HistoryLabels2 {
  [k: string]: string;
}
/**
 * Best-effort token/cost accounting (every field `null` when unreported).
 */
export interface Usage2 {
  /**
   * Prompt tokens served from the provider's prompt cache (a cheap read of a
   * previously-written prefix), when the harness reports them. `None` when the
   * harness does not surface cache counts — never `0` as a guess.
   */
  cache_read_tokens: number | null;
  /**
   * Prompt tokens written to the provider's prompt cache (a.k.a. cache
   * creation), when the harness reports them. `None` when not surfaced.
   */
  cache_write_tokens: number | null;
  /**
   * Total cost in USD, when the harness reports it (often absent on
   * subscription auth, where there is no per-call dollar figure).
   */
  cost_usd: number | null;
  /**
   * Prompt/input tokens billed, when the harness reports them.
   */
  input_tokens: number | null;
  /**
   * Completion/output tokens billed, when the harness reports them.
   */
  output_tokens: number | null;
  [k: string]: unknown;
}
/**
 * Caller-supplied metadata used to select related task-graph records.
 * Omitted on the wire when empty for additive compatibility.
 */
export interface HistoryLabels3 {
  [k: string]: string;
}
/**
 * Best-effort token/cost accounting (every field `null` when unreported).
 */
export interface Usage3 {
  /**
   * Prompt tokens served from the provider's prompt cache (a cheap read of a
   * previously-written prefix), when the harness reports them. `None` when the
   * harness does not surface cache counts — never `0` as a guess.
   */
  cache_read_tokens: number | null;
  /**
   * Prompt tokens written to the provider's prompt cache (a.k.a. cache
   * creation), when the harness reports them. `None` when not surfaced.
   */
  cache_write_tokens: number | null;
  /**
   * Total cost in USD, when the harness reports it (often absent on
   * subscription auth, where there is no per-call dollar figure).
   */
  cost_usd: number | null;
  /**
   * Prompt/input tokens billed, when the harness reports them.
   */
  input_tokens: number | null;
  /**
   * Completion/output tokens billed, when the harness reports them.
   */
  output_tokens: number | null;
  [k: string]: unknown;
}
/**
 * Caller-supplied metadata used to select related task-graph records.
 * Omitted on the wire when empty for additive compatibility.
 */
export interface HistoryLabels4 {
  [k: string]: string;
}
/**
 * Best-effort token/cost accounting (every field `null` when unreported).
 */
export interface Usage4 {
  /**
   * Prompt tokens served from the provider's prompt cache (a cheap read of a
   * previously-written prefix), when the harness reports them. `None` when the
   * harness does not surface cache counts — never `0` as a guess.
   */
  cache_read_tokens: number | null;
  /**
   * Prompt tokens written to the provider's prompt cache (a.k.a. cache
   * creation), when the harness reports them. `None` when not surfaced.
   */
  cache_write_tokens: number | null;
  /**
   * Total cost in USD, when the harness reports it (often absent on
   * subscription auth, where there is no per-call dollar figure).
   */
  cost_usd: number | null;
  /**
   * Prompt/input tokens billed, when the harness reports them.
   */
  input_tokens: number | null;
  /**
   * Completion/output tokens billed, when the harness reports them.
   */
  output_tokens: number | null;
  [k: string]: unknown;
}
/**
 * Caller-supplied metadata used to select related task-graph records.
 * Omitted on the wire when empty for additive compatibility.
 */
export interface HistoryLabels5 {
  [k: string]: string;
}
/**
 * Best-effort token/cost accounting (every field `null` when unreported).
 */
export interface Usage5 {
  /**
   * Prompt tokens served from the provider's prompt cache (a cheap read of a
   * previously-written prefix), when the harness reports them. `None` when the
   * harness does not surface cache counts — never `0` as a guess.
   */
  cache_read_tokens: number | null;
  /**
   * Prompt tokens written to the provider's prompt cache (a.k.a. cache
   * creation), when the harness reports them. `None` when not surfaced.
   */
  cache_write_tokens: number | null;
  /**
   * Total cost in USD, when the harness reports it (often absent on
   * subscription auth, where there is no per-call dollar figure).
   */
  cost_usd: number | null;
  /**
   * Prompt/input tokens billed, when the harness reports them.
   */
  input_tokens: number | null;
  /**
   * Completion/output tokens billed, when the harness reports them.
   */
  output_tokens: number | null;
  [k: string]: unknown;
}
/**
 * Caller-supplied metadata used to select related task-graph records.
 * Omitted on the wire when empty for additive compatibility.
 */
export interface HistoryLabels6 {
  [k: string]: string;
}
/**
 * Best-effort token/cost accounting (every field `null` when unreported).
 */
export interface Usage6 {
  /**
   * Prompt tokens served from the provider's prompt cache (a cheap read of a
   * previously-written prefix), when the harness reports them. `None` when the
   * harness does not surface cache counts — never `0` as a guess.
   */
  cache_read_tokens: number | null;
  /**
   * Prompt tokens written to the provider's prompt cache (a.k.a. cache
   * creation), when the harness reports them. `None` when not surfaced.
   */
  cache_write_tokens: number | null;
  /**
   * Total cost in USD, when the harness reports it (often absent on
   * subscription auth, where there is no per-call dollar figure).
   */
  cost_usd: number | null;
  /**
   * Prompt/input tokens billed, when the harness reports them.
   */
  input_tokens: number | null;
  /**
   * Completion/output tokens billed, when the harness reports them.
   */
  output_tokens: number | null;
  [k: string]: unknown;
}
/**
 * Caller-supplied metadata used to select related task-graph records.
 * Omitted on the wire when empty for additive compatibility.
 */
export interface HistoryLabels7 {
  [k: string]: string;
}
/**
 * Best-effort token/cost accounting (every field `null` when unreported).
 */
export interface Usage7 {
  /**
   * Prompt tokens served from the provider's prompt cache (a cheap read of a
   * previously-written prefix), when the harness reports them. `None` when the
   * harness does not surface cache counts — never `0` as a guess.
   */
  cache_read_tokens: number | null;
  /**
   * Prompt tokens written to the provider's prompt cache (a.k.a. cache
   * creation), when the harness reports them. `None` when not surfaced.
   */
  cache_write_tokens: number | null;
  /**
   * Total cost in USD, when the harness reports it (often absent on
   * subscription auth, where there is no per-call dollar figure).
   */
  cost_usd: number | null;
  /**
   * Prompt/input tokens billed, when the harness reports them.
   */
  input_tokens: number | null;
  /**
   * Completion/output tokens billed, when the harness reports them.
   */
  output_tokens: number | null;
  [k: string]: unknown;
}
/**
 * Caller-supplied metadata used to select related task-graph records.
 * Omitted on the wire when empty for additive compatibility.
 */
export interface HistoryLabels8 {
  [k: string]: string;
}
/**
 * Best-effort token/cost accounting (every field `null` when unreported).
 */
export interface Usage8 {
  /**
   * Prompt tokens served from the provider's prompt cache (a cheap read of a
   * previously-written prefix), when the harness reports them. `None` when the
   * harness does not surface cache counts — never `0` as a guess.
   */
  cache_read_tokens: number | null;
  /**
   * Prompt tokens written to the provider's prompt cache (a.k.a. cache
   * creation), when the harness reports them. `None` when not surfaced.
   */
  cache_write_tokens: number | null;
  /**
   * Total cost in USD, when the harness reports it (often absent on
   * subscription auth, where there is no per-call dollar figure).
   */
  cost_usd: number | null;
  /**
   * Prompt/input tokens billed, when the harness reports them.
   */
  input_tokens: number | null;
  /**
   * Completion/output tokens billed, when the harness reports them.
   */
  output_tokens: number | null;
  [k: string]: unknown;
}
/**
 * A run that has published events but no closing record yet.
 */
export interface IncompleteHistoryRun {
  /**
   * The events published so far, in `index` order; never empty.
   *
   * @minItems 1
   */
  events: ActionEvent[];
  /**
   * The harness the event lines name.
   */
  harness: string;
  /**
   * The id the run's closing record will carry as its `history_id`.
   */
  run_id: string;
  /**
   * Always `incomplete`: what tells this entry apart from a record.
   */
  type: "incomplete";
  [k: string]: unknown;
}
