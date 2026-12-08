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
  key: DomainKeyDeclaration;
  protect: string[];
  root: string | null;
  root_from: string | null;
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
