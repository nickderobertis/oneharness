//! Administrative operations over a configured confidentiality domain, and
//! its boundary: export checks, the guard hook, and `exec`.
use crate::cli::{
    DomainArgs, DomainCommand, DomainExecArgs, DomainExportArgs, DomainGuardArgs, DomainPutArgs,
};
use crate::commands::{print_json, print_text};
use oneharness_core::domain::config::{DomainName, FileConfig, SealedId};
use oneharness_core::domain::{boundary, gate, harness};
use oneharness_core::errors::OneharnessError;
use oneharness_core::io::confidentiality::{
    self, Domain, ExecError, ExecOutcome, ExportOutcome, ExportRequest, PutError, PutSource,
};
use oneharness_core::io::config;
use std::io::Read;
use std::path::{Path, PathBuf};
pub(crate) fn error() -> OneharnessError {
    OneharnessError::EnvConfigInvalid("confidentiality domain operation failed".into())
}
/// Every configuration layer folded, without resolving a sealed chain:
/// administration must work before a sealed role's chain has been provisioned.
fn merged(files: &[PathBuf], no_config: bool) -> Result<FileConfig, OneharnessError> {
    let cwd = std::env::current_dir().map_err(|_| error())?;
    let layers = config::load_layers(files, no_config, &cwd)?;
    Ok(layers
        .into_iter()
        .fold(Default::default(), |merged, (_, layer)| {
            oneharness_core::domain::config::merge(merged, layer)
        }))
}
/// The domain `name` as the layered configuration declares it. `no_config` is
/// the caller's own `--no-config`: no file is read, so no domain is declared
/// and the lookup is refused like any other undeclared name.
pub(crate) fn load(
    name: &str,
    files: &[PathBuf],
    no_config: bool,
) -> Result<Domain, OneharnessError> {
    let config = merged(files, no_config)?;
    let declaration = config.domains.get(name).ok_or_else(error)?.clone();
    Domain::new(name.into(), declaration).map_err(|_| error())
}
pub fn run(args: &DomainArgs) -> Result<i32, OneharnessError> {
    let named = match &args.command {
        DomainCommand::Init(a) | DomainCommand::Show(a) | DomainCommand::Audit(a) => a,
        DomainCommand::Export(args) => return export(args),
        DomainCommand::Guard(args) => return guard(args),
        DomainCommand::Exec(args) => return exec(args),
        DomainCommand::Put(args) => return put(args),
    };
    let domain = load(&named.name, &named.config, false)?;
    let value = match &args.command {
        DomainCommand::Init(_) => {
            domain.init().map_err(|_| error())?;
            serde_json::json!({"domain":domain.name(),"initialized":true})
        }
        DomainCommand::Show(_) => serde_json::to_value(domain.declaration())?,
        _ => serde_json::to_value(
            domain
                .store()
                .map_err(|_| error())?
                .audit()
                .map_err(|_| error())?,
        )?,
    };
    if named.json {
        print_json(&value, false)?;
    } else {
        print_text(&format!("{}\n", serde_json::to_string_pretty(&value)?))?;
    }
    Ok(0)
}

/// The `--input` document. Its content is the domain's, so a document that
/// does not parse is refused without quoting any of it.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportInput {
    content: serde_json::Value,
    #[serde(default)]
    history_ids: Vec<SealedId>,
}

fn export(args: &DomainExportArgs) -> Result<i32, OneharnessError> {
    let domain = load(&args.domain, &args.config, false)?;
    let mut text = String::new();
    if args.input == Path::new("-") {
        std::io::stdin().read_to_string(&mut text)
    } else {
        std::fs::File::open(&args.input).and_then(|mut file| file.read_to_string(&mut text))
    }
    .map_err(|_| error())?;
    let input: ExportInput = serde_json::from_str(&text).map_err(|_| {
        OneharnessError::EnvConfigInvalid(
            "the export input is not a JSON object holding `content` and optional `history_ids`"
                .into(),
        )
    })?;
    let mut history_ids: Vec<String> = input.history_ids.into_iter().map(String::from).collect();
    if args.live_history {
        let live = domain
            .inherited_live()
            .map_err(|_| error())?
            .ok_or_else(|| {
                OneharnessError::EnvConfigInvalid(
                    "`--live-history` needs a live area of this domain to inherit".into(),
                )
            })?;
        history_ids.extend(live.history_ids().map_err(|_| error())?);
    }
    let mut seen = std::collections::BTreeSet::new();
    history_ids.retain(|id| seen.insert(id.clone()));
    let verdict = domain
        .export(ExportRequest {
            kind: args.kind.clone(),
            content: input.content,
            history_ids,
        })
        .map_err(|_| error())?;
    if args.json {
        print_json(&verdict, false)?;
    } else {
        let mut lines = format!(
            "{}\n",
            serde_json::to_value(verdict.verdict)?
                .as_str()
                .unwrap_or_default()
        );
        for check in &verdict.checks {
            lines.push_str(&format!(
                "  {}: {}\n",
                check.name,
                serde_json::to_value(check.verdict)?
                    .as_str()
                    .unwrap_or_default()
            ));
        }
        print_text(&lines)?;
    }
    Ok(match verdict.verdict {
        ExportOutcome::Pass => 0,
        ExportOutcome::Fail => 1,
    })
}

