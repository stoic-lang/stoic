//! The tests `spec/codepaths.stoic` defines: which files are
//! implementation code, by `stoic.code` or the default, as `stoic gate`
//! says of each path.

use crate::support::{Project, R, Run, observe, same};

/// `S`: spec.stoic, locked.
const S: &str = "<m:f @go />\n<test:t1=f @go =>out=\"ok\" />\n";
/// The tree's stoic.code.
const TREE_CODE: &str = "# what the app is made of\nsrc/**\n!src/generated/**\nsrc/generated/keep.rs\nlib/*.c\nbin/\nCargo.t?ml\n";

/// A temp project with `S` in `dir` (`.` for its own folder), locked there.
fn with_s(dir: &str) -> Result<Project, String> {
    let p = Project::new();
    let at = |name: &str| {
        if dir == "." {
            name.to_string()
        } else {
            format!("{dir}/{name}")
        }
    };
    p.write(&at("spec.stoic"), S);
    p.stoic_in(dir, &["lock", "."]).exit(0)?;
    Ok(p)
}

/// The tree.
fn the_tree() -> Result<Project, String> {
    let p = Project::new();
    p.git_init()?;
    p.write("spec/spec.stoic", S);
    p.stoic(&["lock", "spec", "--lock", "spec/stoic.lock"])
        .exit(0)?;
    p.write("spec/stoic.code", TREE_CODE);
    Ok(p)
}

/// What the gate says of `path`: its line's text after `PATH: `, up to
/// its `, and ` or `, but `.
fn says(o: &Run, path: &str) -> Result<String, String> {
    let all = format!("{}{}", o.stdout, o.stderr);
    let line = all
        .lines()
        .find_map(|l| {
            l.strip_prefix("allow  ")
                .or_else(|| l.strip_prefix("deny   "))
                .and_then(|rest| rest.strip_prefix(&format!("{path}: ")))
        })
        .ok_or_else(|| format!("no line for {path}:\n{all}"))?;
    let cut = [", and ", ", but "]
        .iter()
        .filter_map(|s| line.find(s))
        .min()
        .unwrap_or(line.len());
    Ok(line[..cut].to_string())
}

/// The words before ` code (` in what the gate says of `path`.
fn kind(p: &Project, path: &str, args: &[&str]) -> R {
    let mut all = vec!["gate", path];
    all.extend(args);
    let o = p.stoic(&all);
    let s = says(&o, path)?;
    let (words, _) = s
        .split_once(" code (")
        .ok_or_else(|| format!("{path}: {s}"))?;
    observe("", words)
}

fn unlisted(path: &str) -> R {
    kind(&with_s(".")?, path, &[])
}

fn listed(path: &str) -> R {
    kind(&the_tree()?, path, &["--lock", "spec/stoic.lock"])
}

