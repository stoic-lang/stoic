//! `stoic brief`: an instruction block to hand a spec to an AI coding agent.
//!
//! The brief states the contract (implement the spec and every test, named
//! exactly by its ID, and pass `stoic verify`), then gives each file's
//! English description and test list. Paste it into an agent's prompt or a
//! `CLAUDE.md`.

use std::path::Path;

use crate::checks::TestCase;
use crate::lock::snapshot_model;
use crate::render::prose;
use crate::resolve::{Loader, Session};
use crate::span::Diagnostic;

/// One spec file, ready to brief.
#[derive(Debug, Clone)]
pub struct FileBrief {
    /// How the file is shown in the brief (usually the path as given).
    pub path: String,
    /// The spec in English (the prose format), as `stoic FILE` prints it.
    pub description: String,
    /// The same English laid out to scan: a block per top-level element,
    /// a bullet per field and event (see [`crate::render::prose::outline`]).
    /// Test elements are left out: the test list states them.
    pub outline: String,
    /// The kept comments on test elements, by test ID, shown under the
    /// test in the list (the outline leaves tests out).
    pub test_notes: Vec<(String, Vec<String>)>,
    /// The file-level kept comments (`<!--! … -->`), verbatim (trimmed):
    /// the brief's "Notes".
    pub notes: Vec<String>,
    /// The tests the file defines, in order.
    pub tests: Vec<TestCase>,
    /// Its top-level definitions, by name, in order: what `stoic brief
    /// --as` says belong to no segment, when `stoic.segments` lists none.
    pub defs: Vec<String>,
}

/// Compile `path` and gather what the brief needs. `name` is how the file is
/// shown. `Err` carries the diagnostics when it doesn't compile.
pub fn file_brief(
    path: &Path,
    name: &str,
    loader: &dyn Loader,
) -> Result<FileBrief, Vec<Diagnostic>> {
    file_brief_on(path, name, &Session::new(loader))
}

/// [`file_brief`] for one of several files on a shared session (a
/// [`Session::per_file`] one): each brief is what it is alone.
pub fn file_brief_on(
    path: &Path,
    name: &str,
    session: &Session,
) -> Result<FileBrief, Vec<Diagnostic>> {
    // The file compiles (or this is `Err`), so the model the snapshot was
    // taken from is complete: the one compiling the file renders.
    let (snap, elements, notes) = session.each(|s| snapshot_model(path, s))?;
    Ok(FileBrief {
        path: name.to_string(),
        description: prose::render(&elements, &notes),
        outline: prose::outline_without_tests(&elements),
        test_notes: prose::test_notes(&elements),
        notes,
        tests: snap.tests,
        defs: snap
            .defs
            .iter()
            .filter(|d| d.top.is_none())
            .map(|d| d.name.clone())
            .collect(),
    })
}

/// The rules every brief starts with.
pub const CONTRACT: [&str; 5] = [
    "**Implement the spec.** Each file's description below says what to build.",
    "**Implement every listed test**, in whatever language the project uses. How you \
     name or organize them in code is up to you.",
    "**Have the tests record their results** in a file of your own, e.g. `results.txt` in \
     your worktree: one line per test, `pass ID`, `fail ID: why` or `skip ID: why`, \
     using the exact IDs below. The tests write it, never you by hand: `stoic harness \
     --lang node|python|sh` prints a reporter for them that does (`observe`, `passed`, \
     `failed`, `dispute`). It appends, so delete the file before each run of the tests \
     (`stoic verify --run` does).",
    "**`stoic verify` must pass** with the command at the end. It fails on any test that \
     is missing, skipped, failing or not in the list.",
    "**Never edit `.stoic` files or `stoic.lock`.** They are the contract. If a locked test \
     or the spec looks wrong or impossible, don't edit them, and don't weaken or skip the \
     test: have it record `dispute ID: why` as its result (verify lists disputes first, and \
     fails until an owner settles them), name it in your final report, and implement \
     everything else the spec requires.",
];

/// Who the agent a brief is for is, which decides the contract's last rule.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Role {
    /// It implements a locked spec, and never edits it (the default):
    /// [`CONTRACT`]'s last rule.
    #[default]
    Implementer,
    /// It owns the spec, and changes it first: [`OWNER_RULE`] in place of
    /// the rule never to edit it.
    Owner,
}

