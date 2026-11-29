//! The tests `spec/skill.stoic` defines: the agent skill `stoic guide
//! --skill` prints (its frontmatter, the commands it names, the loop, its
//! budget, the rules it shares with `stoic brief`) and `stoic gate
//! --install skill`, which writes it where agent tools load skills from and
//! never replaces one someone edited.

use std::collections::BTreeSet;

use crate::gate::{exits, quoted};
use crate::support::{Project, Run, observe, same};

const FOLDERS: [&str; 3] = [
    ".claude/skills/stoic/",
    ".agents/skills/stoic/",
    ".kiro/skills/stoic/",
];

/// "the skill".
fn skill() -> Result<String, String> {
    let o = Project::new().stoic(&["guide", "--skill"]);
    o.exit(0)?;
    Ok(o.stdout)
}

/// "the frontmatter" and "the body".
fn split(skill: &str) -> Result<(Vec<&str>, &str), String> {
    let rest = skill
        .strip_prefix("---\n")
        .ok_or_else(|| format!("the skill doesn't start with ---: {skill:?}"))?;
    let end = rest
        .find("\n---\n")
        .ok_or_else(|| "the frontmatter has no closing ---".to_string())?;
    Ok((rest[..end].lines().collect(), &rest[end + 5..]))
}

/// `s` as a Stoic string.
fn text(s: &str) -> String {
    let q = quoted(&[s.to_string()]);
    q[1..q.len() - 1].to_string()
}

fn out_lines(o: &Run) -> Vec<String> {
    o.stdout.lines().map(str::to_string).collect()
}

/// The words after each `stoic ` in `text`: lowercase letters and hyphens.
fn commands(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for (i, _) in text.match_indices("stoic ") {
        // Not part of a longer word (`.stoic `).
        if text[..i]
            .chars()
            .last()
            .is_some_and(|c| c.is_alphanumeric() || c == '.')
        {
            continue;
        }
        let word: String = text[i + 6..]
            .chars()
            .take_while(|c| c.is_ascii_lowercase() || *c == '-')
            .collect();
        if !word.is_empty() {
            out.insert(word);
        }
    }
    out
}

/// Each `--WORD` in `text`.
fn options(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for (i, _) in text.match_indices("--") {
        let word: String = text[i + 2..]
            .chars()
            .take_while(|c| c.is_ascii_lowercase() || *c == '-')
            .collect();
        if word.starts_with(|c: char| c.is_ascii_lowercase()) && !text[..i].ends_with('-') {
            out.insert(format!("--{word}"));
        }
    }
    out
}

/// "a temp project where stoic gate --install skill has run".
fn installed() -> Result<Project, String> {
    let p = Project::new();
    p.stoic(&["gate", "--install", "skill"]).exit(0)?;
    Ok(p)
}

