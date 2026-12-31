//! What a sealed run archives of its live area once its turn is over, while
//! other work in that area comes and goes.
#![cfg(unix)]

use oneharness_core::domain::config::FileConfig;
use oneharness_core::io::confidentiality::{Domain, LiveArea};
use oneharness_core::io::scratch::ScratchDir;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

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
        self.run_in(&self.live)
    }

    fn run_in(&self, live: &LiveArea) -> Command {
        let mut command = cli();
        command
            .args(["run", "--config"])
            .arg(&self.config)
            .args(["--prompt", "seal", "--timeout", "30", "--format", "json"])
            .envs(live.child_env())
            .env("ANTHROPIC_API_KEY", "synthetic-key")
            .env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION)
            .env(
                "MOCK_BILLING_ACCOUNT",
                r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#,
            )
            .env("MOCK_STDOUT", r#"{"type":"result","result":"done"}"#)
            .current_dir(live.work_dir());
        command
    }
    // llmlint: ignore-end[e2e_not_mocked]

    fn show(&self, id: &str) -> Output {
        cli()
            .args(["history", "show", "--domain", "hidden", id, "--config"])
            .arg(&self.config)
            .env("ONEHARNESS_DOMAIN", "hidden")
            .output()
            .unwrap()
    }

    /// Every `live-artifact` the latest run sealed from the area's `work`
    /// directory, by its path there.
    fn sealed_work_files(&self) -> BTreeMap<String, Value> {
        self.work_files_of(&self.live.history_ids().unwrap().pop().unwrap())
    }

    fn work_files_of(&self, id: &str) -> BTreeMap<String, Value> {
        let shown = self.show(id);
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

/// One object of the encrypted store, opened with the domain's key from the
/// layout docs/confidentiality-domains.md gives under "On disk".
struct Opened {
    tag: String,
    plaintext: Vec<u8>,
}

fn open_frames(key: &[u8], name: &str, mut stored: &[u8]) -> Vec<Opened> {
    use chacha20poly1305::{
        aead::{Aead, KeyInit, Payload},
        XChaCha20Poly1305, XNonce,
    };
    let mut opened = Vec::new();
    while !stored.is_empty() {
        let (tag, rest) = stored.split_at(4);
        let (length, rest) = rest.split_at(8);
        let (nonce, rest) = rest.split_at(24);
        let length = u64::from_le_bytes(length.try_into().unwrap());
        let (encrypted, rest) = rest.split_at(usize::try_from(length).unwrap());
        let plaintext = XChaCha20Poly1305::new(key.into())
            .decrypt(
                XNonce::from_slice(nonce),
                Payload {
                    msg: encrypted,
                    aad: &[name.as_bytes(), b"\0", tag].concat(),
                },
            )
            .unwrap();
        opened.push(Opened {
            tag: String::from_utf8(tag.to_vec()).unwrap(),
            plaintext,
        });
        stored = rest;
    }
    opened
}

impl World {
    fn root(&self) -> PathBuf {
        self._scratch.join("private")
    }

    /// Every stored object under `dir` of the domain's root, decrypted, by its
    /// file name.
    fn stored(&self, dir: &str, kind: &str) -> BTreeMap<String, Vec<Opened>> {
        let key = std::fs::read(self.root().join("key")).unwrap();
        std::fs::read_dir(self.root().join(dir))
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let id = entry.file_name().into_string().unwrap();
                let stored = std::fs::read(entry.path()).unwrap();
                let opened = open_frames(&key, &format!("hidden:{kind}/{id}"), &stored);
                (id, opened)
            })
            .collect()
    }

    /// The content object the run `id` recorded for the area's `work/<name>`.
    fn content_of(&self, id: &str, name: &str) -> String {
        let sessions = self.stored("history/history", "history");
        let named: Vec<Value> = sessions[id]
            .iter()
            .filter(|frame| frame.tag == "OH1a")
            .map(|frame| serde_json::from_slice(&frame.plaintext).unwrap())
            .filter(|record: &Value| record["path"] == format!("work/{name}"))
            .collect();
        assert_eq!(named.len(), 1, "{named:?}");
        named[0]["content"].as_str().unwrap().to_string()
    }
}