/// The last rule for an owner, in place of never editing the spec: the
/// spec changes first, then the lock, and the values that moved are said.
pub const OWNER_RULE: &str = "**Change the spec first.** You own the `.stoic` files: to \
     change behaviour, edit them first, review what the edit did with `stoic check` on them, \
     then relock with `stoic lock` and say in your final report which checked values changed \
     (it lists each one). Never edit `stoic.lock` by hand. A verify against a committed lock \
     reports your relock as drift until it's reviewed and committed.";

/// The rule added after the one about results when a briefed test checks
/// a value exactly (`=>="…"`): it must report what it observed.
pub const CHECKED_RULE: &str = "**Report checked values.** A test marked \"reported back and \
     compared\" must also write what it observed on its `pass` line: `pass ID = observed`, \
     or `pass ID label = observed` (one line each) for a labelled value. Write it in \
     Stoic's value notation (`stoic harness` prints a reporter that does); verify compares \
     it with the locked one as a value (numbers by value, either quote, objects in any key \
     order; text that isn't a value, as text) and fails the test on any difference, so \
     report what the code really produced, never the expected value.";

/// Said under `stoic tests`' header when a listed test checks a value.
pub const CHECKED_NOTE: &str = "Tests marked \"reported back and compared\" also report what \
     they observed: `pass ID = observed`, or `pass ID label = observed` for a labelled value.";

/// The contract for `files`: [`CONTRACT`], with [`CHECKED_RULE`] after
/// the rule about results when any of their tests checks a value.
pub fn contract(files: &[FileBrief]) -> Vec<&'static str> {
    contract_as(files, Role::Implementer)
}

/// [`contract`] for an agent in `role`: an owner's last rule is
/// [`OWNER_RULE`].
pub fn contract_as(files: &[FileBrief], role: Role) -> Vec<&'static str> {
    let mut rules = CONTRACT.to_vec();
    if role == Role::Owner
        && let Some(last) = rules.last_mut()
    {
        *last = OWNER_RULE;
    }
    let checked = files
        .iter()
        .any(|f| f.tests.iter().any(|t| !t.checks.is_empty()));
    if checked {
        let at = CONTRACT
            .iter()
            .position(|r| r.starts_with("**Have the tests record their results**"))
            .map_or(rules.len(), |i| i + 1);
        rules.insert(at, CHECKED_RULE);
    }
    rules
}

/// The git ref whose committed lock a brief trusts unless told otherwise.
pub const DEFAULT_AGAINST: &str = "origin/main";

/// Which lock the brief's verify command trusts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Against<'a> {
    /// `--against REF`: the lock committed in git REF, so an agent relocking
    /// in its working copy doesn't help.
    Ref(&'a str),
    /// `--no-against`: the working copy's lock.
    WorkingCopy,
    /// No ref was given and the specs aren't in a git repository, so there
    /// is no committed lock to trust: the working copy's, and the brief says why.
    NoGit,
    /// No ref was given and the specs are in git, but the default ref
    /// ([`DEFAULT_AGAINST`]) doesn't exist there (a repository with no
    /// remote): the working copy's lock, and the brief says why.
    NoRef,
}

impl<'a> Against<'a> {
    /// The default: the lock committed in [`DEFAULT_AGAINST`].
    pub const DEFAULT: Against<'static> = Against::Ref(DEFAULT_AGAINST);

    /// The git ref, if the lock is trusted from one.
    pub fn git_ref(self) -> Option<&'a str> {
        match self {
            Against::Ref(r) => Some(r),
            Against::WorkingCopy | Against::NoGit | Against::NoRef => None,
        }
    }
}

/// The command that gates the work. `lock` is the lock file when it isn't
/// the default `stoic.lock`; `against` is which lock is trusted.
pub fn verify_command(lock: Option<&str>, against: Against) -> String {
    let mut cmd = "stoic verify results.txt --strict".to_string();
    if let Some(l) = lock.filter(|l| *l != "stoic.lock") {
        cmd.push_str(&format!(" --lock {l}"));
    }
    if let Some(r) = against.git_ref() {
        cmd.push_str(&format!(" --against {r}"));
    }
    cmd
}

