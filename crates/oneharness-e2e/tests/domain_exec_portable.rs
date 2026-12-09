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

/// A directory link every platform can make unprivileged: a symlink on Unix,
/// a junction on Windows.
fn link_dir(target: &std::path::Path, link: &std::path::Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let made = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}

#[test]
fn a_root_declared_through_a_link_is_one_resolved_path_and_guarded_by_every_spelling() {
    use oneharness_core::domain::config::DomainDeclaration;
    use oneharness_core::io::confidentiality::Domain;
    use std::io::Write;

    let scratch = ScratchDir::new("domain-linked-root").unwrap();
    std::fs::create_dir(scratch.join("real")).unwrap();
    link_dir(&scratch.join("real"), &scratch.join("link"));
    let declared = scratch.join("link").join("root");
    let declaration = format!(
        "root = '{}'\nkey = {{ file = '{}' }}\n",
        declared.display(),
        scratch.join("key").display()
    );
    let config = scratch.join("oneharness.toml");
    std::fs::write(&config, format!("[domains.priv]\n{declaration}")).unwrap();

    // The library resolves the root once: the link is gone from the root and
    // from every live area opened under it, before and after the root exists.
    let parsed: DomainDeclaration = toml::from_str(&declaration).unwrap();
    let domain = Domain::new("priv".into(), parsed.clone()).unwrap();
    let root = domain.root().to_path_buf();
    assert_ne!(root, declared);
    assert_eq!(
        std::fs::canonicalize(root.parent().unwrap()).unwrap(),
        std::fs::canonicalize(scratch.join("real")).unwrap()
    );
    assert!(
        root.ancestors()
            .all(|ancestor| !std::fs::symlink_metadata(ancestor)
                .is_ok_and(|found| found.is_symlink()))
    );
    domain.init().unwrap();
    assert_eq!(Domain::new("priv".into(), parsed).unwrap().root(), root);
    let live = domain.open_live("area").unwrap();
    assert_eq!(live.path(), root.join("live").join("area"));

    // The guard holds an outside process off the root by the declared spelling
    // and the resolved one, and lets a process inside the domain through.
    let asked = |own: Option<&str>, named: &std::path::Path| {
        let mut guard = Command::new(binary("oneharness"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("ONEHARNESS_") {
                guard.env_remove(key);
            }
        }
        guard
            .args(["domain", "guard", "--format", "claude-code", "--config"])
            .arg(&config)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        if let Some(own) = own {
            guard.env("ONEHARNESS_DOMAIN", own);
        }
        let mut child = guard.spawn().unwrap();
        let payload = serde_json::json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "Read",
            "tool_input": { "file_path": named.join("live").display().to_string() },
        });
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
        if output.stdout.is_empty() {
            return false;
        }
        let verdict: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            verdict["hookSpecificOutput"]["permissionDecision"], "deny",
            "{verdict}"
        );
        true
    };
    // A link nobody declared spells the root a third way, which the guard
    // places by resolving the path the call names.
    link_dir(scratch.path(), &scratch.join("real").join("via"));
    let undeclared = scratch.join("link").join("via").join("real").join("root");
    assert_ne!(undeclared, root);
    for spelling in [&declared, &root, &undeclared] {
        assert!(asked(None, spelling), "{}", spelling.display());
        assert!(!asked(Some("priv"), spelling), "{}", spelling.display());
    }
    assert!(!asked(None, &scratch.join("elsewhere")));
}
