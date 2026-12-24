//! What a sealed run archives of its live area once its turn is over, while
//! other work in that area comes and goes.
#![cfg(unix)]

use oneharness_core::domain::config::FileConfig;
use oneharness_core::io::confidentiality::{Domain, LiveArea};
use oneharness_core::io::scratch::ScratchDir;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SEALING_FAILED: &str = "sealed domain operation failed";

fn binary(name: &str) -> PathBuf {
    let test = std::env::current_exe().unwrap();
    test.parent().unwrap().parent().unwrap().join(name)
}

fn cli() -> Command {
    let mut command = Command::new(binary("oneharness"));
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy();
        if name.starts_with("ONEHARNESS_") || name.starts_with("MOCK_") {
            command.env_remove(key);
        }
    }
    command
}

/// An initialized domain with one open live area sealed runs inherit.
struct World {
    config: PathBuf,
    live: LiveArea,
    _scratch: ScratchDir,
}

impl World {
    fn new(tag: &str) -> Self {
        let scratch = ScratchDir::under(&oneharness_e2e::short_temp_root(), tag).unwrap();
        let root = scratch.join("private");
        let config = scratch.join("oneharness.toml");
        // llmlint: ignore-block[e2e_not_mocked] The deterministic gate cannot run the paid, authenticated Claude Code, so the repository's mock harness stands in for that subprocess alone, through the variant's `bin`. The built `oneharness`, the live area, its files, their deletion and permissions, and the encrypted store are all real.
        let text = format!(
            "domain = 'hidden'\nharnesses = ['claude-code:cleared']\nhistory = true\n\
             [domains.hidden]\nroot = {:?}\nkey = {{file = {:?}}}\nbilling = 'api-key'\n\
             [harness.claude-code.variant.cleared]\nbin = {:?}\nbilling = 'api-key'\n\
             cleared_domains = ['hidden']\n",
            root,
            root.join("key"),
            binary("oneharness-mock-harness")
        );
        // llmlint: ignore-end[e2e_not_mocked]
        std::fs::write(&config, &text).unwrap();
        let parsed: FileConfig = toml::from_str(&text).unwrap();
        let domain = Domain::from_config(&parsed).unwrap().unwrap();
        domain.init().unwrap();
        let live = domain.open_live("shared").unwrap();
        Self {
            config,
            live,
            _scratch: scratch,
        }
    }

    fn write(&self, relative: &str, bytes: &[u8]) -> PathBuf {
        let path = self.live.work_dir().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    // llmlint: ignore-block[e2e_not_mocked] These variables script the mock harness `World::new` configures in place of the paid Claude Code, which the deterministic gate cannot run: what it answers is the harness's side of a successful turn, and the sealing under test is the built `oneharness`'s own.
    /// A sealed run whose turn succeeds, started inside the live area.
    fn run(&self) -> Command {
        let mut command = cli();
        command
            .args(["run", "--config"])
            .arg(&self.config)
            .args(["--prompt", "seal", "--timeout", "30", "--format", "json"])
            .envs(self.live.child_env())
            .env("ANTHROPIC_API_KEY", "synthetic-key")
            .env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION)
            .env(
                "MOCK_BILLING_ACCOUNT",
                r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#,
            )
            .env("MOCK_STDOUT", r#"{"type":"result","result":"done"}"#)
            .current_dir(self.live.work_dir());
        command
    }
    // llmlint: ignore-end[e2e_not_mocked]

    /// Every `live-artifact` the latest run sealed from the area's `work`
    /// directory, by its path there.
    fn sealed_work_files(&self) -> BTreeMap<String, Value> {
        let id = self.live.history_ids().unwrap().pop().unwrap();
        let shown = cli()
            .args(["history", "show", "--domain", "hidden", &id, "--config"])
            .arg(&self.config)
            .env("ONEHARNESS_DOMAIN", "hidden")
            .output()
            .unwrap();
        assert!(shown.status.success(), "{shown:?}");
        String::from_utf8(shown.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|record| record["type"] == "live-artifact")
            .filter_map(|record| {
                let path = record["path"].as_str().unwrap().strip_prefix("work/")?;
                Some((path.to_string(), record.clone()))
            })
            .collect()
    }
}

fn assert_turn_succeeded(output: &Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains(SEALING_FAILED), "{stderr}");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["results"][0]["status"], "ok", "{report}");
}

/// `<asm-generic/fcntl.h>`'s value, which the `libc` crate does not export.
#[cfg(target_os = "linux")]
const F_SETSIG: libc::c_int = 10;

/// A write lease on one file. The kernel holds any other process's `open` of
/// it until the lease is given up, and tells the holder that one is waiting.
#[cfg(target_os = "linux")]
struct Leased {
    path: PathBuf,
    file: std::fs::File,
}

