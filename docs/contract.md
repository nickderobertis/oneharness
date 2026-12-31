# Configuration contract

Confidentiality domain names match `[a-z0-9-]+`. Loading rejects every other
`[domains.NAME]` key and names that key in its usage error. Export kind names
independently use the same grammar. Domain selection, billing, live areas,
shape history and encrypted storage follow the
[confidentiality domain contract](confidentiality-domains.md).

Confidentiality metadata uses index schema **1.1** and pointer schema **1.1**.
Both add optional `domain` labels and retain compatible `1.<minor>` readers.

Each `[domains.NAME]` replaces the entire declaration from earlier layers,
including `extends` parents: a later declaration must supply its own root and
key; individual fields do not inherit. Variant `cleared_domains` inherits when
absent and replaces when present, including `[]`, which revokes inherited
clearance. An absent value resolves to an empty list.

```sh
oneharness domain put <DOMAIN> <FILE> --from <PATH|-> [--config <PATH>]...
```

is write-only: it stores a declared shared file's bytes in the domain's encrypted
store when no version is stored yet, and never replaces a stored version.
Stored or kept, it answers the same — exit 0, empty stdout and stderr — and it
never reads, decrypts or prints anything the domain holds. An undeclared FILE,
an unreadable `--from`, an uninitialized domain or an unreadable key is exit 2
with a one-line reason and nothing stored. `domain init` creates the root's
missing parent directories (0700) before the root.
[Details](confidentiality-domains.md#shared-domain-files).

## Answer settings

`oneharness config --format json` reports `answer_settings`: the resolved
settings that can change what a run's model is asked or how it answers, and
none of the settings that only decide where, as whom, or whether a run happens.
A tool that fingerprints a judge hashes this object instead of the whole
configuration, so a routing change keeps its fingerprint. Every other key of
the report keeps its shape, and `--format text` does not show this one.

```json
{"answer_settings": {"candidates": [
  {"harness": "codex", "model": "gpt-5.5", "settings": {"mode": "plan", "...": "..."}}
]}}
```

- **Candidates.** One for each distinct candidate the selection reaches. A
  `harnesses` chain reaches each of its entries; `all = true`, or no selection
  at all (the harness is then named on the command line and could be any), is
  one candidate per registry harness minus `exclude`. A sealed selection
  (`domain`) resolves to its billing twins first. A `models` list multiplies
  each harness by every model in it, as a fan-out run does.
- **Shape.** Each candidate is `{"harness", "model", "settings"}`. `harness` is
  the registry id (`codex`, `claude-code`), never a variant's name. `model` is
  the effective model, or `null` where none is set; it stands beside
  `settings`, so a consumer decides whether a model change counts by dropping
  one field. `settings` holds the effective value of every `answer` setting
  below, with no `source`: `allowed_tools`, `args`, `auto_compact_tokens`,
  `load_mcp`, `load_skills`, `mode`, `output_format`, `reasoning`,
  `replace_system`, `schema_file`, `system`, `tool_set`, `plugins` and `apps`
  (for `codex` only), and `sync` (`allowed_tools`, `denied_tools`, `hooks`,
  `harness_hooks`, `settings`). An unset setting reads its built-in effect:
  `mode` resolves `mode`, else `bypass`, else `default`; `load_mcp` and
  `load_skills` default to `true`, `replace_system` to `false`.
- **Order.** Candidates are deduplicated on their whole content and sorted by
  their canonical JSON (keys sorted), so a reordered chain, a renamed identity
  or a duplicate candidate reports the same `answer_settings`.

Every setting the report carries is classified below, exactly once.
`<id>` is a `[harness.<id>]` key and `<name>` a variant's. Where a setting is
genuinely unclear it is `answer`: an extra setting costs a spurious re-review,
while a missing one lets a stale review pass. `schema_version`, `config_files`
and `answer_settings` itself are report metadata, not settings.

| setting | class | why |
| --- | --- | --- |
| `model` | answer | the model asked (the candidate's `model`) |
| `models` | answer | the fan-out models (each candidate's `model`) |
| `harness.<id>.model` | answer | the model asked |
| `harness.<id>.variant.<name>.model` | answer | the model asked |
| `system` | answer | adds to the system prompt |
| `replace_system` | answer | replaces the harness's system prompt |
| `reasoning` | answer | reasoning effort |
| `harness.<id>.reasoning` | answer | reasoning effort |
| `harness.<id>.variant.<name>.reasoning` | answer | reasoning effort |
| `mode` | answer | what the model may do |
| `bypass` | answer | legacy spelling of `mode` |
| `allowed_tools` | answer | the tools the run may use |
| `harness.<id>.allowed_tools` | answer | the tools the run may use |
| `harness.<id>.variant.<name>.allowed_tools` | answer | the tools the run may use |
| `harness.<id>.args` | answer | arbitrary harness flags |
| `harness.<id>.variant.<name>.args` | answer | arbitrary harness flags |
| `auto_compact_tokens` | answer | what context the model keeps |
| `tool_set` | answer | the built-in tools offered |
| `load_skills` | answer | the skills offered |
| `load_mcp` | answer | the MCP tools offered |
| `harness.<id>.plugins` | answer | Codex plugins add skills and tools |
| `harness.<id>.variant.<name>.plugins` | answer | Codex plugins add skills and tools |
| `harness.<id>.apps` | answer | Codex apps add tools |
| `harness.<id>.variant.<name>.apps` | answer | Codex apps add tools |
| `output_format` | answer | the harness's output mode (unclear, so included) |
| `schema_file` | answer | constrains the answer's shape |
| `sync.allowed_tools` | answer | synced allow rules govern the harness |
| `sync.denied_tools` | answer | synced deny rules govern the harness |
| `sync.hooks` | answer | synced hooks can gate tool calls |
| `sync.harness.<id>.allowed_tools` | answer | synced allow rules govern the harness |
| `sync.harness.<id>.denied_tools` | answer | synced deny rules govern the harness |
| `sync.harness.<id>.hooks` | answer | synced hooks can gate tool calls |
| `sync.harness.<id>.settings` | answer | synced settings can set anything |
| `sync.harness.<id>.variant.<name>.allowed_tools` | answer | synced allow rules govern the harness |
| `sync.harness.<id>.variant.<name>.denied_tools` | answer | synced deny rules govern the harness |
| `sync.harness.<id>.variant.<name>.hooks` | answer | synced hooks can gate tool calls |
| `sync.harness.<id>.variant.<name>.settings` | answer | synced settings can set anything |
| `all` | routing | selection: reached through which candidates appear |
| `harnesses` | routing | chain order: reached through which candidates appear |
| `exclude` | routing | selection: reached through which candidates appear |
| `domain` | routing | confidentiality domain |
| `domains` | routing | confidentiality-domain declarations |
| `domain_replacements` | routing | confidentiality domain |
| `harness.<id>.variant.<name>.cleared_domains` | routing | confidentiality domain |
| `harness.<id>.variant.<name>.billing` | routing | account |
| `env` | routing | credentials and accounts |
| `harness.<id>.env` | routing | credentials and accounts |
| `harness.<id>.variant.<name>.env` | routing | credentials and accounts |
| `harness.<id>.variant.<name>.env_file` | routing | credentials and accounts |
| `harness.<id>.variant.<name>.env_from` | routing | credentials and accounts |
| `harness.<id>.variant.<name>.unset_env` | routing | credentials and accounts |
| `harness.<id>.bin` | routing | where the harness executable is found |
| `harness.<id>.variant.<name>.bin` | routing | where the harness executable is found |
| `harness.<id>.skip_git_repo_check` | routing | whether a run starts |
| `harness.<id>.variant.<name>.skip_git_repo_check` | routing | whether a run starts |
| `harness.<id>.shared_model_catalog` | routing | a cache of the same catalog |
| `harness.<id>.variant.<name>.shared_model_catalog` | routing | a cache of the same catalog |
| `harness.<id>.model_catalog_refresh_seconds` | routing | a cache of the same catalog |
| `harness.<id>.variant.<name>.model_catalog_refresh_seconds` | routing | a cache of the same catalog |
| `harness.<id>.analytics` | routing | telemetry |
| `harness.<id>.variant.<name>.analytics` | routing | telemetry |
| `harness.<id>.app_server` | routing | where the turn runs |
| `harness.<id>.variant.<name>.app_server` | routing | where the turn runs |
| `timeout` | routing | timeout policy |
| `schema_max_retries` | routing | retry policy |
| `server_overloaded_max_retries` | routing | retry policy |
| `run_mode` | routing | fallback policy |
| `require_available` | routing | whether a run happens |
| `max_parallel` | routing | concurrency |
| `stream` | routing | how events are published |
| `history` | routing | recording |
| `history_file_changes` | routing | recording |
| `history_dir` | routing | recording |
| `history_pointer_file` | routing | recording |
| `history_labels` | routing | recording labels |
