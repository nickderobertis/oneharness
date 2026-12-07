//! Finding a repository's skill by name, and the text a run delivers it as.
//!
//! The one place the lookup order lives, so a consumer (a judge showing a
//! skill's path, a planner checking a plan's skills exist) never restates
//! where skills are kept:
//!
//! 1. The name must pass the Agent Skills rule ([`validate_name`]).
//! 2. For each directory from `start` up to and including the repository root,
//!    `.agents/skills/<name>/SKILL.md` is checked, then
//!    `.claude/skills/<name>/SKILL.md`. The repository root is the nearest
//!    ancestor holding a `.git` entry (a directory, or a worktree's file), or
//!    `start` alone when there is none.
//! 3. The first regular file found wins.
//!
//! [`locate`] reads the filesystem; [`validate_name`] and the delivery text are
//! pure.

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::domain::report::{SkillChannel, SkillDelivery};

/// The most characters an Agent Skills name may have.
pub const NAME_MAX_CHARS: usize = 64;

/// The directories, relative to each searched directory, a skill is looked
/// for in, in preference order.
pub const SKILL_ROOTS: [&str; 2] = [".agents/skills", ".claude/skills"];

/// The file that makes a directory a skill.
pub const SKILL_FILE: &str = "SKILL.md";

/// A skill [`locate`] found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocatedSkill {
    /// The name it was looked up by.
    // llmlint: ignore[invalid_states_unrepresentable] The shared `oneharness_core::skills` contract the next consumers restate fixes this as a String; `locate` fills it only after `validate_name` accepted it.
    pub name: String,
    /// The skill's directory, absolute: files the skill bundles live here.
    pub dir: PathBuf,
    /// Its `SKILL.md`, absolute.
    pub skill_md: PathBuf,
    /// Lowercase hex SHA-256 of the `SKILL.md` bytes.
    // llmlint: ignore[invalid_states_unrepresentable] The shared `oneharness_core::skills` contract the next consumers restate fixes this as a String; `locate` fills it only from `hex_sha256`.
    pub sha256: String,
}

/// Why a skill could not be found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillLookupError {
    /// The name breaks the Agent Skills rule: 1 to 64 characters of `a-z` and
    /// `0-9`, with single hyphens only between them.
    InvalidName { name: String },
    /// No searched directory holds the skill; `searched` is every `SKILL.md`
    /// path checked, in the order checked.
    NotFound {
        name: String,
        searched: Vec<PathBuf>,
    },
    /// A `SKILL.md` exists at `path` but could not be read as text.
    Unreadable { path: PathBuf, reason: String },
}

