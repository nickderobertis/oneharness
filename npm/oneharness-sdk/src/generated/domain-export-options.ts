/* Generated from oneharness-core. Do not edit. */

/**
 * Content asking to leave a domain through the checks of one export kind.
 */
export interface DomainExportOptions {
  config?: string[] | undefined;
  content: unknown;
  domain: string;
  historyIds?: string[] | undefined;
  /**
   * An export kind the domain's configuration declares checks for.
   */
  kind: string;
  /**
   * Add the history ids of the live area the calling process runs inside.
   */
  liveHistory?: boolean | undefined;
}
