/* Generated from oneharness-core. Do not edit. */

/**
 * What became of an audited read.
 */
export type AuditOutcome = "permitted" | "refused";
export type DomainAudit = AuditRecord[];

/**
 * An authenticated-read attempt recorded under the domain root.
 */
export interface AuditRecord {
  at: number;
  /**
   * The domain the reading process was inside (`ONEHARNESS_DOMAIN`).
   * Absent on an attributed entry, the reader was outside every domain.
   */
  membership?: string | null | undefined;
  /**
   * Whether the read was made or refused. Every entry written since
   * readers were attributed carries it; an entry without it predates that.
   */
  outcome?: AuditOutcome | null | undefined;
  pid: number;
  /**
   * The verb that read (`oneharness history show`, `oneharness domain
   * export`, or a library caller's own label).
   */
  reader: string;
  ref: string;
  /**
   * The history id of the `oneharness run` the reader ran under
   * (`ONEHARNESS_RUN_ID`), when it had one.
   */
  run_id?: string | null | undefined;
  /**
   * The `oneharness run --session` name the reader ran under
   * (`ONEHARNESS_SESSION`), when it had one.
   */
  session?: string | null | undefined;
}
