//! Administrative operations over a configured confidentiality domain.
use crate::cli::{DomainArgs, DomainCommand};
use crate::commands::{print_json, print_text};
use oneharness_core::errors::OneharnessError;
use oneharness_core::io::{confidentiality::Domain, config};
use std::path::PathBuf;
pub(crate) fn error() -> OneharnessError {
    OneharnessError::EnvConfigInvalid("confidentiality domain operation failed".into())
}
/// The domain `name` as the layered configuration declares it. `no_config` is
/// the caller's own `--no-config`: no file is read, so no domain is declared
/// and the lookup is refused like any other undeclared name.
pub(crate) fn load(
    name: &str,
    files: &[PathBuf],
    no_config: bool,
) -> Result<Domain, OneharnessError> {
    // Administration must work before a sealed role's chain has been provisioned.
    let cwd = std::env::current_dir().map_err(|_| error())?;
    let layers = config::load_layers(files, no_config, &cwd)?;
    let config = layers
        .into_iter()
        .fold(Default::default(), |merged, (_, layer)| {
            oneharness_core::domain::config::merge(merged, layer)
        });
    let declaration = config.domains.get(name).ok_or_else(error)?.clone();
    Domain::new(name.into(), declaration).map_err(|_| error())
}
pub fn run(args: &DomainArgs) -> Result<i32, OneharnessError> {
    let named = match &args.command {
        DomainCommand::Init(a) | DomainCommand::Show(a) | DomainCommand::Audit(a) => a,
    };
    let domain = load(&named.name, &named.config, false)?;
    let value = match &args.command {
        DomainCommand::Init(_) => {
            domain.init().map_err(|_| error())?;
            serde_json::json!({"domain":domain.name(),"initialized":true})
        }
        DomainCommand::Show(_) => serde_json::to_value(domain.declaration())?,
        DomainCommand::Audit(_) => serde_json::to_value(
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
