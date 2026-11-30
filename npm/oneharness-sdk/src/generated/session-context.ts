/* Generated from oneharness-core. Do not edit. */

/**
 * What `oneharness session context` answers about one named session. Every
 * key is always present; an unknown value is `null`, never a guess.
 */
export interface SessionContext {
  /**
   * The conversation's context size at its last model call, read from the
   * harness's own stored conversation; `null` when it cannot be read.
   */
  context_tokens: number | null;
  /**
   * The harness identity the record is bound to; `null` with no record.
   */
  harness: string | null;
  /**
   * Why the status is `not-resumable`, or why `context_tokens` is `null`.
   */
  reason: string | null;
  /**
   * This document's schema version (`0.1`).
   */
  schema_version: string;
  /**
   * The session name asked about.
   */
  session: string;
  /**
   * Whether `run --session` can continue the conversation.
   */
  status: "resumable" | "not-resumable";
  /**
   * The harness's native token the record names; `null` with no record.
   */
  token: string | null;
  [k: string]: unknown;
}
