//! Domain journeys for a domain's shared files: each kept encrypted in the
//! domain store, decrypted into every live area `oneharness domain exec`
//! opens (`$ONEHARNESS_DOMAIN_FILES`), sealed back when the area closes —
//! with a conflicting copy where another area changed it first — and read by
//! the domain's export checks, whose cached pass answers for their content.

use oneharness_core::io::scratch::ScratchDir;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn binary(name: &str) -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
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
        // passes whatever it finds: every run of it is logged. On Windows it
        // reads through `cmd`'s `type`, which honours the file's DACL: MSYS
        // `cat` opens with backup intent, which an administrator's token (a
        // hosted runner's) lets past an entry denying it the file's data.
        // Path conversion is off for that one call, so `cmd` gets `/c` as
        // written whether or not the check inherits `MSYS_NO_PATHCONV`.
        let read = if cfg!(windows) {
            r#"MSYS_NO_PATHCONV=1 cmd /d /c type "$(cygpath -w "$ONEHARNESS_DOMAIN_FILES/terms.yaml")""#
        } else {
            r#"cat "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#
        };
        let check = world.script(
            "check",
            &format!(
                r#"cat > /dev/null
printf 'run ' >> '{runs}'
{{ {read} 2>/dev/null || printf 'unreadable'; }} | tr -d '\r\n' >> '{runs}'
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
                check = check.display(),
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
        oneharness_e2e::sh_fixture(&self.path(name), body)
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
            // Git for Windows' `sh` hands a `/`-led argument to a Windows
            // program as written, not as a path it rewrites.
            .env("MSYS_NO_PATHCONV", "1")
            // ...and its `ln -s` makes a real link, as on Unix, never a copy.
            .env("MSYS", "winsymlinks:nativestrict")
            .current_dir(&*self.dir);
        command
    }

    /// `oneharness domain exec phi -- <sh> -c <script>`.
    fn exec(&self, script: &str) -> Command {
        let mut command = self.cli();
        command
            .args(["domain", "exec", "phi", "--config"])
            .arg(self.config())
            .arg("--")
            .arg(oneharness_e2e::sh())
            .args(["-c", script]);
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
    // Unix by its mode; Windows, whose `sh` cannot take a file's reading
    // away, by an entry denying everyone its data, removed again after.
    let (deny, allow) = if cfg!(windows) {
        (
            r#"icacls "$ONEHARNESS_DOMAIN_FILES/terms.yaml" /deny '*S-1-1-0:(RD)' > /dev/null"#,
            r#"icacls "$ONEHARNESS_DOMAIN_FILES/terms.yaml" /remove:d '*S-1-1-0' > /dev/null"#,
        )
    } else {
        (
            r#"chmod 000 "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#,
            r#"chmod 600 "$ONEHARNESS_DOMAIN_FILES/terms.yaml""#,
        )
    };
    let unreadable = world.run(&format!(
        r#"{deny}
for i in 1 2; do '{oh}' domain export --domain phi --kind branch --input '{input}' --config '{config}' || exit 1; done
{allow}"#,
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
    let record: serde_json::Value = serde_json::from_slice(&original).unwrap();
    let with = |field: &str, value: serde_json::Value| {
        let mut changed = record.clone();
        changed[field] = value;
        serde_json::to_vec(&changed).unwrap()
    };
    let mut flipped = record["data"].as_array().unwrap().clone();
    flipped[0] = serde_json::json!((flipped[0].as_u64().unwrap() + 1) % 256);
    for (label, tampered) in [
        ("not a stored record", b"not json".to_vec()),
        ("a short nonce", with("nonce", serde_json::json!([1, 2, 3]))),
        (
            "a changed ciphertext",
            with("data", serde_json::json!(flipped)),
        ),
        (
            "another version's binding",
            with("version", serde_json::json!("forged-version")),
        ),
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

/// Owner-only domain files on Windows: every directory and file a domain
/// creates — its root, its store, its live areas and the shared files
/// decrypted into them, and the key `domain init` writes — carries a
/// protected DACL owned by the user that grants no account but that user and
/// `SYSTEM`, read here from the OS independently of the engine; and a key
/// file whose DACL grants another account is refused, naming it.
#[cfg(windows)]
mod windows_acl {
    use oneharness_core::io::scratch::ScratchDir;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        GetAce, GetSecurityDescriptorControl, SetFileSecurityW, ACE_HEADER, ACL,
        DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED,
    };

    /// The probe's environment: where it reports, and whether it writes the
    /// shared file.
    const PROBE: &str = "OH_ACL_PROBE_REPORT";
    const PROBE_WRITES: &str = "OH_ACL_PROBE_WRITES";
    const CANARY: &str = "WINDOWS-ACL-SHARED-CANARY";
    /// An object type GUID for the object ACE the key is loosened with (the
    /// directory schema's `user` class; a file's DACL gives it no meaning).
    const OBJECT_TYPE: &str = "bf967aba-0de6-11d0-a285-00aa003049e2";
    /// `BUILTIN\Users`, granted to the key to loosen it.
    const USERS: &str = "S-1-5-32-545";
    /// `BUILTIN\Administrators`, an account an elevated token can hand a file to.
    const ADMINISTRATORS: &str = "S-1-5-32-544";
    const SYSTEM: &str = "S-1-5-18";

    fn binary(name: &str) -> PathBuf {
        std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join(name)
    }

    /// The user this process runs as, by SID (`whoami`'s CSV, which no
    /// locale changes).
    fn current_user() -> String {
        let output = Command::new("whoami")
            .args(["/user", "/fo", "csv", "/nh"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let text = String::from_utf8(output.stdout).unwrap();
        let sid = text.trim().rsplit(',').next().unwrap().trim_matches('"');
        assert!(sid.starts_with("S-1-"), "{text}");
        sid.to_string()
    }

    /// What a path's security descriptor says: its owner, whether its DACL
    /// is protected from inheritance, and the SID each ACE grants.
    #[derive(Debug)]
    struct Acl {
        owner: String,
        protected: bool,
        /// `None` for a path with no DACL at all, which grants everyone.
        granted: Option<Vec<String>>,
    }

    fn sid_string(sid: PSID) -> String {
        let mut text: *mut u16 = std::ptr::null_mut();
        // SAFETY: `sid` is a valid SID inside a live descriptor; `text` is a
        // valid out pointer.
        assert_ne!(unsafe { ConvertSidToStringSidW(sid, &mut text) }, 0);
        let mut len = 0;
        // SAFETY: on success `text` is a NUL-terminated string.
        while unsafe { *text.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: the `len` units before the NUL are initialized.
        let string = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
        // SAFETY: the string was LocalAlloc'ed for this caller to free.
        unsafe { LocalFree(text.cast()) };
        string
    }

    fn acl(path: &Path) -> Acl {
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let (mut owner, mut dacl, mut descriptor): (PSID, *mut ACL, PSECURITY_DESCRIPTOR) = (
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        // SAFETY: the path is NUL-terminated; every out pointer is valid.
        let status = unsafe {
            GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                std::ptr::null_mut(),
                &mut dacl,
                std::ptr::null_mut(),
                &mut descriptor,
            )
        };
        assert_eq!(status, 0, "reading {}'s security", path.display());
        let (mut control, mut revision) = (0u16, 0u32);
        // SAFETY: `descriptor` is the live descriptor just returned.
        assert_ne!(
            unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) },
            0
        );
        let granted = (!dacl.is_null()).then(|| {
            // SAFETY: a non-null DACL points into the live descriptor.
            let count = unsafe { (*dacl).AceCount };
            (0..u32::from(count))
                .filter_map(|index| {
                    let mut ace: *mut c_void = std::ptr::null_mut();
                    // SAFETY: `index` is below the DACL's own ACE count.
                    assert_ne!(unsafe { GetAce(dacl, index, &mut ace) }, 0);
                    // SAFETY: every ACE begins with its header.
                    match unsafe { (*ace.cast::<ACE_HEADER>()).AceType } {
                        // A denying ACE grants nothing.
                        1 | 6 | 10 | 12 => None,
                        // An allowing ACE's SID follows its header and mask.
                        // SAFETY: the SID lies inside the ACE.
                        0 | 9 => Some(sid_string(unsafe { ace.cast::<u8>().add(8) }.cast())),
                        other => Some(format!("an ACE of type {other}")),
                    }
                })
                .collect()
        });
        let acl = Acl {
            owner: sid_string(owner),
            protected: control & SE_DACL_PROTECTED != 0,
            granted,
        };
        // SAFETY: the descriptor was LocalAlloc'ed for this caller to free,
        // and nothing read from it is used past here.
        unsafe { LocalFree(descriptor) };
        acl
    }

    /// Replace `path`'s DACL with the one `sddl` describes, protected from
    /// inheritance, as another tool or a user's own edit could leave it.
    fn set_dacl(path: &Path, sddl: &str) {
        let wide = |text: &std::ffi::OsStr| -> Vec<u16> {
            text.encode_wide().chain(std::iter::once(0)).collect()
        };
        let text = wide(std::ffi::OsStr::new(sddl));
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: `text` is NUL-terminated; `descriptor` is a valid out
        // pointer; the size out pointer may be null.
        let built = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(built, 0, "{sddl}: {}", std::io::Error::last_os_error());
        let path_wide = wide(path.as_os_str());
        // SAFETY: the path is NUL-terminated and `descriptor` is the valid
        // self-relative descriptor just built.
        let set = unsafe {
            SetFileSecurityW(
                path_wide.as_ptr(),
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                descriptor,
            )
        };
        let error = std::io::Error::last_os_error();
        // SAFETY: the descriptor was LocalAlloc'ed for this caller to free.
        unsafe { LocalFree(descriptor) };
        assert_ne!(set, 0, "{sddl} on {}: {error}", path.display());
    }

    /// Why `path` is not owner-only for `user`, or `None` where it is. A
    /// path `oneharness` created must also be protected and owned by `user`;
    /// one written inside a live area by its command (`created == false`)
    /// need only grant nothing wider.
    fn violation(path: &Path, user: &str, created: bool) -> Option<String> {
        let acl = acl(path);
        let wider = match &acl.granted {
            None => Some("no DACL".to_string()),
            Some(granted) => granted
                .iter()
                .find(|sid| *sid != user && *sid != SYSTEM)
                .map(|sid| format!("grants {sid}")),
        };
        let unprotected = (created && !acl.protected).then(|| "an inherited DACL".to_string());
        let owned = (created && acl.owner != user).then(|| format!("owner {}", acl.owner));
        let found: Vec<String> = [wider, unprotected, owned].into_iter().flatten().collect();
        (!found.is_empty()).then(|| format!("{}: {acl:?} ({})", path.display(), found.join(", ")))
    }

    /// Every path under `dir`, `dir` included.
    fn tree(dir: &Path) -> Vec<PathBuf> {
        let mut paths = vec![dir.to_path_buf()];
        if dir.is_dir() {
            for entry in std::fs::read_dir(dir).unwrap() {
                paths.extend(tree(&entry.unwrap().path()));
            }
        }
        paths
    }

    /// Run inside a live area by `domain exec` (this same test binary, named
    /// by this test's path): report each path of the area that is not
    /// owner-only, and write the shared file when asked. Does nothing as an
    /// ordinary test.
    #[test]
    fn probe() {
        let Some(report) = std::env::var_os(PROBE) else {
            return;
        };
        let user = current_user();
        let writes = std::env::var_os(PROBE_WRITES).is_some();
        let live = PathBuf::from(std::env::var_os("_ONEHARNESS_DOMAIN_LIVE").unwrap());
        let files = PathBuf::from(std::env::var_os("ONEHARNESS_DOMAIN_FILES").unwrap());
        let mut found: Vec<String> = tree(&live)
            .iter()
            .filter_map(|path| violation(path, &user, true))
            .collect();
        if writes {
            // The command's own write inherits the area's owner-only entries.
            let written = files.join("terms.yaml");
            std::fs::write(&written, CANARY).unwrap();
            found.extend(violation(&written, &user, false));
        } else if !files.join("terms.yaml").is_file() {
            found.push("the shared file was not materialized".into());
        }
        std::fs::write(
            report,
            format!("checked {}\n{}", live.display(), found.join("\n")),
        )
        .unwrap();
    }

    struct World {
        dir: ScratchDir,
    }

    impl World {
        fn path(&self, name: &str) -> PathBuf {
            self.dir.join(name)
        }

        fn cli(&self) -> Command {
            let mut command = Command::new(binary("oneharness"));
            for (key, _) in std::env::vars_os() {
                let key = key.to_string_lossy();
                if key.starts_with("ONEHARNESS_") || key.starts_with("MOCK_") {
                    command.env_remove(&*key);
                }
            }
            command.current_dir(&*self.dir);
            command
        }

        fn domain(&self, verb: &str) -> std::process::Output {
            self.cli()
                .args(["domain", verb, "phi", "--json", "--config"])
                .arg(self.path("oneharness.toml"))
                .output()
                .unwrap()
        }

        fn exec(&self) -> Command {
            let mut command = self.cli();
            command
                .args(["domain", "exec", "phi", "--config"])
                .arg(self.path("oneharness.toml"))
                .arg("--");
            command
        }

        /// Open a live area and run [`probe`] in it; its report's findings.
        fn probe(&self, writes: bool) -> String {
            let report = self.path("probe-report");
            let _ = std::fs::remove_file(&report);
            let mut command = self.exec();
            command
                .arg(std::env::current_exe().unwrap())
                .args(["--exact", "windows_acl::probe", "--test-threads", "1"])
                .env(PROBE, &report);
            if writes {
                command.env(PROBE_WRITES, "1");
            }
            let output = command.output().unwrap();
            assert!(output.status.success(), "{output:?}");
            let text = std::fs::read_to_string(&report)
                .unwrap_or_else(|error| panic!("the probe did not run ({error}): {output:?}"));
            let (checked, found) = text.split_once('\n').unwrap();
            assert!(checked.starts_with("checked "), "{text}");
            found.trim().to_string()
        }
    }

    #[test]
    fn every_domain_file_is_owner_only_and_a_shared_key_is_refused_naming_its_grantee() {
        let world = World {
            dir: ScratchDir::new("domain-files-windows-acl").unwrap(),
        };
        let root = world.path("root");
        let key = world.path("key");
        std::fs::write(
            world.path("oneharness.toml"),
            format!(
                "[domains.phi]\nroot = '{}'\nkey = {{ file = '{}' }}\nfiles = [\"terms.yaml\"]\n",
                root.display(),
                key.display()
            ),
        )
        .unwrap();
        let initialized = world.domain("init");
        assert!(initialized.status.success(), "{initialized:?}");
        let user = current_user();
        assert_eq!(violation(&root, &user, true), None);
        assert_eq!(violation(&key, &user, true), None);

        // An area is owner-only, and what its command writes inherits that;
        // the area it writes the shared file in seals it into the store.
        assert_eq!(world.probe(true), "");
        // The next area decrypts the stored file into itself, owner-only.
        assert_eq!(world.probe(false), "");
        let audited = world.domain("audit");
        assert!(audited.status.success(), "{audited:?}");

        // Everything the domain left in its root — the store's encrypted
        // shared file, its records and ledgers — is owner-only and protected.
        let paths = tree(&root);
        assert!(
            paths
                .iter()
                .any(|path| path.file_name().is_some_and(|name| name == "terms.yaml")),
            "the shared file was stored: {paths:?}"
        );
        let found: Vec<String> = paths
            .iter()
            .filter_map(|path| violation(path, &user, true))
            .collect();
        assert!(found.is_empty(), "{found:#?}");

        // A key file that grants another account is refused, naming it, by
        // every verb that opens the domain's store.
        let granted = Command::new("icacls")
            .arg(&key)
            .args(["/grant", &format!("*{USERS}:R")])
            .output()
            .unwrap();
        assert!(granted.status.success(), "{granted:?}");
        assert!(violation(&key, &user, true).is_some());
        let refused = world.domain("audit");
        assert_eq!(refused.status.code(), Some(2), "{refused:?}");
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(stderr.contains(USERS), "{stderr}");
        assert!(stderr.contains("readable by its owner alone"), "{stderr}");
        let exec = world.exec().arg("whoami").output().unwrap();
        assert_eq!(exec.status.code(), Some(2), "{exec:?}");
        assert!(
            String::from_utf8_lossy(&exec.stderr).contains(USERS),
            "{exec:?}"
        );

        // Restricted to its owner again, the same key opens the domain.
        oneharness_core::io::confidentiality::restrict_to_owner(&key).unwrap();
        assert_eq!(violation(&key, &user, true), None);
        let reopened = world.domain("audit");
        assert!(reopened.status.success(), "{reopened:?}");

        // A key with no DACL at all grants everyone everything, and one
        // granting through an ACE type no file needs (an object ACE, here to
        // `BUILTIN\Users`) cannot be placed: each is refused, naming why,
        // and opens the domain again once restricted. The object ACE names
        // an object type GUID: written without one, SDDL's `OA` builds a
        // plain allowing ACE, which is refused as a grant instead.
        for (sddl, named) in [
            ("D:NO_ACCESS_CONTROL".to_string(), "Everyone (no DACL)"),
            (
                format!("D:(A;;FA;;;{user})(OA;;FR;{OBJECT_TYPE};;BU)"),
                "an ACE of type 5",
            ),
        ] {
            set_dacl(&key, &sddl);
            assert!(violation(&key, &user, true).is_some(), "{sddl}");
            let refused = world.domain("audit");
            assert_eq!(refused.status.code(), Some(2), "{sddl}: {refused:?}");
            let stderr = String::from_utf8_lossy(&refused.stderr);
            assert!(stderr.contains(named), "{sddl}: {stderr}");
            assert!(stderr.contains("readable by its owner alone"), "{stderr}");
            oneharness_core::io::confidentiality::restrict_to_owner(&key).unwrap();
            let reopened = world.domain("audit");
            assert!(reopened.status.success(), "{sddl}: {reopened:?}");
        }
    }

    /// A key another account owns (who can rewrite its DACL), or whose DACL
    /// inherits its folder's entries, is not its owner's alone however narrow
    /// those entries are today: every verb that opens the store refuses it,
    /// naming why, and the same key opens the domain again once restricted.
    #[test]
    fn a_key_owned_by_another_account_or_inheriting_its_folder_is_refused_until_restricted() {
        let world = World {
            dir: ScratchDir::new("domain-files-windows-key-owner").unwrap(),
        };
        // An owner-only folder, so what the key inherits grants no one else
        // and only the inheritance itself is wrong.
        let private = world.path("private");
        std::fs::create_dir(&private).unwrap();
        oneharness_core::io::confidentiality::restrict_to_owner(&private).unwrap();
        let key = private.join("key");
        std::fs::write(
            world.path("oneharness.toml"),
            format!(
                "[domains.phi]\nroot = '{}'\nkey = {{ file = '{}' }}\n",
                world.path("root").display(),
                key.display()
            ),
        )
        .unwrap();
        let initialized = world.domain("init");
        assert!(initialized.status.success(), "{initialized:?}");
        let icacls = |args: &[&str]| {
            Command::new("icacls")
                .arg(&key)
                .args(args)
                .output()
                .unwrap()
        };
        let refused_naming = |named: &[&str]| {
            let refused = world.domain("audit");
            assert_eq!(refused.status.code(), Some(2), "{refused:?}");
            let exec = world.exec().arg("whoami").output().unwrap();
            assert_eq!(exec.status.code(), Some(2), "{exec:?}");
            for output in [&refused, &exec] {
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert!(stderr.contains("readable by its owner alone"), "{stderr}");
                for name in named {
                    assert!(stderr.contains(name), "{name}: {stderr}");
                }
            }
            oneharness_core::io::confidentiality::restrict_to_owner(&key).unwrap();
            let reopened = world.domain("audit");
            assert!(reopened.status.success(), "{reopened:?}");
        };

        let inherited = icacls(&["/inheritance:e"]);
        assert!(inherited.status.success(), "{inherited:?}");
        refused_naming(&["its DACL is inherited, not protected"]);

        // Handing the key to `Administrators` takes an elevated token, which
        // the hosted runner has; elsewhere that half cannot be set up.
        let handed = icacls(&["/setowner", &format!("*{ADMINISTRATORS}")]);
        if !handed.status.success() {
            assert!(
                std::env::var_os("GITHUB_ACTIONS").is_none(),
                "the hosted runner could not hand the key over: {handed:?}"
            );
            return;
        }
        refused_naming(&["its owner", ADMINISTRATORS]);
    }
}
