/* Generated from oneharness-core. Do not edit. */

export type DomainAudit = AuditRecord[];

/**
 * An authenticated-read attempt recorded under the domain root.
 */
export interface AuditRecord {
  at: number;
  pid: number;
  reader: string;
  ref: string;
}