#[cfg(target_os = "linux")]
impl Leased {
    fn new(path: PathBuf) -> Self {
        use std::os::fd::AsRawFd;
        let file = std::fs::File::open(&path).unwrap();
        // SAFETY: the descriptor is open for both calls, which take integers.
        // SIGURG is ignored by default; the default SIGIO would end this process.
        unsafe {
            assert_eq!(libc::fcntl(file.as_raw_fd(), F_SETSIG, libc::SIGURG), 0);
            assert_eq!(
                libc::fcntl(file.as_raw_fd(), libc::F_SETLEASE, libc::F_WRLCK),
                0,
                "{}",
                std::io::Error::last_os_error()
            );
        }
        Self { path, file }
    }

    fn is_awaited(&self) -> bool {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor is open and F_GETLEASE takes no argument.
        let lease = unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_GETLEASE) };
        assert!(lease >= 0, "{}", std::io::Error::last_os_error());
        lease != libc::F_WRLCK
    }
}

/// Every file of `churn` is leased, so the archive stops at whichever it opens
/// first. `churn` is listed by then, and all else leased in it is unread: that
/// is what is deleted before the archive goes on. Linux only, for file leases.
#[cfg(target_os = "linux")]
#[test]
fn files_and_directories_deleted_while_a_live_area_is_sealed_do_not_fail_the_run() {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let world = World::new("ds-gone");
    let kept: [(&str, &[u8]); 4] = [
        ("before.txt", b"kept-before"),
        ("churn/beside.txt", b"kept-beside"),
        ("churn/beside/deep/binary", &[0, 159, 146, 150]),
        ("later/empty", b""),
    ];
    for (path, bytes) in kept {
        world.write(path, bytes);
    }
    let entries = ["first.txt", "second.txt", "first", "second"];
    let mut leased: Vec<(&str, Leased)> = entries
        .into_iter()
        .map(|entry| {
            let file = if entry.ends_with(".txt") {
                format!("churn/{entry}")
            } else {
                format!("churn/{entry}/inner.txt")
            };
            (entry, Leased::new(world.write(&file, b"scratch")))
        })
        .collect();

    let mut run = world
        .run()
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let reached = loop {
        if let Some(reached) = leased.iter().position(|(_, lease)| lease.is_awaited()) {
            break reached;
        }
        if run.try_wait().unwrap().is_some() {
            panic!("ended unsealed: {:?}", run.wait_with_output().unwrap());
        }
        assert!(Instant::now() < deadline, "the archive opened no file");
        std::thread::sleep(Duration::from_millis(5));
    };
    let (_, reached) = leased.swap_remove(reached);
    let churn = world.live.work_dir().join("churn");
    let mut gone = Vec::new();
    for (entry, _) in &leased {
        let path = churn.join(entry);
        if path.is_dir() {
            std::fs::remove_dir_all(&path).unwrap();
        } else {
            std::fs::remove_file(&path).unwrap();
        }
        gone.push(path);
    }
    // At most one of the two files and two directories was the one reached.
    assert!(gone.iter().any(|path| path.extension().is_some()));
    assert!(gone.iter().any(|path| path.extension().is_none()));
    let reached_path = relative_to_work(&world, &reached.path);
    drop(leased);
    drop(reached);

    assert_turn_succeeded(&run.wait_with_output().unwrap());
    let expected: BTreeMap<String, Value> = kept
        .into_iter()
        .chain([(reached_path.as_str(), b"scratch".as_slice())])
        .map(|(path, bytes)| {
            let record = serde_json::json!({
                "type": "live-artifact",
                "path": format!("work/{path}"),
                "text": std::str::from_utf8(bytes).ok(),
                "bytes": bytes,
            });
            (path.to_string(), record)
        })
        .collect();
    assert_eq!(world.sealed_work_files(), expected);
}

#[cfg(target_os = "linux")]
fn relative_to_work(world: &World, path: &Path) -> String {
    let relative = path.strip_prefix(world.live.work_dir()).unwrap();
    relative.to_str().unwrap().to_string()
}

#[test]
fn a_live_area_entry_that_exists_but_cannot_be_read_still_fails_the_run() {
    use std::os::unix::fs::PermissionsExt;

    // SAFETY: geteuid reads the calling process's credentials and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: permission bits do not bind root");
        return;
    }
    let world = World::new("ds-deny");
    let file = world.write("locked/file.txt", b"present");
    let set = |path: &Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    for (entry, readable) in [(file.as_path(), 0o600), (file.parent().unwrap(), 0o700)] {
        set(entry, 0o000);
        let refused = world.run().output().unwrap();
        // Before any assertion: the scratch guard cannot empty a locked directory.
        set(entry, readable);
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert_eq!(refused.status.code(), Some(2), "{entry:?}: {refused:?}");
        assert!(stderr.contains(SEALING_FAILED), "{entry:?}: {stderr}");

        // Readable again, the same area seals: the permission alone refused it.
        assert_turn_succeeded(&world.run().output().unwrap());
        assert_eq!(
            world.sealed_work_files()["locked/file.txt"]["text"],
            "present"
        );
    }
}