/// Said in place of `--against` when the specs aren't in a git repository.
pub const NO_GIT_NOTE: &str =
    "Note: this folder isn't a git repository, so verify uses the working copy's lock.";

/// Said in place of `--against` when the repository has no [`DEFAULT_AGAINST`].
pub const NO_REF_NOTE: &str = "Note: this repository has no `origin/main`, so verify uses the working \
     copy's lock; `stoic brief --against REF` names a committed lock to trust instead.";

/// What the brief says about the lock `verify` checks against.
fn against_note(against: Against) -> String {
    match against {
        Against::Ref(r) => format!(
            "It checks against the lock committed in `{r}`, so the tests can only change \
             through a reviewed commit."
        ),
        Against::WorkingCopy => "It checks against the working copy's lock.".to_string(),
        Against::NoGit => NO_GIT_NOTE.to_string(),
        Against::NoRef => NO_REF_NOTE.to_string(),
    }
}

/// Render the brief as Markdown. `lock` and `against` are as for [`verify_command`].
pub fn brief(files: &[FileBrief], lock: Option<&str>, against: Against) -> String {
    brief_as(files, lock, against, Role::Implementer)
}

/// [`brief`] for an agent in `role` (see [`contract_as`]).
pub fn brief_as(files: &[FileBrief], lock: Option<&str>, against: Against, role: Role) -> String {
    brief_for(files, lock, against, role, None)
}

/// [`brief_as`], with `extra` (an agent's ownership, from
/// [`crate::segments::brief_rule`]) as the contract's last rule.
pub fn brief_for(
    files: &[FileBrief],
    lock: Option<&str>,
    against: Against,
    role: Role,
    extra: Option<&str>,
) -> String {
    let mut out = String::new();
    header(&mut out, files, role, extra);
    for f in files {
        file_section(&mut out, f);
    }
    out.push_str("\n---\n\n## Verify\n\n");
    out.push_str(
        "Run the tests (they write `results.txt`), then run this and fix the code until it \
         passes (use your results file's path in place of `results.txt`):\n\n",
    );
    out.push_str(&format!("```sh\n{}\n```\n", verify_command(lock, against)));
    out.push_str(&format!("\n{}\n", against_note(against)));
    out.push('\n');
    out.push_str(RUN_NOTE);
    out.push('\n');
    out
}

/// How CI runs the same check: with `--run`, so the results must be fresh.
pub const RUN_NOTE: &str = "CI runs the same check with `--run \"<your test command>\"`, \
     which deletes the results file first and only accepts a fresh one, so the tests must \
     really write it.";

/// The same brief as structured JSON, for tools that build their own prompt.
/// Rules are plain text (without Markdown emphasis).
pub fn brief_json(files: &[FileBrief], lock: Option<&str>, against: Against) -> serde_json::Value {
    brief_json_as(files, lock, against, Role::Implementer)
}

/// [`brief_json`] for an agent in `role` (see [`contract_as`]).
pub fn brief_json_as(
    files: &[FileBrief],
    lock: Option<&str>,
    against: Against,
    role: Role,
) -> serde_json::Value {
    brief_json_for(files, lock, against, role, None)
}

/// [`brief_json_as`], with `extra` as the contract's last rule (see
/// [`brief_for`]).
pub fn brief_json_for(
    files: &[FileBrief],
    lock: Option<&str>,
    against: Against,
    role: Role,
    extra: Option<&str>,
) -> serde_json::Value {
    let rules: Vec<String> = contract_as(files, role)
        .iter()
        .copied()
        .chain(extra)
        .map(|r| r.replace("**", ""))
        .collect();
    let files: Vec<_> = files
        .iter()
        .map(|f| {
            let tests: Vec<_> = f
                .tests
                .iter()
                .map(|t| {
                    let mut v = serde_json::json!({ "id": t.id, "summary": t.summary });
                    if !t.checks.is_empty() {
                        v["checks"] = serde_json::json!(t.checks);
                    }
                    v
                })
                .collect();
            let mut v = serde_json::json!({
                "path": f.path,
                "description": f.description.trim_end(),
                "tests": tests,
            });
            if !f.notes.is_empty() {
                v["notes"] = f.notes.clone().into();
            }
            v
        })
        .collect();
    let mut v = serde_json::json!({
        "contract": rules,
        "files": files,
        "verify": verify_command(lock, against),
    });
    if against == Against::NoGit {
        v["note"] = NO_GIT_NOTE.into();
    } else if against == Against::NoRef {
        v["note"] = NO_REF_NOTE.into();
    }
    v
}