spec_tests! {
    fn codepaths_unlisted_accepts_src_app_js() { unlisted("src/app.js") }
    fn codepaths_unlisted_accepts_cargo_toml() { unlisted("Cargo.toml") }
    fn codepaths_unlisted_accepts_lib_contest_a_rs() { unlisted("lib/contest/a.rs") }
    fn codepaths_unlisted_rejects_a_stoic() { unlisted("a.stoic") }
    fn codepaths_unlisted_rejects_specs_b_stoic() { unlisted("specs/b.stoic") }
    fn codepaths_unlisted_rejects_stoic_lock() { unlisted("stoic.lock") }
    fn codepaths_unlisted_rejects_sub_stoic_segments() { unlisted("sub/stoic.segments") }
    fn codepaths_unlisted_rejects_stoic_code() { unlisted("stoic.code") }
    fn codepaths_unlisted_rejects_stoic_refactor() { unlisted("stoic.refactor") }
    fn codepaths_unlisted_rejects_tests_a_rs() { unlisted("tests/a.rs") }
    fn codepaths_unlisted_rejects_src_tests_a_js() { unlisted("src/__tests__/a.js") }
    fn codepaths_unlisted_rejects_spec_helper_rb() { unlisted("spec/helper.rb") }
    fn codepaths_unlisted_rejects_src_a_test_ts() { unlisted("src/a.test.ts") }
    fn codepaths_unlisted_rejects_pkg_a_test_go() { unlisted("pkg/a_test.go") }
    fn codepaths_unlisted_rejects_test_a_py() { unlisted("test_a.py") }
    fn codepaths_unlisted_rejects_readme_md() { unlisted("README.md") }
    fn codepaths_unlisted_rejects_docs_guide_md() { unlisted("docs/guide.md") }
    fn codepaths_unlisted_rejects_github_workflows_ci_yml() { unlisted(".github/workflows/ci.yml") }
    fn codepaths_unlisted_rejects_src_cache_x() { unlisted("src/.cache/x") }
    fn codepaths_unlisted_rejects_elsewhere_js() { unlisted("../elsewhere.js") }
    fn codepaths_listed_accepts_src_main_rs() { listed("src/main.rs") }
    fn codepaths_listed_accepts_src_a_b_c_rs() { listed("src/a/b/c.rs") }
    fn codepaths_listed_accepts_src_generated_keep_rs() { listed("src/generated/keep.rs") }
    fn codepaths_listed_accepts_lib_a_c() { listed("lib/a.c") }
    fn codepaths_listed_accepts_bin_x_y() { listed("bin/x/y") }
    fn codepaths_listed_accepts_cargo_toml() { listed("Cargo.toml") }
    fn codepaths_listed_rejects_src_generated_x_rs() { listed("src/generated/x.rs") }
    fn codepaths_listed_rejects_lib_sub_a_c() { listed("lib/sub/a.c") }
    fn codepaths_listed_rejects_main_rs() { listed("main.rs") }
    fn codepaths_listed_rejects_readme_md() { listed("README.md") }
    fn codepaths_listed_rejects_src_x_stoic() { listed("src/x.stoic") }
    fn codepaths_listed_rejects_src_stoic_lock() { listed("src/stoic.lock") }
    fn codepaths_listed_rejects_spec_stoic_code() { listed("spec/stoic.code") }
    fn codepaths_listed_rejects_elsewhere_c() { listed("../elsewhere.c") }

    fn codepaths_says_why() {
        let p = with_s(".")?;
        let paths = ["src/app.js", "a.stoic", "stoic.lock", "tests/a.rs", "README.md", ".env", "../x.js"];
        let mut args = vec!["gate"];
        args.extend(paths);
        let o = p.stoic(&args);
        let said: Vec<String> = paths.iter().map(|q| says(&o, q)).collect::<Result<_, _>>()?;
        observe("default", &said.join(" | "))?;
        let tree = the_tree()?;
        let o = tree.stoic(&["gate", "src/main.rs", "main.rs", "--lock", "spec/stoic.lock"]);
        let said = [says(&o, "src/main.rs")?, says(&o, "main.rs")?];
        observe("listed", &said.join(" | "))
    }
    fn codepaths_root_is_the_work_tree() {
        let p = Project::new();
        p.git_init()?;
        p.write("spec/app.stoic", S);
        p.stoic(&["lock", "spec", "--lock", "spec/stoic.lock"]).exit(0)?;
        p.write(".gitignore", "build/\n");
        let o = p.stoic(&["gate", "src/app.js", "build/out.js", "--lock", "spec/stoic.lock"]);
        let top = [says(&o, "src/app.js")?, says(&o, "build/out.js")?];
        let o = p.stoic_in("spec", &["gate", "../src/app.js", "--lock", "stoic.lock"]);
        observe("top", &top.join(" | "))?;
        observe("from_spec", &says(&o, "../src/app.js")?)
    }
    fn codepaths_root_before_the_lock() {
        let p = Project::new();
        p.git_init()?;
        let o = p.stoic(&["gate", "src/x.js", "--lock", "spec/stoic.lock"]);
        observe("exit", &o.code_value())?;
        observe("says", &says(&o, "src/x.js")?)
    }
    fn codepaths_broken_file() {
        let p = with_s(".")?;
        p.write("stoic.code", "src/**\n!\n");
        let o = p.stoic(&["gate", "stoic.code", "src/app.js", "a.stoic"]);
        o.out_empty()?;
        let lines: Vec<&str> = o.stderr.lines().collect();
        same("stderr's line count", lines.len(), 4).map_err(|e| format!("{e}\n{}", o.stderr))?;
        same("the third line", lines[2], "allow  a.stoic: not implementation code (a spec)")?;
        observe("first", lines[0])?;
        observe("denied", lines[1])?;
        observe("next", lines[3])?;
        observe("exit", &o.code_value())
    }
}
