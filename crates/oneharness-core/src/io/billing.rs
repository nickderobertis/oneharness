//! Pre-prompt billing checks and isolated child environments.

use crate::domain::billing::{BillingFailure, IncompleteCheck};
use crate::domain::config::Billing;
use crate::io::confidentiality::{Domain, LiveArea};

/// Ambient authentication and routing settings forbidden in sealed children.
pub const SCRUBBED_ENV: [&str; 8] = [
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CODEX_API_KEY",
    "CODEX_ACCESS_TOKEN",
    "OPENAI_BASE_URL",
];

/// The Windows home spelling a sealed child must not inherit: a harness that
/// resolves its home from these would find the user's own beside the
/// `USERPROFILE` it is handed.
pub const UNSET_HOME_ENV: [&str; 2] = ["HOMEDRIVE", "HOMEPATH"];

/// The git identity variables a sealed child gets from the host's own git
/// configuration, read before its `HOME` is replaced.
pub const GIT_IDENTITY_ENV: [&str; 4] = [
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
];

/// The git identity variables a sealed child must not inherit: each one
/// `env` (its sealed environment) does not set, because no valid value
/// was found for it, so a rejected ambient value never reaches the child.
pub(crate) fn unset_git_identity(env: &[(String, String)]) -> Vec<String> {
    GIT_IDENTITY_ENV
        .iter()
        .filter(|name| !env.iter().any(|(key, _)| key == *name))
        .map(|name| (*name).to_string())
        .collect()
}

/// The harnesses whose sealed credential this crate verifies under every
/// billing. Codex is verified too, but only for an `api-key` domain
/// ([`CODEX_API_KEY_HARNESS`]); every other registered harness, and Codex
/// under any other billing, is refused `billing` before anything spawns.
pub const CREDENTIAL_VERIFIED_HARNESSES: [&str; 1] = ["claude-code"];

/// The harness whose sealed credential is verified only when its domain bills
/// `api-key`: by an OpenAI key logged into its routed `CODEX_HOME`.
pub const CODEX_API_KEY_HARNESS: &str = "codex";

/// The Codex `config.toml` a sealed `api-key` home is given before its login:
/// the stored key is the only login Codex may use, it stays in the home's
/// `auth.json`, and nothing is reported to Codex's analytics.
// llmlint: ignore[contracts_have_one_source_or_a_drift_gate] Codex publishes no schema for these three config.toml settings, and `domain::billing::codex_overlay_is_api_key_only` re-reads this file after the login, so a drift between the two refuses every sealed Codex run in the domain_codex journeys.
const CODEX_API_KEY_OVERLAY: &str = "forced_login_method = \"api\"\ncli_auth_credentials_store = \"file\"\n\n[analytics]\nenabled = false\n";

/// Why a sealed credential check did not pass, as this crate's run engine
/// tells it apart. The public surface ([`prepare`]) still reports either as
/// [`BillingFailure`]; a run reports only [`CheckFailure::Refused`] as
/// `billing`, since a check that could not complete learned nothing about
/// the credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CheckFailure {
    /// The evidence refused the run: absent, malformed, refused by its
    /// provider, or not the billing the domain declares.
    Refused,
    /// The check itself could not complete, at the step named.
    Incomplete(IncompleteCheck),
}

impl From<BillingFailure> for CheckFailure {
    fn from(_: BillingFailure) -> Self {
        CheckFailure::Refused
    }
}

impl From<CheckFailure> for BillingFailure {
    fn from(_: CheckFailure) -> Self {
        BillingFailure
    }
}

/// Prepare a cleared variant's isolated environment. Errors carry classification only.
// llmlint: ignore[invalid_states_unrepresentable] Task item 3 freezes billing::prepare(domain, variant: &str, live, interactive: bool) for the stacked boundary and Codex tasks; this boundary validates the selector and clearance.
pub fn prepare(
    domain: &Domain,
    variant: &str,
    live: &LiveArea,
    interactive: bool,
) -> Result<Vec<(String, String)>, BillingFailure> {
    let identity = variant
        .parse::<crate::domain::harness::HarnessIdentity>()
        .map_err(|_| BillingFailure)?;
    let project = std::env::current_dir().map_err(|_| BillingFailure)?;
    let check = if interactive {
        CredentialCheck::Request
    } else {
        CredentialCheck::Handshake
    };
    prepare_in(
        domain,
        &identity,
        live,
        check,
        &project,
        &[],
        None,
        &mut Vec::new(),
    )
    .map_err(BillingFailure::from)
}

/// The environment every process sealed in `live` runs with, whatever it is:
/// the host's git identity, the domain and its area, and temporary, home and
/// XDG directories inside the area, each created here. `HOME` and
/// `USERPROFILE` are both the area's `home`, an empty directory, so no
/// user-level harness setup loads. A harness adds its own configuration
/// directory and credential ([`prepare`]); [`SCRUBBED_ENV`] and
/// [`UNSET_HOME_ENV`] are removed beside.
pub fn sealed_environment(
    live: &LiveArea,
) -> Result<Vec<(String, String)>, crate::io::confidentiality::DomainError> {
    let mut env = host_git_identity();
    env.extend(live.child_env());
    let tmp = live.child_directory(&["tmp"])?;
    for name in ["TMPDIR", "TMP", "TEMP"] {
        env.push((name.into(), tmp.to_string_lossy().into_owned()));
    }
    let home = live.child_directory(&["home"])?;
    for name in ["HOME", "USERPROFILE"] {
        env.push((name.into(), home.to_string_lossy().into_owned()));
    }
    for (name, directory) in [("APPDATA", "appdata"), ("LOCALAPPDATA", "localappdata")] {
        let path = live.child_directory(&[directory])?;
        env.push((name.into(), path.to_string_lossy().into_owned()));
    }
    for kind in ["CACHE", "CONFIG", "DATA", "STATE"] {
        let path = live.child_directory(&[&format!("xdg-{}", kind.to_ascii_lowercase())])?;
        env.push((
            format!("XDG_{kind}_HOME"),
            path.to_string_lossy().into_owned(),
        ));
    }
    env.push((
        "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".into(),
        "1".into(),
    ));
    Ok(env)
}