/// Said before every test list. IDs are slugged (lowercased, punctuation
/// turned into `_`), so one rebuilt from a test's values is easily wrong.
pub const IDS_NOTE: &str = "Implement each one. Use each ID exactly as written below — copy \
     it; don't derive it. Each test is one line: its ID in backticks, then `—` and what it \
     checks. A field's examples are grouped under one line that says how each is tried.";

fn file_section(out: &mut String, f: &FileBrief) {
    out.push_str(&format!("\n---\n\n## `{}`\n\n### Spec\n\n", f.path));
    out.push_str(f.outline.trim_end());
    out.push('\n');
    if !f.notes.is_empty() {
        out.push_str("\n### Notes\n\n");
        for n in &f.notes {
            out.push_str(&format!("- {}\n", prose::file_note(n)));
        }
    }
    out.push_str(&format!("\n### Tests ({})\n\n", f.tests.len()));
    if f.tests.is_empty() {
        out.push_str("This file defines no tests.\n");
        return;
    }
    out.push_str(IDS_NOTE);
    out.push_str("\n\n");
    let notes = |id: &str| {
        f.test_notes
            .iter()
            .find(|(n, _)| n == id)
            .map(|(_, ns)| ns.as_slice())
            .unwrap_or(&[])
    };
    let mut i = 0;
    while i < f.tests.len() {
        let t = &f.tests[i];
        // Consecutive examples of one field (tried the same way) share a
        // line that says so once; each example is then just its check.
        let run = match &t.group {
            Some((head, _)) => f.tests[i..]
                .iter()
                .take_while(|u| u.group.as_ref().is_some_and(|(h, _)| h == head))
                .count(),
            None => 1,
        };
        if run > 1 {
            let head = &t.group.as_ref().expect("grouped").0;
            out.push_str(&format!("- {head}:\n"));
            for u in &f.tests[i..i + run] {
                let own = &u.group.as_ref().expect("grouped").1;
                out.push_str(&format!("  - `{}` — {own}\n", u.id));
            }
        } else {
            out.push_str(&format!("- `{}` — {}\n", t.id, t.summary));
            for n in notes(&t.id) {
                out.push_str(&format!("  - {n}\n"));
            }
        }
        i += run;
    }
}

