# Configuration contract

Confidentiality domain names match `[a-z0-9-]+`. Loading rejects every other
`[domains.NAME]` key and names that key in its usage error. Export kind names
independently use the same grammar. Domain selection, billing, live areas,
shape history and encrypted storage follow the
[confidentiality domain contract](confidentiality-domains.md).

Confidentiality metadata uses index schema **1.1** and pointer schema **1.1**.
Both add optional `domain` labels and retain compatible `1.<minor>` readers.