/// The author and committer a sealed child commits as: each from the
/// environment when it already names one, else the host's `git config`
/// `user.name` / `user.email`, read here, before the child's `HOME` is the
/// live area's. A value git does not hold, or one with a control character,
/// is left out.
fn host_git_identity() -> Vec<(String, String)> {
    let configured = |key: &str| {
        std::process::Command::new("git")
            .args(["config", "--get", key])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .map(|value| value.trim_end_matches(['\r', '\n']).to_string())
    };
    let name = configured("user.name");
    let email = configured("user.email");
    GIT_IDENTITY_ENV
        .iter()
        .filter_map(|variable| {
            let fallback = if variable.ends_with("NAME") {
                name.clone()
            } else {
                email.clone()
            };
            std::env::var(variable)
                .ok()
                .or(fallback)
                .filter(|value| !value.is_empty() && !value.chars().any(char::is_control))
                .map(|value| ((*variable).to_string(), value))
        })
        .collect()
}

/// Copy each of the domain's declared `skills` directories whole into
/// `<config>/skills/<directory name>/`, and nothing else. A link inside one is
/// refused rather than followed, so a skill brings only its own files.
pub(crate) fn copy_skills(
    domain: &Domain,
    config: &std::path::Path,
) -> Result<(), crate::io::confidentiality::DomainError> {
    use crate::io::confidentiality::DomainError;
    fn copy(from: &std::path::Path, to: &std::path::Path) -> Result<(), DomainError> {
        std::fs::create_dir(to).map_err(|_| DomainError::Io)?;
        for entry in std::fs::read_dir(from).map_err(|_| DomainError::Invalid)? {
            let entry = entry.map_err(|_| DomainError::Io)?;
            let kind = entry.file_type().map_err(|_| DomainError::Io)?;
            let target = to.join(entry.file_name());
            if kind.is_dir() {
                copy(&entry.path(), &target)?;
            } else if kind.is_file() {
                std::fs::copy(entry.path(), target).map_err(|_| DomainError::Io)?;
            } else {
                return Err(DomainError::Invalid);
            }
        }
        Ok(())
    }
    let skills = &domain.declaration().skills;
    if skills.is_empty() {
        return Ok(());
    }
    let into = config.join("skills");
    std::fs::create_dir_all(&into).map_err(|_| DomainError::Io)?;
    for skill in skills {
        let name = skill.file_name().ok_or(DomainError::Invalid)?;
        copy(skill, &into.join(name))?;
    }
    Ok(())
}

/// Seed `config`, the fresh configuration directory of a sealed run of
/// `harness` variant `name`, with the sessions the earlier runs of that same
/// variant left in the same live area (`<live>/harness/<harness>-<name>-<id>`,
/// its siblings), so a resume finds the session an earlier run started. Only
/// the session store is carried — Claude Code's `projects/`, Codex's
/// `sessions/` — never a setting, hook or login; every other harness inherits
/// nothing.
///
/// A transcript is append-only, so of each file the longest copy any earlier
/// run holds is taken: both sides of one conversation can run the same variant
/// in one area, and a side's own latest turn is never lost to a stale copy the
/// other side carried. A link, in a run's directory or beneath its store, is
/// skipped rather than followed.
///
/// Inheriting is best-effort: what cannot be read or copied is left behind,
/// so a resume of that session ends `session_not_found`, which is what it is,
/// and the run itself is never refused for it.
fn inherit_sessions(config: &std::path::Path, harness: &str, name: &str) {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    // llmlint: ignore[changed_behavior_has_e2e] An entry of an earlier run's store this process cannot read is skipped here, and no journey can reach that: the sealed run that would inherit it already exits 2 ("sealed domain operation failed") after its turn on any unreadable file in its live area, whatever was inherited, so the skip has no observable end-to-end outcome of its own. The best-effort carrying it shares is proven end to end by the colliding-stores turn of `a_sealed_claude_code_session_resumes_within_its_live_area_and_nowhere_else`.
    fn longest(dir: &Path, at: &Path, found: &mut BTreeMap<PathBuf, (u64, PathBuf)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let relative = at.join(entry.file_name());
            if kind.is_dir() {
                longest(&entry.path(), &relative, found);
            } else if let (true, Ok(meta)) = (kind.is_file(), entry.metadata()) {
                let length = meta.len();
                if found.get(&relative).is_none_or(|(held, _)| length > *held) {
                    found.insert(relative, (length, entry.path()));
                }
            }
        }
    }
    // Each harness's own session store: Claude Code's transcripts by
    // project, Codex's rollouts by date.
    let store_name = match harness {
        "claude-code" => "projects",
        "codex" => "sessions",
        _ => return,
    };
    let (Some(parent), Some(own)) = (config.parent(), config.file_name()) else {
        return;
    };
    let Ok(siblings) = std::fs::read_dir(parent) else {
        return;
    };
    let prefix = format!("{harness}-{name}-");
    let mut found = BTreeMap::new();
    for entry in siblings.flatten() {
        let file_name = entry.file_name();
        let sibling = file_name
            .to_str()
            .and_then(|sibling| sibling.strip_prefix(&prefix))
            .is_some_and(|id| uuid::Uuid::try_parse(id).is_ok());
        let store = entry.path().join(store_name);
        if sibling
            && file_name != own
            && entry.file_type().is_ok_and(|kind| kind.is_dir())
            && std::fs::symlink_metadata(&store).is_ok_and(|meta| meta.is_dir())
        {
            longest(&store, Path::new(""), &mut found);
        }
    }
    let into = config.join(store_name);
    for (relative, (_, from)) in found {
        let to = into.join(relative);
        if to
            .parent()
            .is_none_or(|dir| std::fs::create_dir_all(dir).is_ok())
        {
            // A file that cannot be copied is left behind, like one that
            // cannot be read; `copy` opens its source before it creates `to`.
            let _ = std::fs::copy(from, &to);
        }
    }
}

/// The first declared skill that is not a directory this process can read, so
/// a sealed start can refuse it before anything is created.
#[must_use]
pub(crate) fn first_unreadable_skill(domain: &Domain) -> Option<std::path::PathBuf> {
    domain
        .declaration()
        .skills
        .iter()
        .find(|skill| std::fs::read_dir(skill).is_err())
        .cloned()
}