/// Outside every domain and with no allowlist every call is allowed, whatever it
/// holds and whatever the configuration says: turns and hook files of earlier
/// releases still run this there.
///
/// Otherwise deny on anything this cannot decide: a payload that is not a hook
/// payload carrying a tool's input, or a configuration that does not load or
/// names a path the guard cannot place, is a call nobody checked.
fn guard(args: &DomainGuardArgs) -> Result<i32, OneharnessError> {
    let outside = std::env::var_os(boundary::MEMBERSHIP_VARIABLE).is_none_or(|own| own.is_empty());
    if outside && args.allowlist.is_none() {
        // Drained and discarded: a harness still writing its payload to a
        // closed pipe would report its hook as failed.
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        return Ok(0);
    }
    let shape = harness::by_id(args.format.harness_id())
        .and_then(|spec| spec.gate_deny)
        .ok_or_else(error)?;
    let mut payload = String::new();
    let decided = std::io::stdin()
        .read_to_string(&mut payload)
        .ok()
        .and_then(|_| serde_json::from_str::<serde_json::Value>(&payload).ok())
        .and_then(|payload| {
            let tool = payload
                .get("tool_name")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            payload
                .get("tool_input")
                .filter(|input| input.is_object())
                .cloned()
                .map(|input| (tool, input))
        })
        .zip(
            merged(&args.config, false)
                .ok()
                .and_then(|config| confidentiality::guarded(&config).ok()),
        )
        .map(|((tool, tool_input), domains)| {
            // A value that is no domain name is inside no domain.
            let own = std::env::var("ONEHARNESS_DOMAIN")
                .ok()
                .and_then(|name| DomainName::try_from(name).ok());
            confidentiality::denies_call(
                args.format.harness_id(),
                tool.as_deref(),
                &tool_input,
                &domains,
                own.as_ref(),
            ) || args
                .allowlist
                .as_ref()
                .is_some_and(|rules| !allowlisted(tool.as_deref(), &tool_input, rules))
        });
    if decided != Some(false) {
        print_text(&format!(
            "{}\n",
            gate::render_deny(shape, boundary::DENY_REASON)
        ))?;
    }
    Ok(0)
}

/// Whether a tool call passes a sealed turn's allowlist: a shell command
/// (Codex's `Bash` tool) runs only granted executables, and `apply_patch`,
/// whose writes the sandbox holds, is left to it and the boundary checks.
/// Any other tool — an MCP tool (`mcp__<server>__<tool>`, which a sealed turn
/// starts none of) or a name Codex adds later — is refused.
fn allowlisted(
    tool: Option<&str>,
    tool_input: &serde_json::Value,
    rules: &[oneharness_core::domain::grant::ResolvedRule],
) -> bool {
    let Some(tool) = tool.filter(|tool| !tool.is_empty()) else {
        return false;
    };
    match tool {
        "Bash" => {}
        "apply_patch" => return true,
        _ => return false,
    }
    let Some(command) = tool_input.get("command") else {
        return false;
    };
    command.as_str().is_some_and(|command| {
        oneharness_core::domain::sandbox::shell_command_granted(command, rules)
    })
}

fn names(names: &[confidentiality::SharedFileName]) -> String {
    names
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn exec(args: &DomainExecArgs) -> Result<i32, OneharnessError> {
    let mut config = merged(&args.config, false)?;
    if !config.domains.contains_key(&*args.name) {
        return Err(error());
    }
    config.domain = Some(args.name.to_string());
    let domain = Domain::from_config(&config)
        .map_err(|_| error())?
        .ok_or_else(error)?;
    // A stop asked of this process ends the command, and the area is closed
    // behind it, instead of ending this process with the area left open.
    oneharness_core::io::cancel::install_signal_cancel().map_err(|_| error())?;
    let (outcome, closed) = match domain.exec_reporting(args.harness.as_ref(), &args.command) {
        Ok(reported) => reported,
        Err(ExecError::NotCleared) => {
            return Err(OneharnessError::EnvConfigInvalid(
                "`--harness` takes only a variant this domain clears on its billing".into(),
            ))
        }
        Err(ExecError::OutsideLive) => {
            return Err(OneharnessError::DomainRefused(
                "`--harness` runs its harness sandboxed to the domain's live area, so it starts \
                 only from a working directory inside an area this command inherits"
                    .into(),
            ))
        }
        Err(ExecError::SandboxSocket(why) | ExecError::AllowlistWithheld(why)) => {
            return Err(OneharnessError::DomainRefused(why))
        }
        Err(ExecError::Allowlist) => {
            return Err(OneharnessError::DomainRefused(
                "the run-level `allowed_tools` the harness session applies does not resolve".into(),
            ))
        }
        Err(_) => return Err(error()),
    };
    // Names only: which shared files the close sealed back, and which
    // conflicting copies it stored.
    if let Some(closed) = closed {
        if !closed.sealed.is_empty() {
            eprintln!("oneharness: domain files sealed: {}", names(&closed.sealed));
        }
        if !closed.conflicted.is_empty() {
            eprintln!(
                "oneharness: domain files conflicted: {}",
                names(&closed.conflicted)
            );
        }
    }
    match outcome {
        ExecOutcome::Exited(code) => Ok(code),
        _ => {
            eprintln!("oneharness: billing: the command was not started");
            Ok(1)
        }
    }
}

/// Write-only: success is exit 0 and no output whether or not a version was
/// already stored, and a refusal names the caller's argument or the
/// configuration, never the domain's root or anything it holds.
fn put(args: &DomainPutArgs) -> Result<i32, OneharnessError> {
    let domain = load(&args.name, &args.config, false)?;
    let source = if args.from == Path::new("-") {
        PutSource::Stdin
    } else {
        PutSource::Path(args.from.clone())
    };
    match domain.put_file(&args.file, &source) {
        Ok(()) => Ok(0),
        Err(PutError::Store) => Err(error()),
        Err(refused) => Err(OneharnessError::DomainRefused(refused.to_string())),
    }
}
