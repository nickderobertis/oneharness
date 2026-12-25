//! Domain journeys for a domain's shared files: each kept encrypted in the
//! domain store, decrypted into every live area `oneharness domain exec`
//! opens (`$ONEHARNESS_DOMAIN_FILES`), sealed back when the area closes —
//! with a conflicting copy where another area changed it first — and read by
//! the domain's export checks, whose cached pass answers for their content.
#![cfg(unix)]

use oneharness_core::io::scratch::ScratchDir;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn binary(name: &str) -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(name)
}

/// Text only the shared file ever holds.
const CANARY: &str = "SHARED-FILE-CANARY-7f3c";

struct World {
    dir: ScratchDir,
    races: std::cell::Cell<u32>,
}

impl World {
    fn new(tag: &str) -> World {
        let dir = ScratchDir::new(&format!("domain-files-{tag}")).unwrap();
        let world = World {
            dir,
            races: std::cell::Cell::new(0),
        };
        std::fs::create_dir_all(world.path("tmp")).unwrap();
        // The check reads the shared file where its export says it is, and
        // passes whatever it finds: every run of it is logged.
        world.script(
            "check",
            &format!(
                r#"cat > /dev/null
printf 'run ' >> '{runs}'
{{ cat "$ONEHARNESS_DOMAIN_FILES/terms.yaml" 2>/dev/null || printf 'unreadable'; }} | tr -d '\n' >> '{runs}'
echo >> '{runs}'
exit 0"#,
                runs = world.path("runs").display(),
            ),
        );
        std::fs::write(
            world.config(),
            format!(
                r#"
[domains.phi]
root = '{root}'
key = {{ file = '{key}' }}
files = ["terms.yaml"]
[[domains.phi.export.branch]]
name = "reads-terms"
command = ['{check}']
cacheable = true
"#,
                root = world.root().display(),
                key = world.path("key").display(),
                check = world.path("check").display(),
            ),
        )
        .unwrap();
        let initialized = world
            .cli()
            .args(["domain", "init", "phi", "--json", "--config"])
            .arg(world.config())
            .output()
            .unwrap();
        assert!(initialized.status.success(), "{initialized:?}");
        world
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn config(&self) -> PathBuf {
        self.path("oneharness.toml")
    }

    fn root(&self) -> PathBuf {
        self.path("root")
    }

    fn script(&self, name: &str, body: &str) -> PathBuf {
        let path = self.path(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn cli(&self) -> Command {
        let mut command = Command::new(binary("oneharness"));
        for (key, _) in std::env::vars_os() {
            let key = key.to_string_lossy();
            if key.starts_with("ONEHARNESS_") || key.starts_with("MOCK_") {
                command.env_remove(&*key);
            }
        }
        command
            .env("TMPDIR", self.path("tmp"))
            .current_dir(&*self.dir);
        command
    }

    /// `oneharness domain exec phi -- sh -c <script>`.
    fn exec(&self, script: &str) -> Command {
        let mut command = self.cli();
        command
            .args(["domain", "exec", "phi", "--config"])
            .arg(self.config())
            .args(["--", "sh", "-c", script]);
        command
    }

    fn run(&self, script: &str) -> Output {
        let output = self.exec(script).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        output
    }

    /// The shared file as an area opened now reads it.
    fn read_shared(&self) -> String {
        let output = self.run(r#"cat "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#);
        String::from_utf8(output.stdout).unwrap()
    }

    fn export(&self, in_area: bool) -> Output {
        let input = self.path("export.json");
        std::fs::write(&input, r#"{"content":{"branch":"synthetic"}}"#).unwrap();
        let oh = binary("oneharness");
        let export = format!(
            "'{oh}' domain export --domain phi --kind branch --input '{input}' --config '{config}'",
            oh = oh.display(),
            input = input.display(),
            config = self.config().display(),
        );
        if in_area {
            self.exec(&export).output().unwrap()
        } else {
            self.cli()
                .args([
                    "domain", "export", "--domain", "phi", "--kind", "branch", "--input",
                ])
                .arg(&input)
                .arg("--config")
                .arg(self.config())
                .output()
                .unwrap()
        }
    }

    fn runs(&self) -> Vec<String> {
        std::fs::read_to_string(self.path("runs"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn cached_passes(&self) -> usize {
        std::fs::read_dir(self.root().join("history/export-cache")).map_or(0, Iterator::count)
    }

    fn live_areas(&self) -> usize {
        std::fs::read_dir(self.root().join("live")).map_or(0, Iterator::count)
    }

    /// Two areas open at once, running `first` and then `second` while both
    /// are open; `first` closes before `second`. Returns both closes' stderr
    /// and the second area's id.
    fn race(&self, first: &str, second: &str) -> (String, String, String) {
        let tag = self.races.get() + 1;
        self.races.set(tag);
        let marker = |name: &str| self.path(&format!("race{tag}-{name}"));
        let wrap = |script: &str, side: &str| {
            format!(
                r#"basename "$_ONEHARNESS_DOMAIN_LIVE" > '{id}' && {{ {script}; }} && touch '{ready}' && while [ ! -e '{go}' ]; do sleep 0.05; done"#,
                id = marker(&format!("{side}-id")).display(),
                ready = marker(&format!("{side}-ready")).display(),
                go = marker(&format!("{side}-go")).display(),
            )
        };
        let spawn = |script: String| self.exec(&script).stderr(Stdio::piped()).spawn().unwrap();
        let a = spawn(wrap(first, "a"));
        self.wait_for(&format!("race{tag}-a-ready"));
        let b = spawn(wrap(second, "b"));
        self.wait_for(&format!("race{tag}-b-ready"));
        std::fs::write(marker("a-go"), "").unwrap();
        let a = a.wait_with_output().unwrap();
        assert!(a.status.success(), "{a:?}");
        std::fs::write(marker("b-go"), "").unwrap();
        let b = b.wait_with_output().unwrap();
        assert!(b.status.success(), "{b:?}");
        let id = std::fs::read_to_string(marker("b-id")).unwrap();
        (
            String::from_utf8_lossy(&a.stderr).trim().to_string(),
            String::from_utf8_lossy(&b.stderr).trim().to_string(),
            id.trim().to_string(),
        )
    }

    /// The names the domain store holds for shared files.
    fn stored(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.root().join("files"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
            .filter(|name| !name.starts_with('.'))
            .collect();
        names.sort();
        names
    }

    fn wait_for(&self, name: &str) {
        let path = self.path(name);
        for _ in 0..1500 {
            if path.exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("{name} never appeared");
    }
}

/// Every regular file under `dir`, with its contents.
fn files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            found.extend(files(&entry.path()));
        } else if kind.is_file() {
            found.push((
                entry.path(),
                std::fs::read(entry.path()).unwrap_or_default(),
            ));
        }
    }
    found
}

fn holds(bytes: &[u8], text: &str) -> bool {
    bytes
        .windows(text.len())
        .any(|window| window == text.as_bytes())
}

#[test]
fn a_shared_file_moves_between_live_areas_encrypted_and_a_late_edit_becomes_a_conflict() {
    let world = World::new("shared");
    // Nothing stored yet: the first area finds no file, and seeds one.
    let seeded = world.run(&format!(
        r#"test ! -e "$ONEHARNESS_DOMAIN_FILES/terms.yaml" && printf 'version: one\n{CANARY}\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#
    ));
    let stderr = String::from_utf8_lossy(&seeded.stderr);
    assert!(
        stderr.contains("domain files sealed: terms.yaml"),
        "{stderr}"
    );
    assert!(!stderr.contains(CANARY));
    assert_eq!(world.read_shared(), format!("version: one\n{CANARY}\n"));
    // An edit made in one area is what the area opened after it reads.
    world.run(r#"printf 'version: two\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#);
    assert_eq!(world.read_shared(), "version: two\n");
    // An area that changed nothing seals nothing.
    let untouched = world.run("true");
    assert!(!String::from_utf8_lossy(&untouched.stderr).contains("domain files"));

    // Two areas open at once, each editing the file: the first to close
    // stores its version, the second's is kept beside it as a conflict.
    let first = world
        .exec(&format!(
            r#"printf 'version: first\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml" && touch '{a}' && while [ ! -e '{go_a}' ]; do sleep 0.05; done"#,
            a = world.path("a-ready").display(),
            go_a = world.path("go-a").display(),
        ))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    world.wait_for("a-ready");
    let second = world
        .exec(&format!(
            r#"basename "$_ONEHARNESS_DOMAIN_LIVE" > '{id}' && printf 'version: second\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml" && touch '{b}' && while [ ! -e '{go_b}' ]; do sleep 0.05; done"#,
            id = world.path("second-id").display(),
            b = world.path("b-ready").display(),
            go_b = world.path("go-b").display(),
        ))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    world.wait_for("b-ready");
    std::fs::write(world.path("go-a"), "").unwrap();
    let first = first.wait_with_output().unwrap();
    assert!(first.status.success(), "{first:?}");
    std::fs::write(world.path("go-b"), "").unwrap();
    let second = second.wait_with_output().unwrap();
    assert!(second.status.success(), "{second:?}");
    let second_id = std::fs::read_to_string(world.path("second-id")).unwrap();
    let conflict = format!("terms.yaml.conflict-{}", second_id.trim());
    let first_said = String::from_utf8_lossy(&first.stderr);
    let second_said = String::from_utf8_lossy(&second.stderr);
    assert_eq!(
        first_said.trim(),
        "oneharness: domain files sealed: terms.yaml"
    );
    assert_eq!(
        second_said.trim(),
        format!("oneharness: domain files conflicted: {conflict}")
    );
    // Later areas read the first close's version, the conflict beside it.
    let listing = world.run(&format!(
        r#"cat "$ONEHARNESS_DOMAIN_FILES/terms.yaml" && cat "$ONEHARNESS_DOMAIN_FILES/{conflict}""#
    ));
    assert_eq!(
        String::from_utf8_lossy(&listing.stdout),
        "version: first\nversion: second\n"
    );
    assert_eq!(world.live_areas(), 0);
}

#[test]
fn a_shared_files_plaintext_exists_only_in_open_live_areas() {
    let world = World::new("canary");
    let temp = std::env::temp_dir();
    let temp_before: std::collections::BTreeSet<_> = std::fs::read_dir(&temp)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    let scratch_before = files(&world.dir);
    // While the area is open its plaintext is there, and only there.
    world.run(&format!(
        r#"printf '{CANARY}\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml" && grep -rl '{CANARY}' '{scratch}' > '{seen}' || true"#,
        scratch = world.dir.display(),
        seen = world.path("seen-open").display(),
    ));
    let seen_open = std::fs::read_to_string(world.path("seen-open")).unwrap();
    let live = world.root().join("live");
    assert!(
        seen_open
            .lines()
            .all(|path| Path::new(path).starts_with(&live)),
        "{seen_open}"
    );
    assert!(seen_open
        .lines()
        .any(|path| path.ends_with("files/terms.yaml")));
    // Once it closes, nothing anywhere holds it: the store's copy is
    // ciphertext, and no new file outside the domain was left behind.
    world.run("true");
    for (path, bytes) in files(&world.dir) {
        assert!(
            !holds(&bytes, CANARY),
            "{} holds the canary",
            path.display()
        );
    }
    let stored = world.root().join("files/terms.yaml");
    assert!(stored.is_file());
    let outside_before: Vec<_> = scratch_before
        .iter()
        .map(|(path, _)| path.clone())
        .filter(|path| !path.starts_with(world.root()))
        .collect();
    let outside_after: Vec<_> = files(&world.dir)
        .into_iter()
        .map(|(path, _)| path)
        .filter(|path| {
            !path.starts_with(world.root()) && !path.starts_with(world.path("seen-open"))
        })
        .collect();
    assert_eq!(outside_before, outside_after);
    for entry in std::fs::read_dir(&temp).unwrap().flatten() {
        if !temp_before.contains(&entry.path())
            && entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            let bytes = std::fs::read(entry.path()).unwrap_or_default();
            assert!(!holds(&bytes, CANARY), "{}", entry.path().display());
        }
    }
    assert_eq!(world.live_areas(), 0);
}

#[test]
fn export_checks_read_the_shared_files_and_a_pass_answers_for_their_content() {
    let world = World::new("export");
    world.run(r#"printf 'terms: one\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#);
    // Outside any area the export opens one for its checks, which read the
    // file through ONEHARNESS_DOMAIN_FILES.
    let first = world.export(false);
    assert!(first.status.success(), "{first:?}");
    assert_eq!(world.runs(), ["run terms: one"]);
    assert_eq!(world.cached_passes(), 1);
    // An identical export under unchanged files is answered from the cache.
    assert!(world.export(false).status.success());
    assert!(world.export(true).status.success());
    assert_eq!(world.runs().len(), 1);
    // Once the file changes, the same export runs its check again.
    world.run(r#"printf 'terms: two\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#);
    assert!(world.export(false).status.success());
    assert_eq!(world.runs(), ["run terms: one", "run terms: two"]);
    assert_eq!(world.cached_passes(), 2);
    // With the file unreadable where the checks run, no key exists: every
    // repeat runs the check and no pass is stored.
    let oh = binary("oneharness");
    let input = world.path("export.json");
    let unreadable = world.run(&format!(
        r#"chmod 000 "$ONEHARNESS_DOMAIN_FILES/terms.yaml"
for i in 1 2; do '{oh}' domain export --domain phi --kind branch --input '{input}' --config '{config}' || exit 1; done
chmod 600 "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#,
        oh = oh.display(),
        input = input.display(),
        config = world.config().display(),
    ));
    assert!(unreadable.status.success(), "{unreadable:?}");
    assert_eq!(
        world.runs(),
        [
            "run terms: one",
            "run terms: two",
            "run unreadable",
            "run unreadable"
        ]
    );
    assert_eq!(world.cached_passes(), 2);
    assert_eq!(world.live_areas(), 0);
}

#[test]
fn a_conflicting_copy_is_edited_raced_and_deleted_like_the_file_it_stands_for() {
    let world = World::new("copies");
    world.run(r#"printf 'base\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#);
    let (_, said, id) = world.race(
        r#"printf 'first\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#,
        r#"printf 'second\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#,
    );
    let conflict = format!("terms.yaml.conflict-{id}");
    assert_eq!(
        said,
        format!("oneharness: domain files conflicted: {conflict}")
    );
    // A later area edits the conflicting copy: it seals back under its own
    // name, as the file it stands for would.
    let edited = world.run(&format!(
        r#"printf 'merged\n' > "$ONEHARNESS_DOMAIN_FILES/{conflict}""#
    ));
    assert_eq!(
        String::from_utf8_lossy(&edited.stderr).trim(),
        format!("oneharness: domain files sealed: {conflict}")
    );
    let read = world.run(&format!(r#"cat "$ONEHARNESS_DOMAIN_FILES/{conflict}""#));
    assert_eq!(String::from_utf8_lossy(&read.stdout), "merged\n");
    // Two areas edit that copy at once: the second keeps a copy of its own
    // of the declared file, so the first's edit is not overwritten.
    let (first, second, id2) = world.race(
        &format!(r#"printf 'copy-a\n' > "$ONEHARNESS_DOMAIN_FILES/{conflict}""#),
        &format!(r#"printf 'copy-b\n' > "$ONEHARNESS_DOMAIN_FILES/{conflict}""#),
    );
    let conflict2 = format!("terms.yaml.conflict-{id2}");
    assert_eq!(
        first,
        format!("oneharness: domain files sealed: {conflict}")
    );
    assert_eq!(
        second,
        format!("oneharness: domain files conflicted: {conflict2}")
    );
    let both = world.run(&format!(
        r#"cat "$ONEHARNESS_DOMAIN_FILES/{conflict}" "$ONEHARNESS_DOMAIN_FILES/{conflict2}""#
    ));
    assert_eq!(String::from_utf8_lossy(&both.stdout), "copy-a\ncopy-b\n");
    let mut expected = vec![
        "terms.yaml".to_string(),
        conflict.clone(),
        conflict2.clone(),
    ];
    expected.sort();
    assert_eq!(world.stored(), expected);
    // Deleting the file and its copies in an area removes each from the
    // store, and the next area finds none of them.
    let deleted = world.run(r#"rm "$ONEHARNESS_DOMAIN_FILES"/terms.yaml*"#);
    let said = String::from_utf8_lossy(&deleted.stderr);
    for name in &expected {
        assert!(said.contains(name.as_str()), "{said}");
    }
    assert!(world.stored().is_empty(), "{:?}", world.stored());
    let empty = world.run(r#"ls -A "$ONEHARNESS_DOMAIN_FILES""#);
    assert_eq!(String::from_utf8_lossy(&empty.stdout), "");
    assert_eq!(world.live_areas(), 0);
}

#[test]
fn a_tampered_stored_file_opens_no_area_and_reveals_nothing() {
    let world = World::new("tampered");
    world.run(&format!(
        r#"printf '{CANARY}\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#
    ));
    let stored = world.root().join("files/terms.yaml");
    let original = std::fs::read(&stored).unwrap();
    // A frame's tag and length, its nonce, its ciphertext, then the version id.
    let flipped = |at: usize| {
        let mut changed = original.clone();
        changed[at] ^= 1;
        changed
    };
    let last = original.len() - 1;
    for (label, tampered) in [
        ("not a stored record", b"not json".to_vec()),
        (
            "an older record with a short nonce",
            serde_json::json!({
                "version": "0198f0d0-7b31-7000-8000-000000000001",
                "nonce": [1, 2, 3],
                "data": [4],
            })
            .to_string()
            .into_bytes(),
        ),
        ("another kind of object", flipped(3)),
        ("a changed nonce", flipped(12)),
        ("a changed ciphertext", flipped(36)),
        ("a record cut short", original[..last].to_vec()),
        ("another version's binding", flipped(last)),
    ] {
        std::fs::write(&stored, &tampered).unwrap();
        let ran = world.path("ran");
        let output = world
            .exec(&format!(r#"touch '{}'"#, ran.display()))
            .output()
            .unwrap();
        assert!(!output.status.success(), "{label}: {output:?}");
        assert!(!ran.exists(), "{label}: the command ran");
        assert!(
            !holds(&output.stdout, CANARY) && !holds(&output.stderr, CANARY),
            "{label}"
        );
        assert_eq!(world.live_areas(), 0, "{label}");
        assert_eq!(std::fs::read(&stored).unwrap(), tampered, "{label}");
    }
    std::fs::write(&stored, &original).unwrap();
    assert_eq!(world.read_shared(), format!("{CANARY}\n"));
}

#[test]
fn a_close_whose_record_is_missing_or_forged_seals_nothing_and_still_removes_the_area() {
    let world = World::new("record");
    world.run(r#"printf 'kept\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#);
    let stored = world.root().join("files/terms.yaml");
    let before = std::fs::read(&stored).unwrap();
    let edit = format!(r#"printf '{CANARY}\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#);
    // With no record of what the area read, nothing is known to have
    // changed: the close seals nothing and the stored version stands.
    let missing = world.run(&format!(
        r#"{edit} && rm "$_ONEHARNESS_DOMAIN_LIVE/files-state.json""#
    ));
    assert!(!String::from_utf8_lossy(&missing.stderr).contains("domain files"));
    assert_eq!(std::fs::read(&stored).unwrap(), before);
    // A record that is not one, or that names anything but a declared file
    // or a copy of one, fails the close — and the area, with every
    // plaintext in it, is removed all the same.
    for (label, record) in [
        ("not a record", "not json".to_string()),
        (
            "a path out of the files",
            r#"{"../files/evil":{"state":"absent"}}"#.to_string(),
        ),
        (
            "an undeclared name",
            r#"{"evil":{"state":"absent"}}"#.to_string(),
        ),
        (
            "a copy with no area id",
            r#"{"terms.yaml.conflict-":{"state":"absent"}}"#.to_string(),
        ),
    ] {
        let output = world
            .exec(&format!(
                r#"{edit} && printf x > "$ONEHARNESS_DOMAIN_FILES/evil" && printf 'x' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml.conflict-" && printf '%s' '{record}' > "$_ONEHARNESS_DOMAIN_LIVE/files-state.json""#
            ))
            .output()
            .unwrap();
        assert!(!output.status.success(), "{label}: {output:?}");
        assert_eq!(world.live_areas(), 0, "{label}");
        assert_eq!(world.stored(), ["terms.yaml"], "{label}");
        assert_eq!(std::fs::read(&stored).unwrap(), before, "{label}");
        for (path, bytes) in files(&world.dir) {
            assert!(!holds(&bytes, CANARY), "{label}: {}", path.display());
        }
    }
    assert_eq!(world.read_shared(), "kept\n");
}

#[test]
fn a_link_or_directory_in_place_of_a_shared_file_is_refused_and_never_read() {
    let world = World::new("links");
    world.run(r#"printf 'kept\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#);
    let stored = world.root().join("files/terms.yaml");
    let before = std::fs::read(&stored).unwrap();
    let elsewhere = world.path("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("terms.yaml"), format!("{CANARY}\n")).unwrap();
    for (label, script) in [
        (
            "a link in place of the file",
            format!(
                r#"rm "$ONEHARNESS_DOMAIN_FILES/terms.yaml" && ln -s '{}' "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#,
                elsewhere.join("terms.yaml").display()
            ),
        ),
        (
            "a directory in place of the file",
            r#"rm "$ONEHARNESS_DOMAIN_FILES/terms.yaml" && mkdir "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#
                .to_string(),
        ),
        (
            "a link in place of the files directory",
            format!(
                r#"mv "$ONEHARNESS_DOMAIN_FILES" "$_ONEHARNESS_DOMAIN_LIVE/moved" && ln -s '{}' "$ONEHARNESS_DOMAIN_FILES""#,
                elsewhere.display()
            ),
        ),
    ] {
        let output = world.exec(&script).output().unwrap();
        assert!(!output.status.success(), "{label}: {output:?}");
        assert_eq!(world.live_areas(), 0, "{label}");
        assert_eq!(std::fs::read(&stored).unwrap(), before, "{label}");
        assert_eq!(world.stored(), ["terms.yaml"], "{label}");
    }
    // What the link pointed at is untouched, and never became the file.
    assert_eq!(
        std::fs::read_to_string(elsewhere.join("terms.yaml")).unwrap(),
        format!("{CANARY}\n")
    );
    assert_eq!(world.read_shared(), "kept\n");
}

#[test]
fn a_deletion_that_loses_a_race_leaves_the_newer_version_stored() {
    let world = World::new("delete-race");
    world.run(r#"printf 'base\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#);
    // One area edits the file and closes first; another, open at the same
    // time, deleted it. The edit is the newer version: the deletion, having
    // no content to keep as a copy, changes nothing and reports nothing.
    let (edited, deleted, _) = world.race(
        r#"printf 'newer\n' > "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#,
        r#"rm "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#,
    );
    assert_eq!(edited, "oneharness: domain files sealed: terms.yaml");
    assert_eq!(deleted, "");
    assert_eq!(world.stored(), ["terms.yaml"]);
    assert_eq!(world.read_shared(), "newer\n");
    assert_eq!(world.live_areas(), 0);
}

impl World {
    /// `oneharness domain put phi <file> --from <from>` from outside the
    /// domain, `stdin` piped in.
    fn put(&self, file: &str, from: &str, stdin: &[u8]) -> Output {
        use std::io::Write;
        let mut child = self
            .cli()
            .args(["domain", "put", "phi", file, "--from", from, "--config"])
            .arg(self.config())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(stdin).unwrap();
        child.wait_with_output().unwrap()
    }

    /// The shared file's bytes as an area opened now reads them.
    fn read_bytes(&self) -> Vec<u8> {
        self.run(r#"cat "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#)
            .stdout
    }

    fn audit_log(&self) -> Vec<u8> {
        std::fs::read(self.root().join("audit.jsonl")).unwrap_or_default()
    }
}

/// A store's answer: exit 0 and nothing on either stream.
fn answered_as_stored(output: &Output) {
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
}

#[test]
fn put_stores_a_declared_file_from_a_path_or_stdin_that_a_later_area_reads_verbatim() {
    // Bytes no text decoding would keep verbatim.
    let bytes = [CANARY.as_bytes(), b"\n\x00\xff\xfe binary\r\n"].concat();
    let by_path = World::new("put-path");
    let source = by_path.path("terms-source");
    std::fs::write(&source, &bytes).unwrap();
    answered_as_stored(&by_path.put("terms.yaml", &source.display().to_string(), b""));
    assert_eq!(by_path.stored(), ["terms.yaml"]);
    assert_eq!(by_path.live_areas(), 0);
    assert_eq!(by_path.read_bytes(), bytes);
    // Stored encrypted: the plaintext is nowhere under the root.
    assert!(files(&by_path.root())
        .iter()
        .all(|(_, content)| !holds(content, CANARY)));

    let by_stdin = World::new("put-stdin");
    answered_as_stored(&by_stdin.put("terms.yaml", "-", &bytes));
    assert_eq!(by_stdin.read_bytes(), bytes);
}

#[test]
fn put_keeps_a_stored_version_and_answers_as_a_store_does_without_decrypting_it() {
    let world = World::new("put-kept");
    answered_as_stored(&world.put("terms.yaml", "-", b"first\n"));
    let stored = world.root().join("files/terms.yaml");
    let first = std::fs::read(&stored).unwrap();
    // A second put of different bytes answers exactly as the first did, and
    // the stored version is the first one, byte for byte.
    answered_as_stored(&world.put("terms.yaml", "-", b"second\n"));
    assert_eq!(std::fs::read(&stored).unwrap(), first);
    assert_eq!(world.read_bytes(), b"first\n");
    // A stored version no key decrypts gets the same answer, so the put never
    // decrypted it, and it is left as it was with no audit entry written.
    std::fs::write(&stored, b"not a stored record").unwrap();
    let audit = world.audit_log();
    answered_as_stored(&world.put("terms.yaml", "-", b"third\n"));
    assert_eq!(std::fs::read(&stored).unwrap(), b"not a stored record");
    assert_eq!(world.audit_log(), audit);
    assert_eq!(world.live_areas(), 0);
}

// inotify reports opens even when a caller reads valid ciphertext and discards it;
// permission-only checks would let a privileged CLI process bypass the proof.
#[cfg(target_os = "linux")]
#[test]
fn put_never_opens_an_existing_valid_stored_version() {
    use std::ffi::CString;
    use std::io::Read;
    use std::os::fd::FromRawFd;
    use std::os::unix::ffi::OsStrExt;

    let world = World::new("put-no-open");
    answered_as_stored(&world.put("terms.yaml", "-", b"first\n"));
    assert_eq!(world.read_bytes(), b"first\n");
    let stored = world.root().join("files/terms.yaml");
    let first = std::fs::read(&stored).unwrap();
    let path = CString::new(stored.as_os_str().as_bytes()).unwrap();
    // SAFETY: inotify_init1 takes only the documented flags and no pointers.
    let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    assert!(fd >= 0, "{}", std::io::Error::last_os_error());
    // SAFETY: fd is a newly created descriptor, owned only by this File.
    let mut watcher = unsafe { std::fs::File::from_raw_fd(fd) };
    // SAFETY: path is a live, NUL-terminated string; fd remains open above.
    let watch =
        unsafe { libc::inotify_add_watch(fd, path.as_ptr(), libc::IN_OPEN | libc::IN_ACCESS) };
    assert!(watch >= 0, "{}", std::io::Error::last_os_error());

    answered_as_stored(&world.put("terms.yaml", "-", b"replacement\n"));
    // A completed subprocess leaves its events queued synchronously; checking
    // before our own read distinguishes its access from the positive control.
    let mut events = [0_u8; 4096];
    let error = watcher
        .read(&mut events)
        .expect_err("put opened or read the stored version");
    assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
    assert_eq!(std::fs::read(&stored).unwrap(), first);
    assert!(
        watcher.read(&mut events).unwrap() > 0,
        "the observer must detect a real read of the valid stored version"
    );
    assert_eq!(world.read_bytes(), b"first\n");
}

#[test]
fn put_refuses_an_undeclared_name_or_a_missing_source_and_stores_nothing() {
    let world = World::new("put-refused");
    let source = world.path("terms-source");
    std::fs::write(&source, CANARY).unwrap();
    for (label, file, from) in [
        ("undeclared", "other.yaml", source.display().to_string()),
        ("traversal", "../terms.yaml", source.display().to_string()),
        (
            "missing source",
            "terms.yaml",
            world.path("absent").display().to_string(),
        ),
    ] {
        let output = world.put(file, &from, b"");
        assert_eq!(output.status.code(), Some(2), "{label}: {output:?}");
        assert!(output.stdout.is_empty(), "{label}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(stderr.lines().count(), 1, "{label}: {stderr}");
        assert!(
            !stderr.contains(&*world.root().to_string_lossy()),
            "{label}: {stderr}"
        );
        assert!(world.stored().is_empty(), "{label}");
    }
    let absent = world.run(r#"test ! -e "$ONEHARNESS_DOMAIN_FILES/terms.yaml" && echo absent"#);
    assert_eq!(absent.stdout, b"absent\n");
}

#[test]
fn put_into_an_uninitialized_domain_is_refused_and_creates_nothing() {
    let world = World::new("put-uninit");
    std::fs::remove_dir_all(world.root()).unwrap();
    let output = world.put("terms.yaml", "-", CANARY.as_bytes());
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("not initialized"));
    assert!(!world.root().exists());
}

/// Each refusal of a put that reaches the store: exit 2, one line on stderr
/// naming no path under the root, nothing on stdout.
fn refused(output: &Output, world: &World, label: &str) {
    assert_eq!(output.status.code(), Some(2), "{label}: {output:?}");
    assert!(output.stdout.is_empty(), "{label}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(stderr.lines().count(), 1, "{label}: {stderr}");
    assert!(
        !stderr.contains(&*world.root().to_string_lossy()),
        "{label}: {stderr}"
    );
}

#[test]
fn put_refuses_an_unreadable_key_or_stdin_and_a_store_it_cannot_place_and_changes_nothing() {
    // No key: refused before anything is stored.
    let world = World::new("put-no-key");
    let key = std::fs::read(world.path("key")).unwrap();
    std::fs::remove_file(world.path("key")).unwrap();
    let output = world.put("terms.yaml", "-", CANARY.as_bytes());
    refused(&output, &world, "no key");
    assert!(String::from_utf8_lossy(&output.stderr).contains("key cannot be read"));
    assert!(world.stored().is_empty());
    std::fs::write(world.path("key"), &key).unwrap();
    std::fs::set_permissions(world.path("key"), std::fs::Permissions::from_mode(0o600)).unwrap();

    // Standard input that cannot be read (a directory) is the source's refusal.
    let output = world
        .cli()
        .args([
            "domain",
            "put",
            "phi",
            "terms.yaml",
            "--from",
            "-",
            "--config",
        ])
        .arg(world.config())
        .stdin(Stdio::from(std::fs::File::open(world.path("tmp")).unwrap()))
        .output()
        .unwrap();
    refused(&output, &world, "unreadable stdin");
    assert!(String::from_utf8_lossy(&output.stderr).contains("`--from`"));
    assert!(world.stored().is_empty());

    // A link or a directory where the stored file goes is never followed,
    // replaced or written through.
    let files = world.root().join("files");
    std::fs::create_dir_all(&files).unwrap();
    let outside = world.path("outside");
    std::fs::write(&outside, "outside").unwrap();
    std::os::unix::fs::symlink(&outside, files.join("terms.yaml")).unwrap();
    refused(
        &world.put("terms.yaml", "-", CANARY.as_bytes()),
        &world,
        "link",
    );
    assert!(std::fs::symlink_metadata(files.join("terms.yaml"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(std::fs::read(&outside).unwrap(), b"outside");
    std::fs::remove_file(files.join("terms.yaml")).unwrap();
    std::fs::create_dir(files.join("terms.yaml")).unwrap();
    refused(
        &world.put("terms.yaml", "-", CANARY.as_bytes()),
        &world,
        "directory",
    );
    assert!(files.join("terms.yaml").is_dir());
    std::fs::remove_dir(files.join("terms.yaml")).unwrap();

    // A file where the store's history directory goes: the store does not
    // open, and nothing is stored.
    let history = world.root().join("history");
    std::fs::remove_dir_all(&history).unwrap();
    std::fs::write(&history, "not a directory").unwrap();
    refused(
        &world.put("terms.yaml", "-", CANARY.as_bytes()),
        &world,
        "history",
    );
    assert!(world.stored().is_empty());
    std::fs::remove_file(&history).unwrap();

    // A file where the store's files directory goes: no lock, nothing stored.
    std::fs::remove_dir_all(&files).unwrap();
    std::fs::write(&files, "not a directory").unwrap();
    refused(
        &world.put("terms.yaml", "-", CANARY.as_bytes()),
        &world,
        "files",
    );
    assert_eq!(std::fs::read(&files).unwrap(), b"not a directory");
}

#[test]
fn put_into_a_root_that_is_no_directory_is_refused_and_leaves_it() {
    let world = World::new("put-root-file");
    std::fs::remove_dir_all(world.root()).unwrap();
    std::fs::write(world.root(), "not a root").unwrap();
    refused(
        &world.put("terms.yaml", "-", CANARY.as_bytes()),
        &world,
        "root",
    );
    assert_eq!(std::fs::read(world.root()).unwrap(), b"not a root");
}

#[test]
fn both_documents_state_the_put_surface_the_binary_parses() {
    // Every argument and option `domain put --help` lists is in each
    // document's synopsis, and the synopsis names nothing else.
    let world = World::new("put-docs");
    let help = world
        .cli()
        .args(["domain", "put", "--help"])
        .output()
        .unwrap();
    assert!(help.status.success(), "{help:?}");
    let help = String::from_utf8(help.stdout).unwrap();
    let mut parsed: Vec<String> = Vec::new();
    for line in help.lines().map(str::trim_start) {
        let word = line.split("  ").next().unwrap_or_default().trim();
        if word.starts_with('<') || (word.starts_with("--") && word != "--help") {
            parsed.push(word.to_string());
        }
    }
    assert_eq!(
        parsed,
        ["<DOMAIN>", "<FILE>", "--from <PATH|->", "--config <PATH>"],
        "{help}"
    );
    for (doc, text) in [
        (
            "docs/contract.md",
            include_str!("../../../docs/contract.md"),
        ),
        (
            "docs/confidentiality-domains.md",
            include_str!("../../../docs/confidentiality-domains.md"),
        ),
    ] {
        let synopsis = text
            .lines()
            .find(|line| line.starts_with("oneharness domain put "))
            .unwrap_or_else(|| panic!("{doc} has no `domain put` synopsis line"));
        let mut rest = synopsis
            .trim_start_matches("oneharness domain put ")
            .to_string();
        for word in &parsed {
            assert!(
                rest.contains(word.as_str()),
                "{doc}: {synopsis} lacks {word}"
            );
            rest = rest.replacen(word.as_str(), "", 1);
        }
        assert!(
            rest.chars().all(|c| " []".contains(c) || c == '.'),
            "{doc}: {synopsis} names more than the binary parses: {rest}"
        );
    }
}