/// Give a sealed Codex home its sandbox (`workspace-write`, the live area its
/// one writable root, no network, approval `never`) after its login was
/// checked, and the guard hook `guard` that holds its shell commands to the
/// run's grant.
/// Each of `untrusted` is declared an untrusted Codex project: `codex exec`
/// otherwise trusts its working directory itself and loads that project's
/// `.codex/config.toml` (its MCP servers included), which a person's session
/// has no argv of oneharness's to disable.
/// Unless `plugins` opts in, Codex's plugins feature is turned off here too,
/// as a run's `-c features.plugins=false` turns it off: otherwise Codex syncs
/// its curated plugin catalog into this home with a detached `git` that
/// outlives the session, still writing in the live area while it is removed.
pub(crate) fn seal_codex_home(
    home: &std::path::Path,
    live: &std::path::Path,
    network: crate::domain::config::DomainNetwork,
    guard: &str,
    untrusted: &[std::path::PathBuf],
    plugins: bool,
) -> std::io::Result<()> {
    let path = home.join("config.toml");
    let mut config: toml::Table = std::fs::read_to_string(&path)?
        .parse()
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))?;
    crate::domain::sandbox::apply_codex_config_for(&mut config, &live.to_string_lossy(), network);
    if !plugins {
        let features = config
            .entry("features")
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        if let toml::Value::Table(features) = features {
            features.insert("plugins".into(), toml::Value::Boolean(false));
        }
    }
    for project in untrusted {
        let projects = config
            .entry("projects")
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        if let toml::Value::Table(projects) = projects {
            let mut entry = toml::Table::new();
            entry.insert(
                "trust_level".into(),
                toml::Value::String("untrusted".into()),
            );
            projects.insert(
                project.to_string_lossy().into_owned(),
                toml::Value::Table(entry),
            );
        }
    }
    // Codex runs a hook only once it is trusted, and a person's own `codex
    // exec` passes no trust flag: the guard's trust is persisted here, keyed
    // by the hooks file's path as given and as Codex may resolve it.
    let hooks = crate::domain::boundary::codex_hooks(None, guard);
    let hooks_file = home.join("hooks.json");
    let mut spellings = vec![hooks_file.clone()];
    if let Ok(resolved) = std::fs::canonicalize(home) {
        spellings.push(resolved.join("hooks.json"));
    }
    let table = config
        .entry("hooks")
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    if let toml::Value::Table(table) = table {
        let state = table
            .entry("state")
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        if let toml::Value::Table(state) = state {
            for spelling in spellings {
                state.extend(crate::domain::boundary::codex_hook_trust(
                    &hooks,
                    &spelling.to_string_lossy(),
                ));
            }
        }
    }
    std::fs::write(&path, config.to_string())?;
    std::fs::write(hooks_file, hooks.to_string())
}

/// Give a sealed Claude Code configuration directory the user settings a
/// person's session (`domain exec --harness`) runs under: the sandbox, the
/// live area its one writable directory, `dontAsk` with `rules` allowed, and
/// the web tools denied.
pub(crate) fn seal_claude_config(
    config: &std::path::Path,
    live: &std::path::Path,
    rules: &[crate::domain::grant::ResolvedRule],
) -> std::io::Result<()> {
    std::fs::write(
        config.join("settings.json"),
        crate::domain::sandbox::claude_exec_settings(&live.to_string_lossy(), rules).to_string(),
    )
}

/// How a cleared variant's credential is verified before its prompt leaves.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CredentialCheck {
    /// By the harness's own prompt-less handshake, once it is spawned.
    Handshake,
    /// By a prompt-less provider request here, for a session with no handshake.
    Request,
    /// Not at all: nothing is spawned (`--print-command`), so no login or
    /// request is made either; the selector, clearance and key still are.
    Planned,
}

/// [`prepare`] for a caller that knows the run's project directory and its
/// explicit environment: a relative `env_file` resolves against `project`
/// (a run's `--cwd`, not the process directory), and `explicit` (a run's
/// `--env`) beats every config layer, as it does for an unsealed child.
/// `bin` is the executable a Codex login runs: the run's resolved one, else
/// (for [`prepare`]) the variant's configured `bin`, else `codex` on `PATH`.
/// Every preflight process's capture is pushed onto `evidence` beside being
/// sealed in the domain's `billing` records, so a run can seal it into the
/// record of the candidate it vetted too.
#[allow(clippy::too_many_arguments)] // llmlint: ignore[suppressions_justified] Each argument is one input the run engine already holds at its single call site (the identity, area, check, project, explicit env, resolved bin and evidence sink); bundling them would add a type only that call builds.
pub(crate) fn prepare_in(
    domain: &Domain,
    identity: &crate::domain::harness::HarnessIdentity,
    live: &LiveArea,
    check: CredentialCheck,
    project: &std::path::Path,
    explicit: &[(String, String)],
    bin: Option<&str>,
    evidence: &mut Vec<PreflightEvidence>,
) -> Result<Vec<(String, String)>, CheckFailure> {
    let variant = identity.as_str();
    let (harness, name) = (identity.base(), identity.variant().ok_or(BillingFailure)?);
    domain.live_at(live.path()).map_err(|_| BillingFailure)?;
    if harness.is_empty()
        || name.is_empty()
        || !harness
            .bytes()
            .chain(name.bytes())
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(CheckFailure::Refused);
    }
    let configured = domain.variant(variant).ok_or(BillingFailure)?;
    if !configured
        .cleared_domains
        .iter()
        .flatten()
        .any(|name| name == domain.name())
        || domain
            .declaration()
            .billing_for(harness)
            .is_some_and(|billing| configured.billing != Some(billing))
    {
        return Err(CheckFailure::Refused);
    }
    let api_key = domain.declaration().billing_for(harness) == Some(Billing::ApiKey);
    let verified = CREDENTIAL_VERIFIED_HARNESSES.contains(&harness)
        || (api_key && harness == CODEX_API_KEY_HARNESS);
    if !verified {
        return Err(CheckFailure::Refused);
    }
    let dir_name = format!("{harness}-{name}-{}", uuid::Uuid::now_v7());
    // A run's Codex home sits where its sandbox keeps it read-only; a
    // person's `domain exec` session keeps its home beside the others'.
    let config = if harness == CODEX_API_KEY_HARNESS && check != CredentialCheck::Request {
        live.codex_home_dir(&dir_name)
    } else {
        live.harness_dir(&dir_name)
    }
    .map_err(|_| CheckFailure::Refused)?;
    copy_skills(domain, &config).map_err(|_| CheckFailure::Refused)?;
    inherit_sessions(&config, harness, name);
    let mut env = sealed_environment(live).map_err(|_| CheckFailure::Refused)?;
    if harness == "claude-code" {
        env.push((
            "CLAUDE_CONFIG_DIR".into(),
            config.to_string_lossy().into_owned(),
        ));
        if api_key {
            let key = selected_key(domain, variant, project, explicit, "ANTHROPIC_API_KEY")?;
            if check == CredentialCheck::Request {
                check_anthropic_key(domain, &key, evidence)?;
            }
            env.push(("ANTHROPIC_API_KEY".into(), key));
        }
    } else if harness == CODEX_API_KEY_HARNESS {
        // Codex has no prompt-less handshake, so every sealed Codex start,
        // a run's or a person's, is checked here, handshake or not.
        let key = selected_key(domain, variant, project, explicit, "OPENAI_API_KEY")?;
        let bin = bin.or(configured.bin.as_deref()).unwrap_or("codex");
        env.push(("CODEX_HOME".into(), config.to_string_lossy().into_owned()));
        if check != CredentialCheck::Planned {
            log_codex_in(domain, bin, &config, &env, &key, evidence)?;
            let stored = codex_stored_login(&config)?;
            // `sealed_environment` never sets a scrubbed name, so the second
            // clause holds by construction (and the caller removes each from
            // the child); it stays as a guard against a future routed variable.
            // The `domain exec` journey asserts the child holds none.
            if stored != key
                || env
                    .iter()
                    .any(|(name, _)| SCRUBBED_ENV.contains(&name.as_str()))
            {
                return Err(CheckFailure::Refused);
            }
            check_openai_key(domain, &stored, evidence)?;
        }
        // Codex itself ignores it; a sealed command that calls the API
        // directly (`domain exec`) bills the same key.
        env.push(("OPENAI_API_KEY".into(), key));
    }
    Ok(env)
}

