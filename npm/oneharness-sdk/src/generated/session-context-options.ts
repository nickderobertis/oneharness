/* Generated from oneharness-core. Do not edit. */

/**
 * Options accepted by the language SDKs' `sessionContext()`: whether a
 * named session's conversation can be resumed, and its context size
 * (`oneharness session context`).
 */
export interface SessionContextOptions {
  config?: string[] | undefined;
  /**
   * The project the session belongs to (the run's `cwd`); the CLI's
   * working directory when absent.
   */
  cwd?: string | undefined;
  noConfig?: boolean | undefined;
  /**
   * The caller-owned session name (`run`'s `session`).
   */
  session: string;
  sessionDir?: string | undefined;
}