fn holds(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Two runs of the built binary, so the store closes and reopens between them.
#[test]
fn a_sealed_file_is_stored_once_as_its_own_bytes_however_many_runs_archive_it() {
    let world = World::new("ds-once");
    let binary: Vec<u8> = (0..=255).cycle().take(5000).collect();
    let text = "sealed-text-canary na\u{ef}ve\n".repeat(200).into_bytes();
    world.write("blob.bin", &binary);
    world.write("notes.txt", &text);

    let mut objects = Vec::new();
    for _ in 0..2 {
        assert_turn_succeeded(&world.run().output().unwrap());
        let shown = world.sealed_work_files();
        assert_eq!(shown["blob.bin"]["bytes"], serde_json::json!(binary));
        assert_eq!(shown["blob.bin"]["text"], Value::Null);
        assert_eq!(shown["notes.txt"]["bytes"], serde_json::json!(text));
        assert_eq!(
            shown["notes.txt"]["text"].as_str().unwrap().as_bytes(),
            text
        );
        let id = world.live.history_ids().unwrap().pop().unwrap();
        objects.push((
            id.clone(),
            ["blob.bin", "notes.txt"].map(|name| world.content_of(&id, name)),
        ));
    }
    let [(first, stored), (second, again)] = &objects[..] else {
        panic!("two runs");
    };
    assert_ne!(first, second);
    assert_eq!(stored, again);

    let contents = world.stored("content", "content");
    for (id, bytes) in stored.iter().zip([&binary, &text]) {
        let [object] = &contents[id][..] else {
            panic!("one frame per object");
        };
        assert_eq!(object.tag, "OH1c");
        assert_eq!(&object.plaintext, bytes);
        let holding = contents
            .values()
            .flatten()
            .filter(|object| holds(&object.plaintext, &bytes[..256]))
            .count();
        assert_eq!(holding, 1);
    }
    // No session record carries the content, as text or as numbers.
    let numbers = serde_json::to_string(&binary[..64]).unwrap();
    let numbers = numbers.trim_end_matches(']').as_bytes();
    for frame in world
        .stored("history/history", "history")
        .values()
        .flatten()
    {
        assert!(!holds(&frame.plaintext, b"sealed-text-canary"));
        assert!(!holds(&frame.plaintext, numbers));
    }
}

/// Runs of the built binary ending together, two in each of two live areas.
#[test]
fn concurrent_runs_archiving_one_file_all_succeed_and_store_it_once() {
    let world = World::new("ds-race");
    let config: FileConfig =
        toml::from_str(&std::fs::read_to_string(&world.config).unwrap()).unwrap();
    let domain = Domain::from_config(&config).unwrap().unwrap();
    let other = domain.open_live("other").unwrap();
    let bytes: Vec<u8> = (0..=255).rev().cycle().take(5000).collect();
    for live in [&world.live, &other] {
        std::fs::write(live.work_dir().join("blob.bin"), &bytes).unwrap();
    }
    let runs: Vec<_> = [&world.live, &world.live, &other, &other]
        .map(|live| {
            world
                .run_in(live)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .into_iter()
        .map(|run| run.wait_with_output().unwrap())
        .collect();
    runs.iter().for_each(assert_turn_succeeded);

    let mut ids = world.live.history_ids().unwrap();
    ids.extend(other.history_ids().unwrap());
    assert_eq!(ids.len(), 4);
    let objects: BTreeSet<String> = ids
        .iter()
        .map(|id| {
            let shown = world.work_files_of(id);
            assert_eq!(shown["blob.bin"]["bytes"], serde_json::json!(bytes));
            world.content_of(id, "blob.bin")
        })
        .collect();
    assert_eq!(objects.len(), 1, "{objects:?}");
    let holding = world
        .stored("content", "content")
        .into_values()
        .flatten()
        .filter(|object| object.plaintext == bytes)
        .count();
    assert_eq!(holding, 1);
    other.close().unwrap();
}

#[test]
fn a_shown_session_whose_archived_content_is_gone_fails_and_names_nothing_of_it() {
    let world = World::new("ds-lost");
    world.write("notes.txt", b"lost-content-canary");
    assert_turn_succeeded(&world.run().output().unwrap());
    let id = world.live.history_ids().unwrap().pop().unwrap();
    let object = world
        .root()
        .join("content")
        .join(world.content_of(&id, "notes.txt"));
    let kept = std::fs::read(&object).unwrap();
    std::fs::remove_file(&object).unwrap();
    let shown = world.show(&id);
    assert_eq!(shown.status.code(), Some(2), "{shown:?}");
    assert!(!holds(&shown.stdout, b"work/notes.txt"), "{shown:?}");
    let stderr = String::from_utf8(shown.stderr).unwrap();
    assert!(!stderr.contains(world.root().to_str().unwrap()), "{stderr}");
    assert!(!stderr.contains("notes.txt"), "{stderr}");

    std::fs::write(&object, kept).unwrap();
    // What it printed before failing is every record before the lost one.
    let whole = String::from_utf8(world.show(&id).stdout).unwrap();
    let before: String = whole
        .split_inclusive('\n')
        .take_while(|line| !line.contains("work/notes.txt"))
        .collect();
    assert!(!before.is_empty());
    assert_eq!(String::from_utf8(shown.stdout).unwrap(), before);
    assert_eq!(
        world.sealed_work_files()["notes.txt"]["text"],
        "lost-content-canary"
    );
}

/// `history show` prints a session's text whatever appends its characters were
/// split between, and stops at bytes that are no text.
#[test]
fn a_shown_session_is_text_across_its_appends_and_fails_where_it_is_not() {
    let world = World::new("ds-text");
    let config: FileConfig =
        toml::from_str(&std::fs::read_to_string(&world.config).unwrap()).unwrap();
    let store = Domain::from_config(&config)
        .unwrap()
        .unwrap()
        .store()
        .unwrap();
    let cases: [(&str, &[&[u8]], i32, &str); 3] = [
        // One four-byte character over three appends.
        (
            "split",
            &[b"first \xf0\x9f", b"\xa6", b"\x80 last\n"],
            0,
            "first \u{1f980} last\n",
        ),
        (
            "invalid",
            &[b"first\n", b"ok \xff\n", b"last\n"],
            2,
            "first\n",
        ),
        (
            "unfinished",
            &[b"first\n", b"second\n\xf0\x9f"],
            2,
            "first\nsecond\n",
        ),
    ];
    for (id, appends, code, printed) in cases {
        for bytes in appends {
            // llmlint: ignore[tests_mirror_real_usage] `DomainStore::put` is the documented interface a library caller appends its own bytes through (docs/confidentiality-domains.md), and the only one that can: the CLI appends whole JSON lines, so no CLI journey leaves a character split between appends or bytes that are no text. The reader under test is the built binary.
            store.put("history", id, bytes).unwrap();
        }
        let shown = world.show(id);
        assert_eq!(shown.status.code(), Some(code), "{id}: {shown:?}");
        assert_eq!(String::from_utf8(shown.stdout).unwrap(), printed, "{id}");
    }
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

/// Every file under `dir` whose path or bytes hold one of `words`, the live
/// areas of the domain left out unless `live`.
fn leaks(dir: &Path, words: &[&str], live: bool, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let named = entry.file_name();
        if named == "live" && !live {
            continue;
        }
        let read = std::fs::read(&path).unwrap_or_default();
        if words.iter().any(|word| {
            holds(named.as_encoded_bytes(), word.as_bytes()) || holds(&read, word.as_bytes())
        }) {
            found.push(path.clone());
        }
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            leaks(&path, words, live, found);
        }
    }
}

/// A sealed turn started the way `oneharness domain exec` sets one up, in a
/// live area no test made a repository in, changes a file with a shell command.
/// Beside it in the area another sealed run works on until the first is archived.
#[test]
fn a_file_a_sealed_turn_changes_is_recorded_in_the_domain_s_store_alone() {
    let world = World::new("seal-changes");
    let scratch = world._scratch.path();
    let (name, content) = ("ledger-of-names.txt", "nobody outside may read this");
    let release = scratch.join("release");
    let steps = scratch.join("steps.json");
    let [start, archived_first] = ["start", "archived"].map(|sign| scratch.join(sign));
    let until = |sign: &Path| {
        format!(
            "n=0; while [ ! -e '{}' ] && [ $n -lt 2400 ]; do sleep 0.05; n=$((n + 1)); done",
            sign.display()
        )
    };
    let taken =
        |reach: usize| serde_json::json!({"snapshots": {"under": "../tmp", "reach": reach}});
    // The file's name and content are put together by the shell alone, so what
    // is found outside the domain can only have come from the recorded change.
    let script = serde_json::json!([
        taken(1),
        {"say": {"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": "c1", "name": "Bash", "input": {"command": "work"}}]}}},
        // The other run starts after the change, so only this one records it.
        {"sh": format!(
            "echo 'nobody outside'' may read this' > ledger-''of-names.txt
             : > '{}'; n=0
             until [ $(ls ../tmp/oneharness-file-changes-*/taken | wc -l) -eq 2 ]; do
                 n=$((n + 1)); [ $n -lt 1200 ]; sleep 0.05
             done",
            start.display()
        )},
        {"say": {"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "c1", "content": "ok"}]}}},
        taken(2),
        {"say": {"type": "assistant", "message": {"content": [{"type": "text", "text": "held"}]}}},
        {"sh": until(&release)},
        {"say": {"type": "result", "result": "done"}},
    ]);
    std::fs::write(&steps, script.to_string()).unwrap();
    let other_steps = scratch.join("other-steps.json");
    let other_script = serde_json::json!([
        {"sh": until(&archived_first)},
        {"say": {"type": "result", "result": "done"}},
    ]);
    std::fs::write(&other_steps, other_script.to_string()).unwrap();
    // `$1` and `$2` are the two turns' steps, and the rest is the run both make.
    let both = format!(
        r#"cd "$_ONEHARNESS_DOMAIN_LIVE/work" || exit; first=$1; other=$2; shift 2
           ({start}; MOCK_TURN_STEPS=$other exec "$@" > "$other.out" 2>&1) &
           MOCK_TURN_STEPS=$first "$@"; ended=$?
           : > '{archived}'; wait $! && exit $ended"#,
        start = until(&start),
        archived = archived_first.display(),
    );
    let outside = scratch.join("outside.jsonl");
    // llmlint: ignore-block[e2e_not_mocked] These variables script the mock harness `World::new` configures in place of the paid Claude Code, which the deterministic gate cannot run; the area, the files, git, the snapshots and the encrypted store are all real.
    let mut child = cli()
        .args(["domain", "exec", "hidden", "--config"])
        .arg(&world.config)
        .args(["--", "sh", "-c"])
        .arg(both)
        .arg("sh")
        .args([&steps, &other_steps])
        .arg("env")
        .arg(format!(
            "MOCK_CLAUDE_VERSION={}",
            oneharness_e2e::SEALED_CLAUDE_VERSION
        ))
        .arg(concat!(
            r#"MOCK_BILLING_ACCOUNT={"apiKeySource":"ANTHROPIC_API_KEY","#,
            r#""apiProvider":"firstParty","tokenSource":"none"}"#
        ))
        .arg("ANTHROPIC_API_KEY=synthetic-key")
        .arg(binary("oneharness"))
        .args(["run", "--config"])
        .arg(&world.config)
        .args([
            "--prompt",
            "seal",
            "--timeout",
            "120",
            "--stream",
            "--events",
        ])
        .args(["--format", "json"])
        .stdout(std::fs::File::create(&outside).unwrap())
        .stderr(std::fs::File::create(scratch.join("outside.err")).unwrap())
        .spawn()
        .unwrap();
    // llmlint: ignore-end[e2e_not_mocked]

    // While the turn runs: its change has been read and handed on.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let streamed = || std::fs::read_to_string(&outside).unwrap();
    while !streamed().contains("files_changed") {
        assert!(
            std::time::Instant::now() < deadline && child.try_wait().unwrap().is_none(),
            "the change was never streamed: {}\n{}",
            streamed(),
            std::fs::read_to_string(scratch.join("outside.err")).unwrap()
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let words = [name, content];
    let mut found = Vec::new();
    leaks(scratch, &words, false, &mut found);
    assert_eq!(found, Vec::<PathBuf>::new(), "during the turn");
    std::fs::write(&release, "").unwrap();
    assert!(child.wait().unwrap().success(), "{}", streamed());
    leaks(scratch, &words, true, &mut found);
    assert_eq!(found, Vec::<PathBuf>::new(), "after the turn");

    // Outside, a change is its kind and its size.
    let lines: Vec<Value> = streamed()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let report = &lines.last().unwrap()["report"];
    let shaped: Vec<&Value> = lines
        .iter()
        .map(|line| &line["event"])
        .chain(report["results"][0]["events"].as_array().unwrap())
        .filter(|event| event["kind"] == "files_changed")
        .collect();
    assert_eq!(shaped.len(), 2, "live and in the report: {lines:#?}");
    for event in shaped {
        assert!(event["chars"].as_u64().unwrap() > 100, "{event}");
        assert!(
            event["input"].is_null() && event["output"].is_null(),
            "{event}"
        );
    }

    // Inside, it is whole.
    let stored = world.stored("history/history", "history");
    assert_eq!(stored.len(), 2, "one session for each run");
    let changed = |record: &Value| record["event"]["kind"] == "files_changed";
    let mut recorded: Vec<Vec<Value>> = stored
        .keys()
        .map(|id| {
            let shown = world.show(id);
            assert!(shown.status.success(), "{shown:?}");
            String::from_utf8(shown.stdout)
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        })
        .collect();
    recorded.retain(|records| records.iter().any(changed));
    assert_eq!(recorded.len(), 1, "the first run's alone: {recorded:#?}");
    let records = recorded.remove(0);
    let event = &records.iter().find(|record| changed(record)).unwrap()["event"];
    assert_eq!(event["input"]["files"][0]["path"], name, "{event}");
    assert_eq!(event["input"]["files"][0]["status"], "added");
    assert_eq!(event["input"]["tool_call_ids"], serde_json::json!(["c1"]));
    assert!(event["output"].as_str().unwrap().contains(content));
    let archived: Vec<&str> = records
        .iter()
        .filter_map(|record| record["path"].as_str())
        .collect();
    assert!(
        archived.contains(&format!("work/{name}").as_str()),
        "{archived:?}"
    );
    assert!(
        !archived.iter().any(|path| path.contains("file-changes")),
        "{archived:?}"
    );
}