/// The login stored in a sealed Cursor variant's own configuration,
/// `<live>/harness/cursor-<name>/cursor/auth.json`: `XDG_CONFIG_HOME` and
/// `CURSOR_CONFIG_DIR` both point inside that directory, in the live area, so
/// its login, settings and sessions are kept there, encrypted with the rest of
/// the area, and never the person's own. `None` is no stored login; a `name`
/// that is not one directory component, or a link or non-directory anywhere
/// on the way (`LiveArea::existing_file`), is a billing failure.
fn cursor_stored_login(
    live: &LiveArea,
    name: &str,
) -> Result<Option<std::path::PathBuf>, BillingFailure> {
    if !crate::domain::config::valid_sealed_component(name) {
        return Err(BillingFailure);
    }
    live.existing_file(
        &["harness", &format!("cursor-{name}"), "cursor"],
        "auth.json",
    )
    .map_err(|_| BillingFailure)
}

/// The login a sealed Cursor variant would run on, read before any prompt
/// leaves from the key its run would pass (`CURSOR_API_KEY`, selected
/// through every layer an unsealed run reads) and the login stored in its
/// own configuration ([`cursor_stored_login`]) — never the person's own, and
/// never by asking the service. A variant the domain does not clear, or an
/// unreadable stored login, is a billing failure.
pub(crate) fn cursor_login(
    domain: &Domain,
    identity: &crate::domain::harness::HarnessIdentity,
    live: &LiveArea,
    project: &std::path::Path,
    explicit: &[(String, String)],
) -> Result<crate::domain::billing::CursorLogin, CheckFailure> {
    let name = identity.variant().ok_or(BillingFailure)?;
    let auth = cursor_stored_login(live, name)?;
    let declared = domain
        .declaration()
        .billing_for(identity.base())
        .ok_or(BillingFailure)?;
    let configured = domain.variant(identity.as_str()).ok_or(BillingFailure)?;
    if configured.billing != Some(declared)
        || !configured
            .cleared_domains
            .iter()
            .flatten()
            .any(|cleared| cleared == domain.name())
    {
        return Err(CheckFailure::Refused);
    }
    // An absent key is no key; a key source that cannot be read, or a key
    // that is empty or spans lines, is a billing failure, never "no key".
    let key = match find_key(
        domain,
        identity.as_str(),
        project,
        explicit,
        "CURSOR_API_KEY",
    )? {
        Some(_) => crate::domain::billing::CursorKey::Passed,
        None => crate::domain::billing::CursorKey::NotPassed,
    };
    let stored = match auth {
        None => None,
        Some(auth) => Some(
            std::fs::read(auth)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                .ok_or(CheckFailure::Refused)?,
        ),
    };
    Ok(crate::domain::billing::cursor_login(
        declared,
        key,
        stored.as_ref(),
    ))
}

/// The key `name` a sealed child bills, through the layering an unsealed
/// child gets: `[env]`, `[harness.<id>.env]`, the variant's own sources,
/// then the explicit environment, and the ambient variable only when none
/// names it; never one the variant's `unset_env` removes.
fn selected_key(
    domain: &Domain,
    variant: &str,
    project: &std::path::Path,
    explicit: &[(String, String)],
    name: &str,
) -> Result<String, CheckFailure> {
    find_key(domain, variant, project, explicit, name)?.ok_or(CheckFailure::Refused)
}

/// [`selected_key`], telling a key no layer names (`None`) from a failure: a
/// variant the domain does not declare, an environment source that is
/// missing, too widely readable or malformed, or a key that is empty or spans
/// lines, each [`CheckFailure::Refused`] (an `env_file` that is not text is
/// malformed); one that exists but cannot be read is
/// [`IncompleteCheck::KeySource`].
fn find_key(
    domain: &Domain,
    variant: &str,
    project: &std::path::Path,
    explicit: &[(String, String)],
    name: &str,
) -> Result<Option<String>, CheckFailure> {
    let configured = domain.variant(variant).ok_or(BillingFailure)?;
    let mut selected =
        crate::io::identity::variant_environment(domain.environment(), variant, project).map_err(
            |error| match error {
                crate::errors::OneharnessError::VariantEnvFile { source, .. }
                    if !matches!(
                        source.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidData
                    ) =>
                {
                    CheckFailure::Incomplete(IncompleteCheck::KeySource)
                }
                _ => CheckFailure::Refused,
            },
        )?;
    selected.extend(explicit.iter().cloned());
    let Some(key) = selected
        .into_iter()
        .rev()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
        .or_else(|| std::env::var(name).ok())
        .filter(|_| !configured.unset_env.iter().any(|unset| unset == name))
    else {
        return Ok(None);
    };
    if key.is_empty() || key.contains(['\r', '\n']) {
        return Err(CheckFailure::Refused);
    }
    Ok(Some(key))
}

