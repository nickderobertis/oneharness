//! Settling the name of each skill a run's transcript shows its agent invoked
//! ([`crate::domain::report::RunResult::skills_invoked`]).
//!
//! A harness identifies a skill by its directory, and the report names it by
//! the `name` its `SKILL.md` declares. That name is taken from the front
//! matter the transcript itself shows, else from the `SKILL.md` the transcript
//! points at, read here once the run has ended, else it is the directory's
//! name — the same name for any skill following the Agent Skills rule that the
//! two match. A recognized invocation is never dropped for want of a file.

use std::io::Read;
use std::path::Path;

use crate::domain::harness::HarnessSpec;
use crate::domain::report::RunResult;
use crate::domain::skill_invocation::{self, SkillInvocation};

/// Front matter opens a `SKILL.md`, so its head is all that is read of a file
/// a transcript names.
const FRONT_MATTER_READ_LIMIT: u64 = 64 * 1024;

/// The names `result.skills_invoked` reports for a run of `spec` made in
/// `cwd`: `None` when the run carries no transcript oneharness reads, or the
/// harness has no recognized skill-invocation shape.
pub(crate) fn names(spec: &HarnessSpec, result: &RunResult, cwd: &Path) -> Option<Vec<String>> {
    let shape = spec.skill_invocation?;
    result.events_source.as_ref()?;
    let events = result.events.as_deref().unwrap_or_default();
    Some(skill_invocation::in_first_use_order(
        skill_invocation::invocations(shape, &result.stdout, events)
            .into_iter()
            .map(|invocation| name(invocation, cwd)),
    ))
}

fn name(invocation: SkillInvocation, cwd: &Path) -> String {
    invocation
        .declared_name
        .or_else(|| {
            let skill_md = cwd.join(invocation.skill_md.as_deref()?);
            // The path is the transcript's word: anything but a regular file
            // (a directory, a pipe that would never end) is not read.
            if !std::fs::metadata(&skill_md).ok()?.is_file() {
                return None;
            }
            let mut head = Vec::new();
            std::fs::File::open(skill_md)
                .ok()?
                .take(FRONT_MATTER_READ_LIMIT)
                .read_to_end(&mut head)
                .ok()?;
            skill_invocation::declared_name(&String::from_utf8_lossy(&head))
        })
        .unwrap_or(invocation.identified_as)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::scratch::ScratchDir;

    fn invocation(skill_md: Option<&str>, declared: Option<&str>) -> SkillInvocation {
        SkillInvocation {
            identified_as: "the-directory".into(),
            declared_name: declared.map(str::to_string),
            skill_md: skill_md.map(str::to_string),
        }
    }

    #[test]
    fn the_name_is_the_transcripts_then_the_files_then_the_directorys() {
        let dir = ScratchDir::new("skill-invocation-name").unwrap();
        let skill = dir.join("skills").join("the-directory");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(skill.join("SKILL.md"), "---\nname: from-file\n---\n").unwrap();
        let relative = "skills/the-directory/SKILL.md";
        let absolute = skill.join("SKILL.md").display().to_string();

        assert_eq!(
            name(invocation(Some(relative), Some("from-transcript")), &dir),
            "from-transcript"
        );
        assert_eq!(name(invocation(Some(relative), None), &dir), "from-file");
        assert_eq!(
            name(invocation(Some(&absolute), None), Path::new("elsewhere")),
            "from-file"
        );
        assert_eq!(
            name(invocation(Some("skills/gone/SKILL.md"), None), &dir),
            "the-directory"
        );
        assert_eq!(name(invocation(None, None), &dir), "the-directory");

        std::fs::write(skill.join("SKILL.md"), "no front matter").unwrap();
        assert_eq!(
            name(invocation(Some(relative), None), &dir),
            "the-directory"
        );
        // Not a regular file, so never opened.
        std::fs::remove_file(skill.join("SKILL.md")).unwrap();
        std::fs::create_dir(skill.join("SKILL.md")).unwrap();
        assert_eq!(
            name(invocation(Some(relative), None), &dir),
            "the-directory"
        );
    }
}
