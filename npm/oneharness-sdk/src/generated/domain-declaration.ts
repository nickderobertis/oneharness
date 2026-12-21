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
/**
 * A domain's `network` setting.
 */
export type DomainNetwork = "none" | "open";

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
  /**
   * A billing per harness id, beating `billing` for that harness. Naming
   * Cursor here is what switches it on in the domain; a chain in a domain
   * that does not name it passes over it.
   */
  harness_billing?: {
    [k: string]: Billing;
  } | undefined;
  key: DomainKeyDeclaration;
  /**
   * How far a sealed run's tool commands reach the network: absent or
   * `none`, no host; `open`, any host, for each harness whose own sandbox
   * can open its network (see `docs/confidentiality-domains.md`).
   */
  network?: DomainNetwork | null | undefined;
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