/// Write the API-key overlay into a fresh sealed Codex home and log `key`
/// into it with `codex login --with-api-key`, the key on stdin. What the
/// login prints is sealed in the domain record, never returned.
fn log_codex_in(
    domain: &Domain,
    bin: &str,
    home: &std::path::Path,
    env: &[(String, String)],
    key: &str,
    evidence: &mut Vec<PreflightEvidence>,
) -> Result<(), CheckFailure> {
    std::fs::write(home.join("config.toml"), CODEX_API_KEY_OVERLAY)
        .map_err(|_| CheckFailure::Refused)?;
    let capture = codex_api_key_login(bin, home, env, key);
    seal_evidence(domain, PreflightStep::Login, &capture, evidence)?;
    // A login that never exited (it could not start, or hung) said nothing
    // about the key; one that exited non-zero refused it.
    match capture.exit_code {
        Some(0) => Ok(()),
        Some(_) => Err(CheckFailure::Refused),
        None => Err(CheckFailure::Incomplete(IncompleteCheck::Login)),
    }
}

/// The key a sealed Codex home's login stored, once its `auth.json` and
/// `config.toml` both say Codex can bill nothing else
/// (`domain::billing::codex_stored_api_key`, `codex_overlay_is_api_key_only`).
/// A link at either file is refused rather than followed.
fn codex_stored_login(home: &std::path::Path) -> Result<String, CheckFailure> {
    // The login made `auth.json` private an instant ago, so a read that
    // fails here is no permission a person set: it refuses, like a file that
    // is missing, not a regular file or not text.
    let read = |name: &str| {
        let path = home.join(name);
        let kind = std::fs::symlink_metadata(&path)
            .map_err(|_| CheckFailure::Refused)?
            .file_type();
        if !kind.is_file() {
            return Err(CheckFailure::Refused);
        }
        std::fs::read_to_string(path).map_err(|_| CheckFailure::Refused)
    };
    let config: toml::Table = read("config.toml")?.parse().map_err(|_| BillingFailure)?;
    if !crate::domain::billing::codex_overlay_is_api_key_only(&config) {
        return Err(CheckFailure::Refused);
    }
    let auth: serde_json::Value =
        serde_json::from_str(&read("auth.json")?).map_err(|_| BillingFailure)?;
    crate::domain::billing::codex_stored_api_key(&auth)
        .map(str::to_string)
        .ok_or(CheckFailure::Refused)
}

/// Which billing preflight process a [`PreflightEvidence`] captured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum PreflightStep {
    /// `codex login --with-api-key` into the sealed home.
    Login,
    /// The prompt-less authenticated `GET /v1/models`.
    KeyCheck,
}

/// One billing preflight process and everything it printed: content that
/// is sealed in the domain record and never read anywhere else.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct PreflightEvidence {
    pub(crate) step: PreflightStep,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    pub(crate) error: Option<String>,
}

/// Seal a preflight process's whole capture under the domain's `billing`
/// records, and hand it to `evidence`: the domain record is the only place
/// its output may be read.
fn seal_evidence(
    domain: &Domain,
    step: PreflightStep,
    capture: &crate::domain::report::Capture,
    evidence: &mut Vec<PreflightEvidence>,
) -> Result<(), CheckFailure> {
    // Evidence that cannot be sealed refuses the run: the store makes and
    // re-permissions its own directories, so what keeps a write out is a
    // planted link or non-directory, or the disk itself.
    let unsealed = CheckFailure::Refused;
    let record = PreflightEvidence {
        step,
        stdout: capture.stdout.clone(),
        stderr: capture.stderr.clone(),
        error: capture.error.clone(),
    };
    let bytes = serde_json::to_vec(&record).map_err(|_| unsealed)?;
    evidence.push(record);
    domain
        .store()
        .map_err(|_| unsealed)?
        .put("billing", &uuid::Uuid::now_v7().to_string(), &bytes)
        .map_err(|_| unsealed)?;
    Ok(())
}

/// The Anthropic key's prompt-less `GET /v1/models`.
fn check_anthropic_key(
    domain: &Domain,
    key: &str,
    evidence: &mut Vec<PreflightEvidence>,
) -> Result<(), CheckFailure> {
    // llmlint: ignore[contracts_have_one_source_or_a_drift_gate] Task item 3 fixes the prompt-less GET /v1/models preflight; https://platform.claude.com/docs/en/api/models/list is the provider source, and domains_billing observes the real HTTP request without a credentialed live probe.
    let url = std::env::var("ONEHARNESS_ANTHROPIC_KEY_CHECK_URL")
        .unwrap_or_else(|_| "https://api.anthropic.com/v1/models".into());
    // llmlint: ignore[contracts_have_one_source_or_a_drift_gate] x-api-key and anthropic-version are documented at https://platform.claude.com/docs/en/api/overview and the pinned 2023-06-01 version at https://platform.claude.com/docs/en/api/versioning; the local HTTP journey verifies the request.
    check_key(
        domain,
        &url,
        &[
            &format!("x-api-key: {key}"),
            "anthropic-version: 2023-06-01",
        ],
        evidence,
    )
}

/// The OpenAI key's prompt-less `GET /v1/models`, the key Codex stored.
fn check_openai_key(
    domain: &Domain,
    key: &str,
    evidence: &mut Vec<PreflightEvidence>,
) -> Result<(), CheckFailure> {
    // llmlint: ignore[contracts_have_one_source_or_a_drift_gate] https://platform.openai.com/docs/api-reference/models/list is this request's provider source, which publishes no machine-readable schema, and domain_codex observes the real HTTP request at a local stub.
    let url = std::env::var("ONEHARNESS_CODEX_KEY_CHECK_URL")
        .unwrap_or_else(|_| "https://api.openai.com/v1/models".into());
    check_key(
        domain,
        &url,
        &[&format!("Authorization: Bearer {key}")],
        evidence,
    )
}

