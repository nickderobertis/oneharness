"""Generated from oneharness-core. Do not edit."""

from __future__ import annotations

from collections.abc import Sequence
from typing import Any, Literal, TypedDict, Union


class _DomainPutOptionsDomainPutSourceCase0Optional(TypedDict, total=False):
    pass


class DomainPutOptionsDomainPutSourceCase0(_DomainPutOptionsDomainPutSourceCase0Optional):
    kind: Literal["path"]
    path: str


class _DomainPutOptionsDomainPutSourceCase1Optional(TypedDict, total=False):
    pass


class DomainPutOptionsDomainPutSourceCase1(_DomainPutOptionsDomainPutSourceCase1Optional):
    input: str
    kind: Literal["stdin"]


DomainPutOptionsDomainPutSource = Union[
    DomainPutOptionsDomainPutSourceCase0, DomainPutOptionsDomainPutSourceCase1
]


class _DomainPutOptionsOptional(TypedDict, total=False):
    config: list[str]


class DomainPutOptions(_DomainPutOptionsOptional):
    file: str
    name: str
    source: DomainPutOptionsDomainPutSource


class _DomainOptionsOptional(TypedDict, total=False):
    config: Sequence[str]


class DomainOptions(_DomainOptionsOptional):
    name: str


class _DomainHistoryLookupOptional(TypedDict, total=False):
    config: Sequence[str]


class DomainHistoryLookup(_DomainHistoryLookupOptional):
    domain: str
    session: str


class _DomainExportOptionsOptional(TypedDict, total=False):
    config: Sequence[str]
    history_ids: Sequence[str]
    live_history: bool


class DomainExportOptions(_DomainExportOptionsOptional):
    content: Any
    domain: str
    kind: str


class _RunOptionsOptional(TypedDict, total=False):
    all: bool
    auto_compact_tokens: int
    batch_prompts: Sequence[str]
    batch_strategy: str
    bins: dict[str, str]
    config: Sequence[str]
    control: bool
    cwd: str
    env: dict[str, str]
    events: bool
    exclude: Sequence[str]
    fork: bool
    harnesses: Sequence[str]
    history: bool
    history_dir: str
    history_labels: dict[str, str]
    history_name: str
    history_pointer_file: str
    images: Sequence[str]
    max_parallel: int
    mock_harnesses: Sequence[str]
    mock_rules: str
    mode: str
    models: Sequence[str]
    no_config: bool
    no_history: bool
    no_mcp: bool
    no_skills: bool
    output_dir: str
    output_format: str
    passthrough: Sequence[str]
    permit_prompts: bool
    print_command: bool
    prompt_files: Sequence[str]
    reasoning: str
    replace_system: bool
    require_available: bool
    require_skills: Sequence[str]
    resume: str
    run_mode: str
    schema: str
    schema_max_retries: int
    server_overloaded_max_retries: int
    session: str
    session_dir: str
    spy_file: str
    system: str
    system_file: str
    timeout_seconds: int
    tool_set: Sequence[str]


class RunOptions(_RunOptionsOptional):
    prompt: str


class _HistoryListOptionsOptional(TypedDict, total=False):
    all_projects: bool
    config: Sequence[str]
    history_dir: str
    no_config: bool
    project: str
    variant: str
    window: Any


class HistoryListOptions(_HistoryListOptionsOptional):
    pass


class _HistoryWatchOptionsOptional(TypedDict, total=False):
    after: str
    all_projects: bool
    config: Sequence[str]
    events: bool
    history_dir: str
    labels: dict[str, str]
    no_config: bool
    project: str
    session: Any
    variant: str
    window: Any


class HistoryWatchOptions(_HistoryWatchOptionsOptional):
    pass


class _DetectOptionsOptional(TypedDict, total=False):
    all: bool
    bins: dict[str, str]
    config: Sequence[str]
    exclude: Sequence[str]
    harnesses: Sequence[str]
    no_config: bool
    require_available: bool


class DetectOptions(_DetectOptionsOptional):
    pass


class _ConfigOptionsOptional(TypedDict, total=False):
    config: Sequence[str]
    cwd: str
    no_config: bool


class ConfigOptions(_ConfigOptionsOptional):
    pass


class _SyncOptionsOptional(TypedDict, total=False):
    check: bool
    config: Sequence[str]
    cwd: str
    exact: bool
    global_: bool
    harnesses: Sequence[str]
    no_config: bool


class SyncOptions(_SyncOptionsOptional):
    pass


class _InitOptionsOptional(TypedDict, total=False):
    force: bool
    path: str


class InitOptions(_InitOptionsOptional):
    pass


class _UsageOptionsOptional(TypedDict, total=False):
    all: bool
    bins: dict[str, str]
    config: Sequence[str]
    cwd: str
    exclude: Sequence[str]
    harnesses: Sequence[str]
    no_config: bool
    timeout_seconds: int


class UsageOptions(_UsageOptionsOptional):
    pass


class _GateOptionsOptional(TypedDict, total=False):
    deny_if_contains: str
    reason: str


class GateOptions(_GateOptionsOptional):
    event: str
    harness: str


class _MockOptionsOptional(TypedDict, total=False):
    rules: str
    spy_file: str


class MockOptions(_MockOptionsOptional):
    event: str
    harness: str


class _InterruptOptionsOptional(TypedDict, total=False):
    cwd: str
    input: str
    session_dir: str


class InterruptOptions(_InterruptOptionsOptional):
    session: str


class _CompactOptionsOptional(TypedDict, total=False):
    bins: dict[str, str]
    config: Sequence[str]
    cwd: str
    env: dict[str, str]
    harness: str
    model: str
    no_config: bool
    session_dir: str
    timeout_seconds: int


class CompactOptions(_CompactOptionsOptional):
    session: str