fn header(out: &mut String, files: &[FileBrief], role: Role, extra: Option<&str>) {
    let total: usize = files.iter().map(|f| f.tests.len()).sum();
    out.push_str("# Implementation brief\n\n");
    out.push_str(&format!(
        "Generated by `stoic brief` from {} spec file(s) defining {total} test(s). \
         These rules are the contract for this task:\n\n",
        files.len()
    ));
    for (i, rule) in contract_as(files, role)
        .iter()
        .copied()
        .chain(extra)
        .enumerate()
    {
        out.push_str(&format!("{}. {rule}\n", i + 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::MapLoader;
    use std::path::PathBuf;

    fn load(src: &str) -> FileBrief {
        let path = PathBuf::from("/spec/signup.stoic");
        let mut files = std::collections::HashMap::new();
        files.insert(path.clone(), src.to_string());
        file_brief(&path, "signup.stoic", &MapLoader(files)).expect("compiles")
    }

    #[test]
    fn header_states_the_contract() {
        let f = load(r#"<form:signup #name(+"ada") @submit="save" />"#);
        let out = brief(&[f], None, Against::DEFAULT);
        assert!(out.starts_with("# Implementation brief\n"));
        assert!(out.contains("1 spec file(s) defining 1 test(s)"));
        assert!(out.contains("Implement every listed test"));
        assert!(out.contains("`pass ID`, `fail ID: why` or `skip ID: why`"));
        assert!(!out.to_lowercase().contains("junit"));
        assert!(out.contains("Never edit `.stoic` files or `stoic.lock`"));
        // An agent with nobody to ask still has a way out a person will see.
        assert!(out.contains(
            "have it record `dispute ID: why` as its result (verify lists disputes first, and \
             fails until an owner settles them), name it in your final report, and implement \
             everything else"
        ));
        assert!(!out.contains("stop and ask a human"));
    }

    #[test]
    fn an_owner_changes_the_spec_first() {
        let f = load(r#"<form:signup #name(+"ada") @submit="save" />"#);
        let owner = contract_as(std::slice::from_ref(&f), Role::Owner);
        let implementer = contract(std::slice::from_ref(&f));
        assert_eq!(owner.len(), implementer.len());
        assert_eq!(owner[..4], implementer[..4]);
        assert_eq!(owner[4], OWNER_RULE);
        assert!(
            !owner
                .iter()
                .any(|r| r.contains("Never edit `.stoic` files"))
        );
        let out = brief_as(
            std::slice::from_ref(&f),
            None,
            Against::DEFAULT,
            Role::Owner,
        );
        assert!(out.contains("5. **Change the spec first.**"), "{out}");
        let v = brief_json_as(&[f], None, Against::DEFAULT, Role::Owner);
        assert_eq!(v["contract"][4], OWNER_RULE.replace("**", ""));
    }

    #[test]
    fn a_rule_about_checked_values_only_when_a_test_checks_one() {
        let rules = |src: &str| {
            let out = brief(&[load(src)], None, Against::DEFAULT);
            out.lines()
                .filter(|l| {
                    l.split_once(". **")
                        .is_some_and(|(n, _)| n.parse::<u8>().is_ok())
                })
                .map(String::from)
                .collect::<Vec<_>>()
        };
        let plain = rules(r#"<m:add @call /><test:t=add @call =>"saved" />"#);
        assert_eq!(plain.len(), CONTRACT.len());
        assert!(!plain.iter().any(|r| r.contains("Report checked values")));
        let checked = rules(r#"<m:add @call /><test:t=add @call =>"saved" =>="1" />"#);
        assert_eq!(checked.len(), CONTRACT.len() + 1);
        assert_eq!(checked[3], format!("4. {CHECKED_RULE}"));
        assert!(checked[2].starts_with("3. **Have the tests record their results**"));
        assert!(checked[4].starts_with("5. **`stoic verify` must pass**"));

        let f = load(r#"<m:add @call /><test:t=add @call =>total="1" />"#);
        let v = brief_json(&[f], None, Against::DEFAULT);
        assert_eq!(v["contract"].as_array().unwrap().len(), CONTRACT.len() + 1);
        assert!(
            v["contract"][3]
                .as_str()
                .unwrap()
                .starts_with("Report checked values.")
        );
        assert_eq!(
            v["files"][0]["tests"][0]["checks"],
            serde_json::json!([{ "label": "total", "value": "1" }])
        );
        let f = load(r#"<m:add @call /><test:t=add @call =>"saved" />"#);
        let v = brief_json(&[f], None, Against::DEFAULT);
        assert!(v["files"][0]["tests"][0].get("checks").is_none());
    }

    #[test]
    fn each_file_gets_its_description_laid_out() {
        let f = load(r#"<form:signup #name(+"ada") @submit="save" />"#);
        assert_eq!(
            f.description,
            "A form `signup` that does \"save\" on submit. Field `name` accepts \"ada\".\n"
        );
        let out = brief(&[f], None, Against::DEFAULT);
        assert!(out.contains(
            "\n---\n\n## `signup.stoic`\n\n### Spec\n\n\
             A form `signup`.\n\
             - Does \"save\" on submit.\n\
             - Field `name` accepts \"ada\".\n\n### Tests"
        ));
    }

    #[test]
    fn tests_are_listed_by_id_with_summaries() {
        let f = load(
            r#"<form:signup #name(+"ada") @submit="save" />
<test:saves=signup #name="ada" @submit =>"saved" />"#,
        );
        let out = brief(&[f], None, Against::DEFAULT);
        assert!(out.contains("### Tests (2)\n"));
        assert!(out.contains("- `signup_name_accepts_ada` — `signup.name` accepts \"ada\"\n"));
        assert!(out.contains("- `saves` — test of `signup`"));
    }

    #[test]
    fn the_list_says_to_copy_ids_not_derive_them() {
        let f = load(r#"<form:signup #email(+"Ada@Acme.com") @submit="save" />"#);
        let out = brief(&[f], None, Against::DEFAULT);
        let note = out
            .find("Use each ID exactly as written below — copy it; don't derive it.")
            .expect("the note");
        let list = out
            .find("\n- `signup_email_accepts_ada_acme_com` — ")
            .expect("the slugged ID, first on its line");
        assert!(note < list, "the note comes before the list");
        // No note where there is nothing to copy.
        let out = brief(&[load(r#"<button @click="go" />"#)], None, Against::DEFAULT);
        assert!(!out.contains("Use each ID"));
    }

    #[test]
    fn kept_comments_reach_the_brief() {
        let f = load(
            "<!--! left open: whether emails are trimmed —\n  your choice -->

<form:signup #email @submit=\"save\">
  <!--! the email is the account's ID -->
  <input #e />
</form>
<!--! each test uses a fresh service -->
<test:saves=signup @submit =>\"saved\" =>!\"error shown\" />
<!-- private: never shown -->",
        );
        let out = brief(std::slice::from_ref(&f), None, Against::DEFAULT);
        assert!(
            out.contains(
                "- It contains an input.\n  - Note: the email is the account's ID.\n  - It has a field `e`.\n"
            ),
            "{out}"
        );
        // The test is stated once, in the list, with its kept comment under
        // it; the spec outline leaves tests out.
        assert!(!out.contains("A test `saves`"), "{out}");
        assert!(
            out.contains(
                "\n### Notes\n\n\
                 - Left open: whether emails are trimmed — your choice.\n\n\
                 ### Tests (1)\n"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "- `saves` — test of `signup`: given nothing; on submit; expect \"saved\" (not checked); must not \"error shown\" (not checked)\n\
                 \x20 - Note: each test uses a fresh service.\n"
            ),
            "{out}"
        );
        assert!(!out.contains("private"), "{out}");
        let v = brief_json(&[f], None, Against::DEFAULT);
        assert_eq!(
            v["files"][0]["notes"],
            serde_json::json!(["left open: whether emails are trimmed —\n  your choice"])
        );
        let v = brief_json(&[load("<a />")], None, Against::DEFAULT);
        assert!(v["files"][0].get("notes").is_none());
    }

    #[test]
    fn files_without_tests_say_so() {
        let out = brief(&[load(r#"<button @click="go" />"#)], None, Against::DEFAULT);
        assert!(out.contains("### Tests (0)"));
        assert!(out.contains("This file defines no tests."));
    }

    #[test]
    fn ends_with_the_verify_command() {
        let f = load(r#"<form:signup #name(+"ada") @submit="save" />"#);
        let out = brief(std::slice::from_ref(&f), None, Against::DEFAULT);
        assert!(
            out.contains("```sh\nstoic verify results.txt --strict --against origin/main\n```\n"),
            "{out}"
        );
        assert!(out.contains("It checks against the lock committed in `origin/main`, so the tests can only change through a reviewed commit.\n"));
        assert!(out.ends_with(
            "\nCI runs the same check with `--run \"<your test command>\"`, which deletes the \
             results file first and only accepts a fresh one, so the tests must really write it.\n"
        ));
        let out = brief(
            &[f],
            Some("specs/stoic.lock"),
            Against::Ref("upstream/release"),
        );
        assert!(out.contains(
            "stoic verify results.txt --strict --lock specs/stoic.lock --against upstream/release\n"
        ));
        assert_eq!(
            verify_command(Some("stoic.lock"), Against::Ref("HEAD")),
            "stoic verify results.txt --strict --against HEAD"
        );
    }

    #[test]
    fn without_a_ref_the_command_has_no_against() {
        let f = load(r#"<form:signup #name(+"ada") @submit="save" />"#);
        assert_eq!(
            verify_command(Some("specs/stoic.lock"), Against::WorkingCopy),
            "stoic verify results.txt --strict --lock specs/stoic.lock"
        );
        let out = brief(std::slice::from_ref(&f), None, Against::WorkingCopy);
        assert!(out.contains("```sh\nstoic verify results.txt --strict\n```\n\nIt checks against the working copy's lock.\n"));
        assert!(!out.contains("git repository"));
        let out = brief(std::slice::from_ref(&f), None, Against::NoGit);
        assert!(out.contains(
            "```sh\nstoic verify results.txt --strict\n```\n\n\
             Note: this folder isn't a git repository, so verify uses the working copy's lock.\n"
        ));
        assert!(!out.contains("--against"));
        assert!(
            brief_json(std::slice::from_ref(&f), None, Against::WorkingCopy)
                .get("note")
                .is_none()
        );
        assert_eq!(brief_json(&[f], None, Against::NoGit)["note"], NO_GIT_NOTE);
    }

    #[test]
    fn json_has_the_same_content() {
        let f = load(r#"<form:signup #name(+"ada") @submit="save" />"#);
        let v = brief_json(&[f], None, Against::DEFAULT);
        assert_eq!(
            v["verify"],
            "stoic verify results.txt --strict --against origin/main"
        );
        assert_eq!(v["contract"].as_array().unwrap().len(), CONTRACT.len());
        assert!(!v["contract"][0].as_str().unwrap().contains("**"));
        let file = &v["files"][0];
        assert_eq!(file["path"], "signup.stoic");
        assert_eq!(
            file["description"],
            "A form `signup` that does \"save\" on submit. Field `name` accepts \"ada\"."
        );
        assert_eq!(file["tests"][0]["id"], "signup_name_accepts_ada");
        assert_eq!(file["tests"][0]["summary"], "`signup.name` accepts \"ada\"");
    }

    #[test]
    fn broken_files_return_diagnostics() {
        let path = PathBuf::from("/spec/bad.stoic");
        let mut files = std::collections::HashMap::new();
        files.insert(path.clone(), "<form #a(>10, <5) />".to_string());
        let err = file_brief(&path, "bad.stoic", &MapLoader(files)).unwrap_err();
        assert!(!err.is_empty());
    }
}

#[cfg(test)]
mod compact {
    use super::*;
    use crate::resolve::MapLoader;
    use std::path::PathBuf;

    fn out(src: &str) -> String {
        let p = PathBuf::from("/spec/a.stoic");
        let l = MapLoader([(p.clone(), src.to_string())].into_iter().collect());
        brief(
            &[file_brief(&p, "a.stoic", &l).expect("compiles")],
            None,
            Against::WorkingCopy,
        )
    }

    #[test]
    fn a_fields_examples_share_one_line_saying_how_they_are_tried() {
        let o = out(
            r#"<cart #qty("whole", ^"on a fresh cart, add('p', value)", >=1, +=1, -=-1, -=1.5) />"#,
        );
        assert!(
            o.contains(
                "- `cart.qty`, given on a fresh cart, add('p', value):\n\
                 \x20 - `cart_qty_accepts_1` — accepts 1\n\
                 \x20 - `cart_qty_rejects_minus_1` — rejects -1\n\
                 \x20 - `cart_qty_rejects_1_5` — rejects 1.5\n"
            ),
            "{o}"
        );
        // The step is said once in the list, not once per example.
        assert_eq!(
            o.matches("add('p', value)").count(),
            2,
            "spec once, list once: {o}"
        );
    }

    #[test]
    fn a_lone_example_keeps_its_full_line() {
        let o = out(r#"<f #n(+"a") />"#);
        assert!(
            o.contains("- `f_n_accepts_a` — `f.n` accepts \"a\"\n"),
            "{o}"
        );
    }

    #[test]
    fn tests_are_stated_once_and_every_id_is_listed() {
        let o = out(r#"<f:s #n(>=1, +"a", -"") @go />
<test:t1=s #n="a" @go =>"ok" />
<test:t2=s #n="" @go =>!"ok" />"#);
        assert!(
            !o.contains("A test `t1`") && !o.contains("A test `t2`"),
            "{o}"
        );
        for id in ["s_n_accepts_a", "s_n_rejects_blank", "t1", "t2"] {
            assert!(o.contains(&format!("`{id}` — ")), "{id} missing: {o}");
        }
    }
}