impl fmt::Display for SkillLookupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SkillLookupError::InvalidName { name } => write!(
                f,
                "skill name `{name}` is invalid: a skill name is 1 to {NAME_MAX_CHARS} characters \
                 of a-z and 0-9, with single hyphens only between them"
            ),
            SkillLookupError::NotFound { name, searched } => {
                write!(f, "skill `{name}` was not found; searched:")?;
                for path in searched {
                    write!(f, " {}", path.display())?;
                }
                Ok(())
            }
            SkillLookupError::Unreadable { path, reason } => {
                write!(
                    f,
                    "skill file `{}` cannot be read: {reason}",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for SkillLookupError {}

/// Check `name` against the Agent Skills name rule.
///
/// # Errors
///
/// [`SkillLookupError::InvalidName`] when it is empty, longer than
/// [`NAME_MAX_CHARS`], holds anything but `a-z`, `0-9` and `-`, or has a
/// hyphen at either end or beside another.
pub fn validate_name(name: &str) -> Result<(), SkillLookupError> {
    let valid = !name.is_empty()
        && name.chars().count() <= NAME_MAX_CHARS
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--");
    if valid {
        Ok(())
    } else {
        Err(SkillLookupError::InvalidName {
            name: name.to_string(),
        })
    }
}

/// Find skill `name`, searching from `start` up to the repository root.
///
/// `start` is made absolute against the current directory first, so the paths
/// returned (and those named in an error) are absolute.
///
/// # Errors
///
/// [`SkillLookupError::InvalidName`] before anything is read;
/// [`SkillLookupError::NotFound`] naming every path searched;
/// [`SkillLookupError::Unreadable`] when the first `SKILL.md` found cannot be
/// read or is not UTF-8 text.
pub fn locate(start: &Path, name: &str) -> Result<LocatedSkill, SkillLookupError> {
    load(start, name).map(|loaded| loaded.located)
}

/// A located skill with the `SKILL.md` text its digest was taken over, so a
/// run delivers exactly the bytes it records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoadedSkill {
    pub(crate) located: LocatedSkill,
    pub(crate) body: String,
}

pub(crate) fn load(start: &Path, name: &str) -> Result<LoadedSkill, SkillLookupError> {
    validate_name(name)?;
    let start = std::path::absolute(start).unwrap_or_else(|_| start.to_path_buf());
    let mut searched = Vec::new();
    for dir in search_dirs(&start) {
        for root in SKILL_ROOTS {
            // Joined a component at a time, so every separator in the path is
            // the platform's own (`.agents\skills` on Windows, not
            // `.agents/skills`).
            let skill_dir = root
                .split('/')
                .fold(dir.to_path_buf(), |path, part| path.join(part))
                .join(name);
            let skill_md = skill_dir.join(SKILL_FILE);
            // `metadata` follows a symlink, so a skills directory linked from
            // another (`.claude/skills -> ../.agents/skills`) is found.
            let is_file = std::fs::metadata(&skill_md).is_ok_and(|m| m.is_file());
            searched.push(skill_md.clone());
            if !is_file {
                continue;
            }
            let unreadable = |reason: String| SkillLookupError::Unreadable {
                path: skill_md.clone(),
                reason,
            };
            let bytes = std::fs::read(&skill_md).map_err(|e| unreadable(e.to_string()))?;
            let sha256 = hex_sha256(&bytes);
            let body = String::from_utf8(bytes)
                .map_err(|_| unreadable("it is not UTF-8 text".to_string()))?;
            return Ok(LoadedSkill {
                located: LocatedSkill {
                    name: name.to_string(),
                    dir: skill_dir,
                    skill_md,
                    sha256,
                },
                body,
            });
        }
    }
    Err(SkillLookupError::NotFound {
        name: name.to_string(),
        searched,
    })
}

/// `start` and each ancestor up to the nearest one holding `.git`; `start`
/// alone when no ancestor does.
fn search_dirs(start: &Path) -> Vec<&Path> {
    let ancestors: Vec<&Path> = start.ancestors().collect();
    match ancestors
        .iter()
        .position(|dir| std::fs::symlink_metadata(dir.join(".git")).is_ok())
    {
        Some(root) => ancestors[..=root].to_vec(),
        None => vec![start],
    }
}

fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The text one run delivers for `skills`, in order: each one's name, its
/// directory (so the files it bundles can be read) and its `SKILL.md` body,
/// framed as a skill the agent must use for this work. Empty for no skills.
#[must_use]
fn delivery_text(skills: &[&LoadedSkill]) -> String {
    skills
        .iter()
        .map(|skill| {
            let dir = skill.located.dir.display();
            let name = &skill.located.name;
            format!(
                "<required-skill name=\"{name}\" dir=\"{dir}\">\n\
                 You must use the skill `{name}` for this work: follow its instructions below. \
                 Its directory is {dir}; read any file the skill refers to from there.\n\n\
                 {body}\n\
                 </required-skill>",
                body = skill.body.trim_end(),
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The channel a turn carries skill text through: one a harness reads, so
/// never [`SkillChannel::Session`], which only a record can say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TurnChannel {
    /// The harness's system channel.
    System,
    /// The user turn.
    Prompt,
}

impl From<TurnChannel> for SkillChannel {
    fn from(channel: TurnChannel) -> Self {
        match channel {
            TurnChannel::System => SkillChannel::System,
            TurnChannel::Prompt => SkillChannel::Prompt,
        }
    }
}

/// Plan one harness turn's delivery of `skills`, in order, through `channel`
/// given the skills the resumed session already `held` (name and digest).
///
/// A held skill is recorded `session`. On the system channel its text is
/// still part of the returned text: that channel is read again on every
/// invocation rather than kept in the session, so re-supplying it adds no
/// copy and omitting it would drop the skill. On the prompt channel a held
/// skill's text is left out, since the session's history already carries it.
///
/// Returns the text to deliver (`None` when there is nothing to add) and one
/// record per skill.
#[must_use]
pub(crate) fn plan_delivery(
    skills: &[LoadedSkill],
    channel: TurnChannel,
    // llmlint: ignore[invalid_states_unrepresentable] A held pair is only ever compared against a located skill's validated (name, digest); a malformed pair read from the best-effort ledger matches nothing, so the skill is delivered again, which is the safe outcome.
    held: &BTreeSet<(String, String)>,
) -> (Option<String>, Vec<SkillDelivery>) {
    let mut carried = Vec::new();
    let records = skills
        .iter()
        .map(|skill| {
            let located = &skill.located;
            let in_session = held.contains(&(located.name.clone(), located.sha256.clone()));
            if !in_session || channel == TurnChannel::System {
                carried.push(skill);
            }
            SkillDelivery {
                name: located.name.clone(),
                skill_md: located.skill_md.display().to_string(),
                sha256: located.sha256.clone(),
                delivery: if in_session {
                    SkillChannel::Session
                } else {
                    channel.into()
                }
                .as_str()
                .to_string(),
            }
        })
        .collect();
    let text = (!carried.is_empty()).then(|| delivery_text(&carried));
    (text, records)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::io::scratch::ScratchDir;

    /// A scratch tree from the crate's own guard, removed pass or fail.
    struct Scratch(ScratchDir);

    impl Scratch {
        fn new(tag: &str) -> Self {
            Self(ScratchDir::new(&format!("skills-{tag}")).unwrap())
        }

        fn root(&self) -> &Path {
            self.0.path()
        }

        fn skill(&self, at: &str, root: &str, name: &str, body: &str) -> PathBuf {
            let dir = self.root().join(at).join(root).join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join(SKILL_FILE);
            std::fs::write(&file, body).unwrap();
            file
        }
    }

    #[test]
    fn names_follow_the_agent_skills_rule() {
        for ok in ["a", "pdf", "run-e2e", "a1-b2-c3", &"x".repeat(64)] {
            assert_eq!(validate_name(ok), Ok(()), "{ok}");
        }
        for bad in [
            "",
            "-a",
            "a-",
            "a--b",
            "Upper",
            "a_b",
            "a b",
            "a/b",
            "..",
            "é",
            &"x".repeat(65),
        ] {
            assert_eq!(
                validate_name(bad),
                Err(SkillLookupError::InvalidName {
                    name: bad.to_string()
                }),
                "{bad}"
            );
        }
    }

    #[test]
    fn agents_skills_wins_over_claude_skills_in_the_same_directory() {
        let tree = Scratch::new("prefer");
        std::fs::create_dir(tree.root().join(".git")).unwrap();
        let agents = tree.skill("", ".agents/skills", "deploy", "agents body\n");
        tree.skill("", ".claude/skills", "deploy", "claude body\n");
        let found = locate(tree.root(), "deploy").unwrap();
        assert_eq!(found.skill_md, agents);
        assert_eq!(found.dir, agents.parent().unwrap());
        assert_eq!(found.name, "deploy");
        assert_eq!(found.sha256, hex_sha256(b"agents body\n"));
        assert_eq!(found.sha256.len(), 64);
    }

    #[test]
    fn the_search_climbs_from_start_and_a_nearer_directory_wins() {
        let tree = Scratch::new("climb");
        std::fs::create_dir(tree.root().join(".git")).unwrap();
        let root = tree.skill("", ".claude/skills", "lint", "root\n");
        let start = tree.root().join("pkg/inner");
        std::fs::create_dir_all(&start).unwrap();
        assert_eq!(locate(&start, "lint").unwrap().skill_md, root);
        let nearer = tree.skill("pkg", ".claude/skills", "lint", "nearer\n");
        assert_eq!(locate(&start, "lint").unwrap().skill_md, nearer);
    }

    #[test]
    fn the_search_stops_at_the_repository_root_and_names_every_path() {
        let tree = Scratch::new("stop");
        // A skill above the repository root is outside the repository.
        tree.skill("", ".agents/skills", "outside", "x\n");
        let repo = tree.root().join("repo");
        let start = repo.join("sub");
        std::fs::create_dir_all(&start).unwrap();
        // A worktree's `.git` is a file; it marks the root all the same.
        std::fs::write(repo.join(".git"), "gitdir: elsewhere\n").unwrap();
        let err = locate(&start, "outside").unwrap_err();
        let expected: Vec<PathBuf> = [&start, &repo]
            .iter()
            .flat_map(|dir| {
                SKILL_ROOTS.iter().map(move |root| {
                    // Joined a component at a time, as `load` spells it.
                    root.split('/')
                        .fold(dir.to_path_buf(), |path, part| path.join(part))
                        .join("outside")
                        .join(SKILL_FILE)
                })
            })
            .collect();
        assert_eq!(
            err,
            SkillLookupError::NotFound {
                name: "outside".to_string(),
                searched: expected.clone(),
            }
        );
        let message = err.to_string();
        assert!(message.contains("skill `outside`"), "{message}");
        for path in &expected {
            assert!(message.contains(&path.display().to_string()), "{message}");
        }
    }

    #[test]
    fn without_a_repository_only_start_is_searched() {
        let tree = Scratch::new("norepo");
        tree.skill("", ".agents/skills", "above", "x\n");
        let start = tree.root().join("child");
        std::fs::create_dir_all(&start).unwrap();
        match locate(&start, "above") {
            Err(SkillLookupError::NotFound { searched, .. }) => {
                assert_eq!(searched.len(), 2);
                assert!(searched.iter().all(|p| p.starts_with(&start)));
            }
            other => panic!("expected not found, got {other:?}"),
        }
    }

    #[test]
    fn a_directory_named_skill_md_is_not_a_skill_and_invalid_names_read_nothing() {
        let tree = Scratch::new("dir");
        std::fs::create_dir(tree.root().join(".git")).unwrap();
        std::fs::create_dir_all(tree.root().join(".agents/skills/odd").join(SKILL_FILE)).unwrap();
        let fallback = tree.skill("", ".claude/skills", "odd", "real\n");
        assert_eq!(locate(tree.root(), "odd").unwrap().skill_md, fallback);
        assert!(matches!(
            locate(tree.root(), "../odd"),
            Err(SkillLookupError::InvalidName { .. })
        ));
    }

    #[test]
    fn a_skill_md_that_is_not_text_is_unreadable() {
        let tree = Scratch::new("binary");
        std::fs::create_dir(tree.root().join(".git")).unwrap();
        let dir = tree.root().join(".agents/skills/bin");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(SKILL_FILE), [0xff, 0xfe, 0x00]).unwrap();
        let err = locate(tree.root(), "bin").unwrap_err();
        assert!(matches!(err, SkillLookupError::Unreadable { .. }), "{err}");
        assert!(err.to_string().contains("not UTF-8"), "{err}");
    }

    #[test]
    fn a_held_skill_is_session_and_only_the_system_channel_resupplies_it() {
        let skill = |name: &str| LoadedSkill {
            located: LocatedSkill {
                name: name.to_string(),
                dir: PathBuf::from(format!("/r/{name}")),
                skill_md: PathBuf::from(format!("/r/{name}/SKILL.md")),
                sha256: format!("{name}-sha"),
            },
            body: format!("BODY-{name}"),
        };
        let skills = [skill("a"), skill("b")];
        let held: BTreeSet<_> = [("a".to_string(), "a-sha".to_string())].into();
        let (text, records) = plan_delivery(&skills, TurnChannel::Prompt, &held);
        let text = text.unwrap();
        assert!(
            !text.contains("BODY-a") && text.contains("BODY-b"),
            "{text}"
        );
        let channels: Vec<_> = records.iter().map(|r| r.delivery.as_str()).collect();
        assert_eq!(channels, ["session", "prompt"]);
        let (text, records) = plan_delivery(&skills, TurnChannel::System, &held);
        let text = text.unwrap();
        assert!(text.contains("BODY-a") && text.contains("BODY-b"), "{text}");
        let channels: Vec<_> = records.iter().map(|r| r.delivery.as_str()).collect();
        assert_eq!(channels, ["session", "system"]);
        // A skill whose file changed since is a different skill to the session.
        let stale: BTreeSet<_> = [("b".to_string(), "old".to_string())].into();
        let (_, records) = plan_delivery(&skills[1..], TurnChannel::Prompt, &stale);
        assert_eq!(records[0].delivery, "prompt");
        let all: BTreeSet<_> = [("b".to_string(), "b-sha".to_string())].into();
        assert_eq!(
            plan_delivery(&skills[1..], TurnChannel::Prompt, &all).0,
            None
        );
    }

    #[test]
    fn the_delivery_names_each_skill_its_directory_and_body_in_order() {
        let skill = |name: &str, body: &str| LoadedSkill {
            located: LocatedSkill {
                name: name.to_string(),
                dir: PathBuf::from(format!("/repo/.agents/skills/{name}")),
                skill_md: PathBuf::from(format!("/repo/.agents/skills/{name}/SKILL.md")),
                sha256: String::new(),
            },
            body: body.to_string(),
        };
        let (a, b) = (skill("first", "Do A.\n"), skill("second", "Do B."));
        let text = delivery_text(&[&a, &b]);
        let first = text.find("Do A.").unwrap();
        let second = text.find("Do B.").unwrap();
        assert!(first < second, "{text}");
        assert!(text.contains("You must use the skill `first`"), "{text}");
        assert!(text.contains("/repo/.agents/skills/second"), "{text}");
        assert_eq!(delivery_text(&[]), "");
    }
}