class _SessionContextOptionsOptional(TypedDict, total=False):
    config: Sequence[str]
    cwd: str
    no_config: bool
    session_dir: str


class SessionContextOptions(_SessionContextOptionsOptional):
    session: str


class _HistoryClearOptionsOptional(TypedDict, total=False):
    all_projects: bool
    config: Sequence[str]
    history_dir: str
    no_config: bool
    project: str
    yes: bool


class HistoryClearOptions(_HistoryClearOptionsOptional):
    pass


class _HistoryMigrateOptionsOptional(TypedDict, total=False):
    config: Sequence[str]
    history_dir: str
    no_config: bool


class HistoryMigrateOptions(_HistoryMigrateOptionsOptional):
    pass


class _HistoryPointersOptionsOptional(TypedDict, total=False):
    pass


class HistoryPointersOptions(_HistoryPointersOptionsOptional):
    file: str


class _HistoryReindexOptionsOptional(TypedDict, total=False):
    config: Sequence[str]
    history_dir: str
    no_config: bool


class HistoryReindexOptions(_HistoryReindexOptionsOptional):
    pass


class _DomainInitReportOptional(TypedDict, total=False):
    pass


class DomainInitReport(_DomainInitReportOptional):
    domain: str
    initialized: Literal[True]


DomainDeclarationBilling = Literal["api-key", "subscription"]


class _DomainDeclarationCacheInputCase1Optional(TypedDict, total=False):
    pass


class DomainDeclarationCacheInputCase1(_DomainDeclarationCacheInputCase1Optional):
    path_from: str


DomainDeclarationCacheInput = Union[str, DomainDeclarationCacheInputCase1]


class _DomainDeclarationExportCheckOptional(TypedDict, total=False):
    pass


class DomainDeclarationExportCheck(_DomainDeclarationExportCheckOptional):
    cache_inputs: list[DomainDeclarationCacheInput]
    cacheable: bool
    command: list[str]
    name: str
    timeout_secs: int


class _DomainDeclarationKeyringDeclarationOptional(TypedDict, total=False):
    pass


class DomainDeclarationKeyringDeclaration(_DomainDeclarationKeyringDeclarationOptional):
    account: str
    service: str


class _DomainDeclarationDomainKeyDeclarationCase0Optional(TypedDict, total=False):
    pass


class DomainDeclarationDomainKeyDeclarationCase0(
    _DomainDeclarationDomainKeyDeclarationCase0Optional
):
    keyring: DomainDeclarationKeyringDeclaration


class _DomainDeclarationDomainKeyDeclarationCase1Optional(TypedDict, total=False):
    pass


class DomainDeclarationDomainKeyDeclarationCase1(
    _DomainDeclarationDomainKeyDeclarationCase1Optional
):
    file: str


class _DomainDeclarationDomainKeyDeclarationCase2Optional(TypedDict, total=False):
    pass


class DomainDeclarationDomainKeyDeclarationCase2(
    _DomainDeclarationDomainKeyDeclarationCase2Optional
):
    file_from: str


DomainDeclarationDomainKeyDeclaration = Union[
    DomainDeclarationDomainKeyDeclarationCase0,
    DomainDeclarationDomainKeyDeclarationCase1,
    DomainDeclarationDomainKeyDeclarationCase2,
]


DomainDeclarationDomainNetwork = Union[Literal["none"], Literal["open"]]


class _DomainDeclarationOptional(TypedDict, total=False):
    files: list[str]
    harness_billing: dict[str, DomainDeclarationBilling]
    network: DomainDeclarationDomainNetwork | None
    skills: list[str]


class DomainDeclaration(_DomainDeclarationOptional):
    billing: DomainDeclarationBilling | None
    export: dict[str, list[DomainDeclarationExportCheck]]
    key: DomainDeclarationDomainKeyDeclaration
    protect: list[str]
    root: str | None
    root_from: str | None


ExportVerdictCheckOutcome = Union[Literal["pass", "fail"], Literal["error"]]


class _ExportVerdictCheckVerdictOptional(TypedDict, total=False):
    pass


class ExportVerdictCheckVerdict(_ExportVerdictCheckVerdictOptional):
    name: str
    verdict: ExportVerdictCheckOutcome


ExportVerdictExportOutcome = Literal["pass", "fail"]


class _ExportVerdictOptional(TypedDict, total=False):
    pass


class ExportVerdict(_ExportVerdictOptional):
    checks: list[ExportVerdictCheckVerdict]
    verdict: ExportVerdictExportOutcome


DomainAuditRecordAuditOutcome = Union[Literal["permitted"], Literal["refused"]]


class _DomainAuditRecordOptional(TypedDict, total=False):
    membership: str | None
    outcome: DomainAuditRecordAuditOutcome | None
    run_id: str | None
    session: str | None


class DomainAuditRecord(_DomainAuditRecordOptional):
    at: int
    pid: int
    reader: str
    ref: str


HistoryLookup = dict[str, Any]
RunReport = dict[str, Any]
RunStreamEnvelope = dict[str, Any]
HistoryRecord = dict[str, Any]
HistoryShowEntry = dict[str, Any]
IncompleteHistoryRun = dict[str, Any]
HistoryLine = dict[str, Any]
HistoryStreamEnvelope = dict[str, Any]
HarnessInfo = dict[str, Any]
Detection = dict[str, Any]
ConfigReport = dict[str, Any]
SyncReport = dict[str, Any]
UsageReport = dict[str, Any]
InterruptResponse = dict[str, Any]
CompactOutcome = dict[str, Any]
SessionContext = dict[str, Any]
HistoryClearReport = dict[str, Any]
HistoryMigrateReport = dict[str, Any]
HistoryPointers = dict[str, Any]
HistoryReindexReport = dict[str, Any]
