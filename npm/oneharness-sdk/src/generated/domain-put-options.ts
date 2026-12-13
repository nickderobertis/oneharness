/* Generated from oneharness-core. Do not edit. */

/**
 * Write a declared shared file without reading or replacing a stored version.
 */
export interface DomainPutOptions {
  config?: string[] | undefined;
  /**
   * A declared filename; the CLI validates it against the domain declaration.
   */
  file: string;
  /**
   * Text sent verbatim on stdin. Use a source path for arbitrary bytes.
   */
  input?: string | undefined;
  name: string;
  /**
   * Source path, or `-` to send `input` on standard input.
   */
  source: string;
}
