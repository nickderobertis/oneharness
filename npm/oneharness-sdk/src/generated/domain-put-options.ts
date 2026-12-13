/* Generated from oneharness-core. Do not edit. */

/**
 * Input to a write-only store operation; path input never carries stdin text.
 */
export type DomainPutSource =
  | {
      kind: "path";
      path: string;
    }
  | {
      input: string;
      kind: "stdin";
    };

/**
 * Write a declared shared file without reading or replacing a stored version.
 */
export interface DomainPutOptions {
  config?: string[] | undefined;
  /**
   * A declared filename; the CLI validates it against the domain declaration.
   */
  file: string;
  name: string;
  source: DomainPutSource;
}