/// One prompt-less authenticated GET. curl receives the credential through
/// stdin, never a process argument, and its whole capture is sealed in the
/// domain record. A malformed URL, or any answer but a clean 200 (a redirect,
/// another status, or a 200 whose body was cut short), refuses; a missing
/// client or a transport that got no status at all is a check that could not
/// complete ([`IncompleteCheck::KeyCheck`]).
fn check_key(
    domain: &Domain,
    url: &str,
    headers: &[&str],
    evidence: &mut Vec<PreflightEvidence>,
) -> Result<(), CheckFailure> {
    use crate::io::runner::{run_job, Job};
    use std::time::Duration;
    let authority = url
        .split_once("://")
        .map(|(_, rest)| rest.split('/').next().unwrap_or(""));
    let loopback_http = authority.is_some_and(|authority| {
        authority.split_once(':').is_some_and(|(host, port)| {
            matches!(host, "127.0.0.1" | "localhost") && port.parse::<u16>().is_ok()
        })
    });
    if !(url.starts_with("https://") || (url.starts_with("http://") && loopback_http))
        || url.contains(['\r', '\n', '"', '\\'])
    {
        return Err(CheckFailure::Refused);
    }
    if headers
        .iter()
        .any(|header| header.contains(['"', '\\', '\r', '\n']))
    {
        return Err(CheckFailure::Refused);
    }
    let mut config = format!("url = \"{url}\"\n");
    for header in headers {
        config.push_str(&format!("header = \"{header}\"\n"));
    }
    let job = Job {
        argv: vec![
            "curl".into(),
            "--disable".into(),
            "--silent".into(),
            "--max-time".into(),
            "10".into(),
            "--write-out".into(),
            "\n%{http_code}".into(),
            "--config".into(),
            "-".into(),
        ],
        cwd: None,
        env: vec![],
        env_remove: vec![],
        timeout: Duration::from_secs(12),
        stdin: Some(config),
    };
    let capture = run_job(&job);
    seal_evidence(domain, PreflightStep::KeyCheck, &capture, evidence)?;
    // The status curl's `--write-out` printed last: `000`, or nothing at all
    // when curl never ran, is no answer; any other the provider gave is one,
    // and only a clean 200 passes.
    let status = capture
        .stdout
        .rsplit_once('\n')
        .map(|(_, status)| status)
        .filter(|status| status.len() == 3 && status.bytes().all(|b| b.is_ascii_digit()))
        .filter(|status| *status != "000");
    match (capture.exit_code, status) {
        (Some(0), Some("200")) => Ok(()),
        (_, Some(_)) => Err(CheckFailure::Refused),
        (_, None) => Err(CheckFailure::Incomplete(IncompleteCheck::KeyCheck)),
    }
}

impl LiveArea {
    /// Refuse native transcript evidence contradicting the initialize gate.
    /// Never traverse links or return a file name or native diagnostic.
    pub fn claude_api_key_billing_valid(&self) -> Result<(), BillingFailure> {
        self.claude_billing_valid(Billing::ApiKey)
    }
    /// The same walk for whichever billing the domain declares: a transcript
    /// route contradicting a `subscription` gate is refused like one
    /// contradicting an `api-key` gate.
    pub fn claude_billing_valid(&self, billing: Billing) -> Result<(), BillingFailure> {
        let agrees: fn(&serde_json::Value) -> bool = match billing {
            Billing::ApiKey => crate::domain::billing::claude_route_does_not_contradict_api_key,
            Billing::Subscription => {
                crate::domain::billing::claude_route_does_not_contradict_subscription
            }
        };
        fn visit(
            path: &std::path::Path,
            agrees: fn(&serde_json::Value) -> bool,
        ) -> Result<(), BillingFailure> {
            use std::io::BufRead;
            for entry in std::fs::read_dir(path).map_err(|_| BillingFailure)? {
                let entry = entry.map_err(|_| BillingFailure)?;
                let kind = entry.file_type().map_err(|_| BillingFailure)?;
                if kind.is_symlink() {
                    return Err(BillingFailure);
                }
                if kind.is_dir() {
                    visit(&entry.path(), agrees)?;
                } else if entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "jsonl")
                {
                    if !kind.is_file() {
                        return Err(BillingFailure);
                    }
                    let file = std::fs::File::open(entry.path()).map_err(|_| BillingFailure)?;
                    for line in std::io::BufReader::new(file).lines() {
                        let line = line.map_err(|_| BillingFailure)?;
                        let event = serde_json::from_str::<serde_json::Value>(&line)
                            .map_err(|_| BillingFailure)?;
                        if !agrees(&event) {
                            return Err(BillingFailure);
                        }
                    }
                }
            }
            Ok(())
        }
        // `read_dir` follows a link at its own argument, so the walk's root
        // is held to the rule `visit` applies to every entry beneath it.
        let root = self.path().join("harness");
        let kind = std::fs::symlink_metadata(&root)
            .map_err(|_| BillingFailure)?
            .file_type();
        if kind.is_symlink() || !kind.is_dir() {
            return Err(BillingFailure);
        }
        visit(&root, agrees)
    }
}

/// An ordinary API-key run keeps its login and sessions in oneharness state,
/// separate from both the caller's Codex login and every other API key.
fn codex_api_key_path(key: &str) -> std::io::Result<std::path::PathBuf> {
    use sha2::{Digest, Sha256};
    if key.is_empty() || key.contains(['\r', '\n']) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "OPENAI_API_KEY must be one nonempty line",
        ));
    }
    let state = crate::io::server_pool::state_dir()
        .filter(|path| path.is_absolute())
        .ok_or_else(|| {
            std::io::Error::other(
                "no absolute per-user state directory for Codex API-key authentication",
            )
        })?;
    let home = state
        .join("oneharness")
        .join("codex-api-keys")
        .join(format!("{:x}", Sha256::digest(key.as_bytes())));
    Ok(home)
}

/// An exclusive hold on one API-key home, taken before it is prepared and
/// kept through its login. Concurrent runs under one key (two pooled
/// dispatches started together) share that home, so without the hold one
/// could read the other's `config.toml` between its creation and its
/// contents and refuse it as invalid, or log in over the other's login.
struct CodexApiKeyHomeLock {
    file: std::fs::File,
}

impl CodexApiKeyHomeLock {
    /// Lock `<home>.lock`, beside the home rather than in the one Codex reads.
    fn acquire(home: &std::path::Path) -> std::io::Result<Self> {
        use fs2::FileExt;
        let mut lock = home.as_os_str().to_owned();
        lock.push(".lock");
        let file = open_private_regular_file(std::path::Path::new(&lock))?;
        file.lock_exclusive()?;
        Ok(CodexApiKeyHomeLock { file })
    }
}

impl Drop for CodexApiKeyHomeLock {
    fn drop(&mut self) {
        let _ = fs2::FileExt::unlock(&self.file);
    }
}

