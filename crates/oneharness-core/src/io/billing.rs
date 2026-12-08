//! Pre-prompt billing checks and isolated child environments.

use crate::domain::billing::BillingFailure;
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

/// The harnesses whose sealed credential this crate verifies. Every other
/// registered harness is refused `billing` before anything spawns, whatever
/// its domain bills: Codex among them, until its own check lands.
pub const CREDENTIAL_VERIFIED_HARNESSES: [&str; 1] = ["claude-code"];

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
    prepare_in(domain, &identity, live, check, &project, &[])
}

/// The environment every process sealed in `live` runs with, whatever it is:
/// the domain and its area, and temporary, home and XDG directories inside
/// the area, each created here. A harness adds its own configuration
/// directory and credential ([`prepare`]); [`SCRUBBED_ENV`] is removed beside.
pub fn sealed_environment(
    live: &LiveArea,
) -> Result<Vec<(String, String)>, crate::io::confidentiality::DomainError> {
    let mut env = live.child_env();
    let tmp = live.child_directory(&["tmp"])?;
    for name in ["TMPDIR", "TMP", "TEMP"] {
        env.push((name.into(), tmp.to_string_lossy().into_owned()));
    }
    let home_id = uuid::Uuid::now_v7().to_string();
    let home = live.child_directory(&["homes", &home_id])?;
    for name in ["HOME", "USERPROFILE"] {
        env.push((name.into(), home.to_string_lossy().into_owned()));
    }
    for (name, directory) in [("APPDATA", "appdata"), ("LOCALAPPDATA", "localappdata")] {
        let path = live.child_directory(&["homes", &home_id, directory])?;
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

/// How a cleared variant's credential is verified before its prompt leaves.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CredentialCheck {
    /// By the harness's own prompt-less handshake, once it is spawned.
    Handshake,
    /// By a prompt-less provider request here, for a session with no handshake.
    Request,
}

/// [`prepare`] for a caller that knows the run's project directory and its
/// explicit environment: a relative `env_file` resolves against `project`
/// (a run's `--cwd`, not the process directory), and `explicit` (a run's
/// `--env`) beats every config layer, as it does for an unsealed child.
pub(crate) fn prepare_in(
    domain: &Domain,
    identity: &crate::domain::harness::HarnessIdentity,
    live: &LiveArea,
    check: CredentialCheck,
    project: &std::path::Path,
    explicit: &[(String, String)],
) -> Result<Vec<(String, String)>, BillingFailure> {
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
        return Err(BillingFailure);
    }
    let configured = domain.variant(variant).ok_or(BillingFailure)?;
    if !configured
        .cleared_domains
        .iter()
        .flatten()
        .any(|name| name == domain.name())
        || domain
            .declaration()
            .billing
            .is_some_and(|billing| configured.billing != Some(billing))
    {
        return Err(BillingFailure);
    }
    if !CREDENTIAL_VERIFIED_HARNESSES.contains(&harness) {
        return Err(BillingFailure);
    }
    let api_key = domain.declaration().billing == Some(Billing::ApiKey);
    let config = live
        .harness_dir(&format!("{harness}-{name}-{}", uuid::Uuid::now_v7()))
        .map_err(|_| BillingFailure)?;
    let mut env = sealed_environment(live).map_err(|_| BillingFailure)?;
    if harness == "claude-code" {
        env.push((
            "CLAUDE_CONFIG_DIR".into(),
            config.to_string_lossy().into_owned(),
        ));
        if api_key {
            // The layering an unsealed child gets: `[env]`, `[harness.<id>.env]`,
            // the variant's own sources, then the explicit environment.
            let mut selected =
                crate::io::identity::variant_environment(domain.environment(), variant, project)
                    .map_err(|_| BillingFailure)?;
            selected.extend(explicit.iter().cloned());
            let key = selected
                .into_iter()
                .rev()
                .find(|(name, _)| name == "ANTHROPIC_API_KEY")
                .map(|(_, value)| value)
                .or_else(|| std::env::var("ANTHROPIC_API_KEY").ok())
                .filter(|_| {
                    !configured
                        .unset_env
                        .iter()
                        .any(|name| name == "ANTHROPIC_API_KEY")
                })
                .ok_or(BillingFailure)?;
            if key.is_empty() || key.contains(['\r', '\n']) {
                return Err(BillingFailure);
            }
            if check == CredentialCheck::Request {
                check_anthropic_key(domain, &key)?;
            }
            env.push(("ANTHROPIC_API_KEY".into(), key));
        }
    }
    Ok(env)
}

/// curl receives the credential through stdin, never a process argument. A
/// missing client, redirect, non-200, malformed URL or transport error refuses.
fn check_anthropic_key(domain: &Domain, key: &str) -> Result<(), BillingFailure> {
    use crate::io::runner::{run_job, Job};
    use std::time::Duration;
    // llmlint: ignore[contracts_have_one_source_or_a_drift_gate] Task item 3 fixes the prompt-less GET /v1/models preflight; https://platform.claude.com/docs/en/api/models/list is the provider source, and domains_billing observes the real HTTP request without a credentialed live probe.
    let url = std::env::var("ONEHARNESS_ANTHROPIC_KEY_CHECK_URL")
        .unwrap_or_else(|_| "https://api.anthropic.com/v1/models".into());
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
        return Err(BillingFailure);
    }
    if key.contains(['"', '\\']) {
        return Err(BillingFailure);
    }
    let job = Job {
        argv: vec!["curl".into(), "--disable".into(), "--silent".into(), "--max-time".into(), "10".into(),
            "--write-out".into(), "\n%{http_code}".into(), "--config".into(), "-".into()],
        cwd: None, env: vec![], env_remove: vec![], timeout: Duration::from_secs(12),
        // llmlint: ignore[contracts_have_one_source_or_a_drift_gate] Task item 3 fixes the API-key preflight; x-api-key and anthropic-version are documented at https://platform.claude.com/docs/en/api/overview and the pinned 2023-06-01 version at https://platform.claude.com/docs/en/api/versioning; the local HTTP journey verifies the request.
        stdin: Some(format!("url = \"{url}\"\nheader = \"x-api-key: {key}\"\nheader = \"anthropic-version: 2023-06-01\"\n")),
    };
    let capture = run_job(&job);
    let evidence = serde_json::to_vec(
        &serde_json::json!({"stdout":capture.stdout,"stderr":capture.stderr,"error":capture.error}),
    )
    .map_err(|_| BillingFailure)?;
    domain
        .store()
        .map_err(|_| BillingFailure)?
        .put("billing", &uuid::Uuid::now_v7().to_string(), &evidence)
        .map_err(|_| BillingFailure)?;
    if capture.exit_code == Some(0) && capture.stdout.ends_with("\n200") {
        Ok(())
    } else {
        Err(BillingFailure)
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
