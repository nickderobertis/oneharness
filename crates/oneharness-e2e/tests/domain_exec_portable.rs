//! `oneharness domain exec` on every platform the binary ships for: the
//! command it runs is the built CLI itself, so the journey needs no shell.

use oneharness_core::io::scratch::ScratchDir;
use std::path::PathBuf;
use std::process::Command;

fn binary(name: &str) -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

#[test]
fn exec_hands_back_its_commands_exit_status_and_leaves_no_live_area() {
    let scratch = ScratchDir::new("domain-exec-portable").unwrap();
    let (root, config) = (scratch.join("root"), scratch.join("oneharness.toml"));
    std::fs::write(
        &config,
        format!(
            "[domains.priv]\nroot = '{}'\nkey = {{ file = '{}' }}\n",
            root.display(),
            scratch.join("key").display()
        ),
    )
    .unwrap();
    let cli = || {
        let mut command = Command::new(binary("oneharness"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("ONEHARNESS_") {
                command.env_remove(key);
            }
        }
        command
    };
    let initialized = cli()
        .args(["domain", "init", "priv", "--json", "--config"])
        .arg(&config)
        .output()
        .unwrap();
    assert!(initialized.status.success(), "{initialized:?}");
    // The command reads the domain it runs inside, and exec exits as it did:
    // 0 for a declared domain, the CLI's usage error for an undeclared one.
    for (shown, code) in [("priv", 0), ("undeclared", 2)] {
        let output = cli()
            .args(["domain", "exec", "priv", "--config"])
            .arg(&config)
            .arg("--")
            .arg(binary("oneharness"))
            .args(["domain", "show", shown, "--json", "--config"])
            .arg(&config)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code), "{shown}: {output:?}");
        if code == 0 {
            let declaration: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(declaration["root"], root.display().to_string());
        }
        assert_eq!(std::fs::read_dir(root.join("live")).unwrap().count(), 0);
    }
}

#[test]
fn a_library_caller_with_no_command_or_an_uncleared_variant_opens_nothing() {
    use oneharness_core::domain::config::DomainDeclaration;
    use oneharness_core::io::confidentiality::{Domain, ExecError};

    let scratch = ScratchDir::new("domain-exec-library").unwrap();
    let root = scratch.join("root");
    let declaration: DomainDeclaration = toml::from_str(&format!(
        "root = '{}'\nkey = {{ file = '{}' }}",
        root.display(),
        scratch.join("key").display()
    ))
    .unwrap();
    let domain = Domain::new("priv".into(), declaration).unwrap();
    domain.init().unwrap();
    assert!(matches!(domain.exec(None, &[]), Err(ExecError::Spawn)));
    let uncleared = "claude-code:anything".parse().unwrap();
    assert!(matches!(
        domain.exec(Some(&uncleared), &["never-run".to_string()]),
        Err(ExecError::NotCleared)
    ));
    assert!(!root.join("live").exists());
}
