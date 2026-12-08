/* Generated from oneharness-core. Do not edit. */

/**
 * The session selector accepted by `OneHarness.history()` in the published Node
 * SDK.
 *
 * A lookup must select a session, so the contract is a union of the only two
 * ways to do that: ask for the most recent one ([`HistoryLookupByLast`]), or
 * name one ([`HistoryLookupBySession`]). A lookup that selects nothing — `{}`,
 * `{"session": ""}`, or `{"last": false}` — matches neither variant and fails
 * at the boundary, so `history()` never has to re-check for one.
 *
 * The variants overlap on purpose, and the order is load-bearing: an untagged
 * enum takes the first match, so `Last` coming first is what gives `last: true`
 * priority over a name. `{"session": "x", "last": true}` satisfies *both*
 * variants and resolves to `Last`, selecting the most recent session rather
 * than `x`; `{"session": "x", "last": false}` fails `Last` and resolves to
 * `Session`. That is exactly the reading of the `if (last) … else if (session)`
 * rule this replaces, now decided by the union rather than re-derived after
 * parsing. Zod resolves its generated union in the same order, so the Node SDK
 * agrees with Rust by construction.
 *
 * Because `Last` ignores the name it carries, that name is a plain `String`:
 * `{"session": "", "last": true}` stays valid and still selects the most recent
 * session, as it always has. Only a name that actually selects has to be
 * non-empty.
 */
export type HistoryLookup = HistoryLookupByLast | HistoryLookupBySession;
/**
 * Which dates of the index a listing reads.
 *
 * It is also the one value an SDK history lookup, listing or watch takes as
 * its `window`, so "from this date" and "from the beginning" cannot both be
 * stated. On the wire it is externally tagged in camelCase —
 * `{"recent": {"days": 3}}`, `{"since": "2026-01-05"}`, or `"allTime"` — and
 * renders to the CLI's `--days`, `--since` or `--all-time`.
 */
export type HistoryWindow =
  | {
      recent: {
        /**
         * How many UTC days, today included; at least one.
         */
        days: number;
      };
    }
  | {
      since: string;
    }
  | "allTime";

/**
 * Select the most recent session.
 */
export interface HistoryLookupByLast {
  /**
   * Show every record in the session rather than the run summaries.
   */
  all?: boolean | undefined;
  allProjects?: boolean | undefined;
  /**
   * Load configuration from exactly these files, in order, skipping
   * user/project discovery; each later file overrides the earlier ones.
   */
  config?: string[] | undefined;
  /**
   * Decrypt a session from this confidentiality domain.
   */
  domain?: string | undefined;
  historyDir?: string | undefined;
  /**
   * Select the most recent session. Only `true` selects, so this variant
   * accepts no other value.
   */
  last: true;
  /**
   * Ignore every configuration file and `ONEHARNESS_*` override. `true`
   * beside a non-empty `config` is refused before anything runs.
   */
  noConfig?: boolean | undefined;
  project?: string | undefined;
  /**
   * A name may accompany `last: true` — it is what the caller would have
   * looked up otherwise — but `last` takes priority, so it never selects.
   * It is therefore unconstrained: an empty name is meaningless here rather
   * than invalid, so `{"session": "", "last": true}` stays accepted.
   */
  session?: string | undefined;
  /**
   * Which dates of the index to read: the last `days` UTC days, from a
   * UTC date on, or all time (every dated segment plus the legacy index an
   * older oneharness kept). Omitted, the last 7 UTC days.
   */
  window?: HistoryWindow | null | undefined;
}
/**
 * Select the session named by `session`.
 */
export interface HistoryLookupBySession {
  /**
   * Show every record in the session rather than the run summaries.
   */
  all?: boolean | undefined;
  allProjects?: boolean | undefined;
  /**
   * Load configuration from exactly these files, in order, skipping
   * user/project discovery; each later file overrides the earlier ones.
   */
  config?: string[] | undefined;
  /**
   * Decrypt a session from this confidentiality domain.
   */
  domain?: string | undefined;
  historyDir?: string | undefined;
  /**
   * Whether the most recent session was asked for instead. An ordinary
   * `bool`, so a caller holding a `boolean` can pass it straight through.
   * `true` here also satisfies [`HistoryLookup::Last`], which the union tries
   * first — so a lookup that reaches this variant always meant the name.
   */
  last?: boolean | undefined;
  /**
   * Ignore every configuration file and `ONEHARNESS_*` override. `true`
   * beside a non-empty `config` is refused before anything runs.
   */
  noConfig?: boolean | undefined;
  project?: string | undefined;
  /**
   * The oneharness-derived session name recorded by `run --history`. This is
   * the name that selects, so it must be non-empty.
   */
  session: string;
  /**
   * Which dates of the index to read: the last `days` UTC days, from a
   * UTC date on, or all time (every dated segment plus the legacy index an
   * older oneharness kept). Omitted, the last 7 UTC days.
   */
  window?: HistoryWindow | null | undefined;
}
