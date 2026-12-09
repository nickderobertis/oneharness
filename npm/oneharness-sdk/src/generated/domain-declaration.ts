/* Generated from oneharness-core. Do not edit. */

/**
 * Billing identity required by a confidentiality policy.
 */
export type Billing = "api-key" | "subscription";
export type CacheInput =
  | string
  | {
      path_from: string;
    };
export type DomainKeyDeclaration =
  | {
      keyring: KeyringDeclaration;
    }
  | {
      file: string;
    }
  | {
      file_from: string;
    };

export interface DomainDeclaration {
  billing: Billing | null;
  export: {
    [k: string]: ExportCheck[];
  };
  /**
   * Shared domain files, by name ([`DOMAIN_FILE_NAME_PATTERN`]), kept
   * encrypted in the domain store and materialized in each live area.
   */
  files?: string[] | undefined;
  key: DomainKeyDeclaration;
  protect: string[];
  root: string | null;
  root_from: string | null;
  /**
   * Absolute skill directories, each copied whole into every sealed run's
   * fresh harness configuration directory (`<config dir>/skills/<name>/`).
   */
  skills?: string[] | undefined;
}
export interface ExportCheck {
  cache_inputs: CacheInput[];
  cacheable: boolean;
  command: string[];
  name: string;
  timeout_secs: number;
}
export interface KeyringDeclaration {
  account: string;
  service: string;
}