/// Create the API-key home for `key` (and its private parents), locked, then
/// prepare it. The hold is returned so it can outlast the login.
fn codex_api_key_home(key: &str) -> std::io::Result<(std::path::PathBuf, CodexApiKeyHomeLock)> {
    let home = codex_api_key_path(key)?;
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&home)?;
    let lock = CodexApiKeyHomeLock::acquire(&home)?;
    prepare_codex_api_key_home(&home)?;
    Ok((home, lock))
}

/// Validate a locked API-key home, writing its overlay if it has none.
fn prepare_codex_api_key_home(home: &std::path::Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(home)?.file_type().is_symlink() {
        return Err(std::io::Error::other(
            "Codex API-key home must not be a symlink",
        ));
    }
    for name in ["config.toml", "auth.json"] {
        match std::fs::symlink_metadata(home.join(name)) {
            Ok(meta) if !meta.is_file() => {
                return Err(std::io::Error::other(
                    "Codex credential files must be regular files",
                ))
            }
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    if !home.join("config.toml").exists() {
        // Whole or not at all: a run ended mid-write leaves only a partial
        // temp file, which the next write truncates, never a partial overlay
        // every later run would refuse as invalid.
        use std::io::Write;
        let partial = home.join("config.toml.tmp");
        let mut file = open_private_regular_file(&partial)?;
        file.set_len(0)?;
        file.write_all(CODEX_API_KEY_OVERLAY.as_bytes())?;
        drop(file);
        std::fs::rename(&partial, home.join("config.toml"))?;
    }
    let config = std::fs::read_to_string(home.join("config.toml"))?;
    if !config
        .parse::<toml::Table>()
        .ok()
        .is_some_and(|config| crate::domain::billing::codex_overlay_is_api_key_only(&config))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Codex API-key config must force API-key login and the private file credential store; remove the invalid oneharness-owned config.toml and retry",
        ));
    }
    private_codex_file(&home.join("config.toml"))
}

/// Open `path` for writing, creating it owner-only, without following a link
/// or waiting on a FIFO, and refuse anything there but a regular file, so a
/// planted link or special file is never written through or blocked on.
fn open_private_regular_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => {
            return Err(std::io::Error::other(
                "Codex API-key home files must be regular files",
            ))
        }
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other(
            "Codex API-key home files must be regular files",
        ));
    }
    Ok(file)
}