spec_tests! {
    fn skill_frontmatter() {
        let s = skill()?;
        let (front, _) = split(&s)?;
        let top: Vec<String> = front
            .iter()
            .filter(|l| !l.starts_with(' '))
            .filter_map(|l| l.split_once(':').map(|(k, _)| k.to_string()))
            .collect();
        let value = |key: &str| -> String {
            front
                .iter()
                .find_map(|l| l.strip_prefix(&format!("{key}: ")))
                .unwrap_or("")
                .to_string()
        };
        let meta: Vec<String> = front
            .iter()
            .filter(|l| l.starts_with("  "))
            .filter_map(|l| l.trim().split_once(':').map(|(k, _)| k.to_string()))
            .collect();
        observe("keys", &quoted(&top))?;
        observe("name", &text(&value("name")))?;
        observe("description", &text(&value("description")))?;
        observe("metadata", &quoted(&meta))?;
        observe("exit", "0")
    }
    fn skill_names_real_commands() {
        let s = skill()?;
        let usage = Project::new().stoic(&["help"]).stdout;
        let named = commands(&s);
        let mut unknown: Vec<String> = named
            .iter()
            .filter(|c| !usage.contains(&format!("    stoic {c} ")) && !usage.contains(&format!("    stoic {c}\n")))
            .cloned()
            .collect();
        unknown.extend(options(&s).into_iter().filter(|o| !usage.contains(o.as_str())));
        let named: Vec<String> = named.into_iter().collect();
        observe("commands", &quoted(&named))?;
        observe("unknown", &quoted(&unknown))
    }
    fn skill_teaches_the_loop() {
        let s = skill()?;
        let (_, body) = split(&s)?;
        let mut at: Vec<(usize, String)> = Vec::new();
        for c in ["check", "lock", "brief", "harness", "verify"] {
            let i = body
                .find(&format!("stoic {c} "))
                .ok_or_else(|| format!("the body never names stoic {c}"))?;
            at.push((i, c.to_string()));
        }
        at.sort();
        let order: Vec<String> = at.into_iter().map(|(_, c)| c).collect();
        let has: Vec<String> = [
            "DRIFT",
            "VALUE",
            "next:",
            "Stop:",
            "dispute ID: why",
            "stoic gate --refactor",
            "stoic review --as",
            "--against",
            "--coverage",
            "references/WRITING.md",
        ]
        .iter()
        .map(|w| body.contains(w).to_string())
        .collect();
        observe("order", &quoted(&order))?;
        observe("has", &format!("[{}]", has.join(", ")))
    }
    fn skill_is_short() {
        let s = skill()?;
        let p = Project::new();
        let mut block = String::new();
        let mut inside = false;
        for line in s.lines() {
            if inside && line.starts_with("```") {
                break;
            }
            if inside {
                block.push_str(line);
                block.push('\n');
            }
            if line == "```html" {
                inside = true;
            }
        }
        ensure!(!block.is_empty(), "the skill has no ```html block");
        p.write("a.stoic", &block);
        let compiled = p.stoic(&["a.stoic"]);
        compiled.err_empty()?;
        let words = s.split_whitespace().count();
        observe("within", &(words <= 600).to_string()).map_err(|e| format!("{e} ({words} words)"))?;
        ensure!(words <= 600, "the skill has {words} words");
        observe("example", &compiled.code_value())
    }
    fn skill_shares_brief_rules() {
        let s = skill()?;
        let p = Project::new();
        p.write("a.stoic", "<m:f @go />\n<test:t1=f @go =>out=\"ok\" />\n");
        let mut shared = Vec::new();
        for args in [&["brief", "a.stoic"][..], &["brief", "a.stoic", "--role", "owner"]] {
            let o = p.stoic(args);
            o.exit(0)?;
            // The contract's last rule: the last line `N. …` before a blank line.
            let lines: Vec<&str> = o.stdout.lines().collect();
            let first = lines
                .iter()
                .position(|l| l.starts_with("1. "))
                .ok_or_else(|| format!("no contract in {args:?}"))?;
            let last = lines[first..]
                .iter()
                .take_while(|l| l.split_once(". ").is_some_and(|(n, _)| n.parse::<u32>().is_ok()))
                .last()
                .copied()
                .unwrap_or("");
            let rule = last.split_once(". ").map_or("", |(_, r)| r);
            ensure!(!rule.is_empty(), "no last rule in {args:?}");
            shared.push(s.contains(rule).to_string());
        }
        observe("shared", &format!("[{}]", shared.join(", ")))
    }
    fn skill_install() {
        let p = Project::new();
        let first = p.stoic(&["gate", "--install", "skill"]);
        let again = p.stoic(&["gate", "--install", "skill"]);
        let s = skill()?;
        let guide = p.stoic(&["guide"]).stdout;
        let same_files: Vec<String> = FOLDERS
            .iter()
            .map(|f| {
                (p.read(&format!("{f}SKILL.md")) == s
                    && p.read(&format!("{f}references/WRITING.md")) == guide)
                    .to_string()
            })
            .collect();
        observe("first", &quoted(&out_lines(&first)))?;
        observe("again", &quoted(&out_lines(&again)))?;
        observe("same", &format!("[{}]", same_files.join(", ")))?;
        observe("exits", &exits([&first, &again]))
    }
    fn skill_install_keeps_edits() {
        let p = installed()?;
        let edited = format!("{}Ours.\n", p.read(".claude/skills/stoic/SKILL.md"));
        p.write(".claude/skills/stoic/SKILL.md", &edited);
        let theirs = "---\nname: stoic\n---\n";
        p.write(".kiro/skills/stoic/SKILL.md", theirs);
        let first = p.stoic(&["gate", "--install", "skill"]);
        let kept = [
            p.read(".claude/skills/stoic/SKILL.md") == edited,
            p.read(".kiro/skills/stoic/SKILL.md") == theirs,
        ];
        let forced = p.stoic(&["gate", "--install", "skill", "--force"]);
        let s = skill()?;
        same(
            "the skills after --force",
            [p.read(".claude/skills/stoic/SKILL.md"), p.read(".kiro/skills/stoic/SKILL.md")],
            [s.clone(), s],
        )?;
        observe("first", &quoted(&out_lines(&first)))?;
        observe("forced", &quoted(&out_lines(&forced)))?;
        observe("kept", &format!("[{}, {}]", kept[0], kept[1]))?;
        observe("exits", &exits([&first, &forced]))
    }
    fn skill_install_updates_its_own() {
        let p = installed()?;
        let path = ".agents/skills/stoic/SKILL.md";
        let text = p.read(path);
        // An older stoic's: its last line gone, and the hash set to match.
        let mut lines: Vec<&str> = text.lines().collect();
        lines.pop();
        let key = "  sha256: ";
        let unhashed: String = lines
            .iter()
            .filter(|l| !l.starts_with(key))
            .map(|l| format!("{l}\n"))
            .collect();
        let reference = p.read(".agents/skills/stoic/references/WRITING.md");
        let hash = stoic::lock::sha256_hex(format!("{unhashed}{reference}").as_bytes());
        let older: String = lines
            .iter()
            .map(|l| if l.starts_with(key) { format!("{key}{hash}\n") } else { format!("{l}\n") })
            .collect();
        p.write(path, &older);
        let o = p.stoic(&["gate", "--install", "skill"]);
        same("the file after", p.read(path), skill()?)?;
        observe("lines", &quoted(&out_lines(&o)))?;
        observe("exit", &o.code_value())
    }
    fn skill_force_needs_install() {
        let p = Project::new();
        let o = p.stoic(&["gate", "a.js", "--force"]);
        o.out_empty()?;
        ensure!(p.names().is_empty(), "something was written: {:?}", p.names());
        observe("error", o.stderr.lines().next().unwrap_or(""))?;
        observe("exit", &o.code_value())
    }
}
