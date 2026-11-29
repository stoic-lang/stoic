//! The agent skill (spec/skill.stoic): Stoic's loop as an Agent Skill, a
//! folder with `SKILL.md` and `references/WRITING.md` that agent tools load
//! on demand. `stoic guide --skill` prints `SKILL.md`; `stoic gate
//! --install skill` writes the folder where each tool reads skills from
//! (docs/research/07-agent-skills.md).
//!
//! It is built from what stoic prints itself, so the two can't disagree:
//! its reference is [`crate::GUIDE`], and its rules are `stoic brief`'s
//! ([`crate::brief::CONTRACT`]'s last rule and [`crate::brief::OWNER_RULE`]).

use std::path::Path;

/// The skill's name: its folder's, as the Agent Skills format requires.
pub const NAME: &str = "stoic";

/// What a tool decides to load the skill by.
pub const DESCRIPTION: &str = "Spec-first workflow for repositories that use Stoic (a \
     stoic.lock or .stoic files). Use it before changing what the code does - to edit the \
     spec, review the change with stoic check, relock, implement from stoic brief, report \
     test results and pass stoic verify - and whenever stoic gate refuses a write or stoic \
     verify prints a next line.";

/// The body, with `{implementer}` and `{owner}` for brief's rules.
const BODY: &str = include_str!("skill/body.md");

/// The folders `--install skill` writes, in order, from the project's.
pub const FOLDERS: &[&str] = &[
    ".claude/skills/stoic",
    ".agents/skills/stoic",
    ".kiro/skills/stoic",
];

/// The reference files beside `SKILL.md`: path in the folder, text.
pub fn references() -> [(&'static str, &'static str); 1] {
    [("references/WRITING.md", crate::GUIDE)]
}

/// The line the hash is on, up to the hash.
const HASH_KEY: &str = "  sha256: ";

/// `SKILL.md`, as `stoic guide --skill` prints it.
pub fn skill_md() -> String {
    let unhashed = text_with(None);
    text_with(Some(&hash_of(&unhashed)))
}

/// `SKILL.md` with its hash line, or without it.
fn text_with(hash: Option<&str>) -> String {
    let implementer = crate::brief::CONTRACT[crate::brief::CONTRACT.len() - 1];
    let body = BODY
        .replace("{implementer}", implementer)
        .replace("{owner}", crate::brief::OWNER_RULE);
    let mut out = format!(
        "---\nname: {NAME}\ndescription: {DESCRIPTION}\nmetadata:\n  generated-by: stoic gate --install skill\n"
    );
    if let Some(h) = hash {
        out.push_str(&format!("{HASH_KEY}{h}\n"));
    }
    out.push_str("---\n");
    out.push_str(&body);
    out
}

/// The sha256 of `SKILL.md` without its hash line, then each reference.
fn hash_of(unhashed_skill: &str) -> String {
    let mut all = unhashed_skill.to_string();
    for (_, text) in references() {
        all.push_str(text);
    }
    crate::lock::sha256_hex(all.as_bytes())
}

/// What a folder holds: `SKILL.md`'s text, then each reference's, `None`
/// where missing.
fn read(folder: &Path) -> (Option<String>, Vec<Option<String>>) {
    let skill = std::fs::read_to_string(folder.join("SKILL.md")).ok();
    let refs = references()
        .iter()
        .map(|(p, _)| std::fs::read_to_string(folder.join(p)).ok())
        .collect();
    (skill, refs)
}

/// Whether stoic wrote `skill` and its references as they are: its hash
/// line matches them. `None` when it has no hash line.
fn ours(skill: &str, refs: &[Option<String>]) -> Option<bool> {
    let line = skill.lines().find(|l| l.starts_with(HASH_KEY))?;
    let recorded = line[HASH_KEY.len()..].trim();
    let unhashed: String = skill
        .split_inclusive('\n')
        .filter(|l| !l.starts_with(HASH_KEY))
        .collect();
    let mut all = unhashed;
    for r in refs {
        all.push_str(r.as_deref().unwrap_or(""));
    }
    Some(crate::lock::sha256_hex(all.as_bytes()) == recorded)
}

/// `--install skill`: one line per folder, `Err` when it was skipped.
pub fn install(force: bool) -> Vec<Result<String, String>> {
    FOLDERS
        .iter()
        .map(|f| install_one(Path::new(f), force))
        .collect()
}

fn install_one(folder: &Path, force: bool) -> Result<String, String> {
    let shown = format!("{}/", folder.display().to_string().replace('\\', "/"));
    let skill = skill_md();
    let (have, refs) = read(folder);
    let current = have.as_deref() == Some(skill.as_str())
        && refs
            .iter()
            .zip(references())
            .all(|(r, (_, want))| r.as_deref() == Some(want));
    let line = match &have {
        None => format!("created    {shown}"),
        Some(_) if current => return Ok(format!("unchanged  {shown} (it is current)")),
        Some(text) => match (ours(text, &refs), force) {
            (Some(true), _) => format!("updated    {shown} (it was an older stoic's)"),
            (_, true) => format!("updated    {shown} (--force: replaced what was there)"),
            (Some(false), false) => {
                return Err(format!(
                    "skipped    {shown} (changed since stoic wrote it; --force replaces it)"
                ));
            }
            (None, false) => {
                return Err(format!(
                    "skipped    {shown} (stoic didn't write it; --force replaces it)"
                ));
            }
        },
    };
    let write = |rel: &str, text: &str| -> Result<(), String> {
        let path = folder.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("skipped    {shown} (creating {}: {e})", parent.display()))?;
        }
        std::fs::write(&path, text).map_err(|e| format!("skipped    {shown} (writing {rel}: {e})"))
    };
    for (rel, text) in references() {
        write(rel, text)?;
    }
    write("SKILL.md", &skill)?;
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_matches_what_it_covers() {
        let s = skill_md();
        let refs: Vec<Option<String>> = references()
            .iter()
            .map(|(_, t)| Some(t.to_string()))
            .collect();
        assert_eq!(ours(&s, &refs), Some(true));
        let edited = format!("{s}Ours.\n");
        assert_eq!(ours(&edited, &refs), Some(false));
        assert_eq!(ours("---\nname: stoic\n---\n", &refs), None);
    }

    #[test]
    fn the_name_and_description_are_valid() {
        // agentskills.io/specification: 1-64 of a-z, 0-9 and -; description 1-1024.
        assert!(
            NAME.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        );
        assert!(!DESCRIPTION.is_empty() && DESCRIPTION.len() <= 1024);
        // A plain YAML scalar: no `: ` or ` #` to end it early.
        assert!(!DESCRIPTION.contains(": ") && !DESCRIPTION.contains(" #"));
    }
}