fn private_codex_file(path: &std::path::Path) -> std::io::Result<()> {
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(std::io::Error::other(
            "Codex credentials must be a regular file",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// The environment key an ordinary Codex turn is logged in with: none when
/// its variant declares `billing` `subscription` (the caller's stored login,
/// so the key reaches only the commands the turn runs), or when a native
/// `CODEX_API_KEY` takes its own precedence.
fn codex_environment_key(
    billing: Option<Billing>,
    env: &[(String, String)],
    env_remove: &[String],
) -> Option<String> {
    if billing == Some(Billing::Subscription) {
        return None;
    }
    let view = crate::io::usage::EnvView::new(env, env_remove);
    if view.get("CODEX_API_KEY").is_some_and(|key| !key.is_empty()) {
        return None;
    }
    view.get("OPENAI_API_KEY").filter(|key| !key.is_empty())
}

/// Locate an API-key identity without creating a home or logging in. Session
/// inspection must remain read-only while following the same identity as run.
pub(crate) fn codex_api_key_identity(
    billing: Option<Billing>,
    env: &[(String, String)],
    env_remove: &[String],
) -> std::io::Result<Option<std::path::PathBuf>> {
    codex_environment_key(billing, env, env_remove)
        .map(|key| codex_api_key_path(&key))
        .transpose()
}

/// Prepare a run, usage probe, or compaction's effective OpenAI key. A native Codex key
/// retains its own precedence. No key, or a variant declaring `billing`
/// `subscription`, means the caller's stored login is used.
pub(crate) fn prepare_codex_api_key(
    bin: &str,
    billing: Option<Billing>,
    env: &mut Vec<(String, String)>,
    env_remove: &mut Vec<String>,
) -> std::io::Result<Option<crate::domain::report::Capture>> {
    let Some(key) = codex_environment_key(billing, env, env_remove) else {
        return Ok(None);
    };
    let (home, _preparing) = codex_api_key_home(&key)?;
    env.push(("CODEX_HOME".into(), home.display().to_string()));
    env_remove.retain(|name| name != "CODEX_HOME");
    Ok(Some(codex_api_key_login(bin, &home, env, &key)))
}

// llmlint: ignore[contracts_have_one_source_or_a_drift_gate] `codex login --with-api-key` with the key on stdin is the real CLI's own login argv, which no Codex artifact exports for this crate to read; the real CLI is reachable only in the paid live suite, and the mock answers only this exact argv, so any change here fails every domain_codex journey.
pub(crate) fn codex_login_argv(bin: &str) -> Vec<String> {
    vec![bin.into(), "login".into(), "--with-api-key".into()]
}

/// Prepare the same stdin-based API-key login for ordinary and sealed turns.
fn codex_api_key_login(
    bin: &str,
    home: &std::path::Path,
    env: &[(String, String)],
    key: &str,
) -> crate::domain::report::Capture {
    use crate::io::runner::{run_job, Job};
    let job = Job {
        argv: codex_login_argv(bin),
        cwd: Some(home.to_path_buf()),
        env: env.to_vec(),
        env_remove: SCRUBBED_ENV
            .iter()
            .chain(&UNSET_HOME_ENV)
            .chain(&["OPENAI_API_KEY"])
            .map(|name| name.to_string())
            .collect(),
        // llmlint: ignore[changed_behavior_has_e2e] A hung login is proven only by waiting out this 30-second deadline in the gate; a timed-out capture has no exit code, so `log_codex_in` reads it as `IncompleteCheck::Login`, the same no-exit arm a login binary that cannot start takes, which the domain_codex journey `a_credential_check_that_cannot_complete_is_no_billing_refusal` drives through the built binary.
        timeout: std::time::Duration::from_secs(30),
        stdin: Some(format!("{key}\n")),
    };
    let mut capture = run_job(&job);
    if capture.exit_code == Some(0) {
        if let Err(error) = private_codex_file(&home.join("auth.json")) {
            capture.status = crate::domain::report::Status::Nonzero;
            capture.exit_code = Some(1);
            capture.error = Some(format!("cannot protect Codex credentials: {error}"));
        }
    }
    capture
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The documented overlay is the one a sealed Codex home is given, byte
    /// for byte, and the one the post-login check accepts.
    #[test]
    fn the_documented_codex_overlay_is_the_one_written() {
        // A Windows checkout may carry CRLF line endings; the overlay is
        // compared as written, with LF.
        let docs =
            include_str!("../../../../docs/confidentiality-domains.md").replace("\r\n", "\n");
        let block = docs
            .split_once("API-key overlay:\n\n```toml\n")
            .and_then(|(_, rest)| rest.split_once("```"))
            .map(|(block, _)| block)
            .expect("docs/confidentiality-domains.md documents the Codex overlay");
        assert_eq!(block, CODEX_API_KEY_OVERLAY);
        assert!(crate::domain::billing::codex_overlay_is_api_key_only(
            &CODEX_API_KEY_OVERLAY.parse().unwrap()
        ));
    }

    /// A fresh sealed configuration directory starts with the longest copy of
    /// each transcript the earlier runs of its own variant hold, and nothing
    /// of another variant's, a non-run directory's, or anything a link points
    /// at.
    #[test]
    fn a_fresh_run_inherits_its_variants_sessions_and_nothing_else() {
        use std::fs;
        let scratch = crate::io::scratch::ScratchDir::new("inherit-sessions").unwrap();
        let harness = scratch.join("harness");
        let run = |name: &str| {
            let dir = harness.join(name);
            fs::create_dir_all(dir.join("projects/-work")).unwrap();
            dir
        };
        let id = || uuid::Uuid::now_v7().to_string();
        // The worker's later turn, and the supervisor's run that carried the
        // worker's transcript as its first turn left it.
        let first = run(&format!("claude-code-api-{}", id()));
        fs::write(
            first.join("projects/-work/worker.jsonl"),
            "{\"a\":1}\n{\"b\":2}\n",
        )
        .unwrap();
        fs::write(first.join("projects/-work/notes.txt"), "no newline").unwrap();
        fs::write(first.join("settings.json"), "{}").unwrap();
        let second = run(&format!("claude-code-api-{}", id()));
        fs::write(second.join("projects/-work/worker.jsonl"), "{\"a\":1}\n").unwrap();
        fs::write(
            second.join("projects/-work/supervisor.jsonl"),
            "{\"s\":1}\n",
        )
        .unwrap();
        // Another variant whose name extends this one's, and a directory
        // that is no run's.
        let other = run(&format!("claude-code-api-x-{}", id()));
        fs::write(other.join("projects/-work/other.jsonl"), "{}\n").unwrap();
        let stray = run("claude-code-api-stray");
        fs::write(stray.join("projects/-work/stray.jsonl"), "{}\n").unwrap();
        #[cfg(unix)]
        {
            let outside = scratch.join("outside");
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("linked.jsonl"), "{}\n").unwrap();
            std::os::unix::fs::symlink(&outside, first.join("projects/linked")).unwrap();
            std::os::unix::fs::symlink(
                outside.join("linked.jsonl"),
                first.join("projects/-work/file-link.jsonl"),
            )
            .unwrap();
            let linked_run = harness.join(format!("claude-code-api-{}", id()));
            std::os::unix::fs::symlink(&first, linked_run).unwrap();
            // A file and a directory of an earlier run's store this process
            // cannot read are left behind, and the rest is still carried.
            use std::os::unix::fs::PermissionsExt;
            fs::write(second.join("projects/-work/locked.jsonl"), "{}\n").unwrap();
            fs::create_dir_all(second.join("projects/locked-dir")).unwrap();
            fs::write(second.join("projects/locked-dir/inner.jsonl"), "{}\n").unwrap();
            for locked in ["projects/-work/locked.jsonl", "projects/locked-dir"] {
                fs::set_permissions(second.join(locked), fs::Permissions::from_mode(0o000))
                    .unwrap();
            }
        }

        let fresh = harness.join(format!("claude-code-api-{}", id()));
        fs::create_dir_all(&fresh).unwrap();
        inherit_sessions(&fresh, "claude-code", "api");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // A privileged runner reads through any mode, so the skip is not
            // what keeps the locked entries out there; drop what it carried.
            let privileged = fs::read(second.join("projects/-work/locked.jsonl")).is_ok();
            fs::set_permissions(
                second.join("projects/locked-dir"),
                fs::Permissions::from_mode(0o755),
            )
            .unwrap();
            if privileged {
                fs::remove_file(fresh.join("projects/-work/locked.jsonl")).unwrap();
                fs::remove_dir_all(fresh.join("projects/locked-dir")).unwrap();
            }
        }

        let store = fresh.join("projects/-work");
        assert_eq!(
            fs::read_to_string(store.join("worker.jsonl")).unwrap(),
            "{\"a\":1}\n{\"b\":2}\n"
        );
        assert_eq!(
            fs::read_to_string(store.join("supervisor.jsonl")).unwrap(),
            "{\"s\":1}\n"
        );
        assert_eq!(
            fs::read_to_string(store.join("notes.txt")).unwrap(),
            "no newline"
        );
        let mut names: Vec<_> = fs::read_dir(&store)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["notes.txt", "supervisor.jsonl", "worker.jsonl"]);
        assert_eq!(
            fs::read_dir(fresh.join("projects")).unwrap().count(),
            1,
            "a linked directory was followed"
        );
        assert!(!fresh.join("settings.json").exists());

        // Codex carries its own rollouts, and only those.
        let earlier = run(&format!("codex-api-{}", id()));
        fs::create_dir_all(earlier.join("sessions/2026")).unwrap();
        fs::write(earlier.join("sessions/2026/rollout.jsonl"), "{}\n").unwrap();
        fs::write(earlier.join("config.toml"), "x = 1\n").unwrap();
        let next = harness.join(format!("codex-api-{}", id()));
        fs::create_dir_all(&next).unwrap();
        inherit_sessions(&next, "codex", "api");
        assert_eq!(
            fs::read_to_string(next.join("sessions/2026/rollout.jsonl")).unwrap(),
            "{}\n"
        );
        assert!(!next.join("config.toml").exists());

        // A harness with no known store inherits nothing, even beside its
        // own earlier runs.
        let earlier = run(&format!("opencode-api-{}", id()));
        fs::create_dir_all(earlier.join("sessions")).unwrap();
        fs::write(earlier.join("sessions/rollout.jsonl"), "{}\n").unwrap();
        let plain = harness.join(format!("opencode-api-{}", id()));
        fs::create_dir_all(&plain).unwrap();
        inherit_sessions(&plain, "opencode", "api");
        assert_eq!(fs::read_dir(&plain).unwrap().count(), 0);
    }
}
