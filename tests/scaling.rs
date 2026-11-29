//! Guards against the compiler going quadratic again: a spec 4× the size
//! must take well under 16× as long.
//!
//! The timing test is `#[ignore]`d because debug builds and busy machines
//! make timings noisy. Run it with:
//!
//! ```sh
//! cargo test --release --test scaling -- --ignored
//! ```

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use stoic::resolve::{MapLoader, Session};
use stoic::{Format, checks, compile_in, parser, sema};

/// A spec with `n` named elements, each with fields, rules and examples,
/// handlers that mention names other elements are bound to, a repeated
/// child, local and cross-file reuse, and a test (about 6 test IDs each).
fn spec(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let g = i % 7;
        s.push_str(&format!(
            "<panel:p{i}=count{g} #name{i}(>=3, <=20, !\" \", +\"ada\", -\"a b\", +\"Ada\") \
             #ref=p{prev} #ext=lib.parts.like \
             @click=\"increment count{next}\" @hover=\"show count{g} and total\">\n  \
             <row* =count{g} @click=\"decrement count{g}\" />\n  \
             <label:l{i}=total @set=\"reset total\" />\n</panel>\n",
            prev = i.saturating_sub(1),
            next = (i + 1) % 7,
        ));
        if i % 3 == 0 {
            s.push_str(&format!(
                "<panel:r{i}->p{i} #extra(sort) @click=\"other count{g}\" />\n"
            ));
        }
        if i % 5 == 0 {
            s.push_str(&format!(
                "<button:b{i}->lib.parts.like #-n @tap=\"tap total\" />\n"
            ));
        }
        s.push_str(&format!(
            "<test:t{i}=p{i} #name{i}=\"ada\" @click =>\"done {i}\" />\n"
        ));
    }
    s
}

const PARTS: &str = "<button:like #n(sort, >=1, +\"1\") @click=\"toggle liked\" @~hover />\n\
                     <test:lt=like #n=\"1\" @click =>\"liked\" />\n";

fn loader() -> MapLoader {
    MapLoader(
        [(PathBuf::from("/s/lib/parts.stoic"), PARTS.to_string())]
            .into_iter()
            .collect(),
    )
}

/// Compile `src` to prose and collect its tests, as `stoic` and `stoic
/// tests` do; returns how many tests it has.
fn compile_and_check(src: &str, loader: &MapLoader) -> usize {
    let path = Path::new("/s/main.stoic");
    let out = compile_in(src, Format::Prose, Some(path), loader);
    assert!(out.text.is_some(), "{:?}", &out.diagnostics[..1]);
    let (doc, _) = parser::parse(src);
    let (elements, _) = sema::analyze_in(&doc, Some(path), loader);
    let (tests, mut diags) = checks::collect(&doc, &elements, Some(path), loader);
    diags.retain(|d| !d.is_enforcement());
    assert!(diags.is_empty(), "{:?}", &diags[..1]);
    tests.len()
}

fn best_of_3(src: &str, loader: &MapLoader) -> Duration {
    (0..3)
        .map(|_| {
            let start = Instant::now();
            compile_and_check(src, loader);
            start.elapsed()
        })
        .min()
        .unwrap()
}

#[test]
#[ignore = "timing: run with `cargo test --release --test scaling -- --ignored`"]
fn four_times_the_spec_takes_less_than_eight_times_as_long() {
    let loader = loader();
    let (small, large) = (spec(300), spec(1200));
    // Warm up (allocator, page faults) before timing.
    compile_and_check(&small, &loader);
    let t_small = best_of_3(&small, &loader);
    let t_large = best_of_3(&large, &loader);
    let ratio = t_large.as_secs_f64() / t_small.as_secs_f64();
    eprintln!("300 elements: {t_small:?}, 1200: {t_large:?}, ratio {ratio:.2} (linear is 4)");
    assert!(
        ratio < 8.0,
        "4x the spec took {ratio:.1}x as long ({t_small:?} -> {t_large:?}): something went quadratic"
    );
}

/// The generator above makes a valid spec, so the timing test measures
/// real work; and compiling (which skips test definitions) reports the same
/// diagnostics as collecting the tests in full.
#[test]
fn the_synthetic_spec_is_valid_and_both_checks_agree() {
    let loader = loader();
    let src = spec(40);
    assert!(compile_and_check(&src, &loader) > 200);

    // With problems: duplicate IDs, an unknown target, an unknown field.
    let bad = format!(
        "{src}<test:t1=p1 @click =>\"again\" />\n<test:u=nowhere @click =>\"x\" />\n\
         <test:v=p2 #nope=\"1\" @click =>\"x\" />\n"
    );
    let path = Path::new("/s/main.stoic");
    let (doc, _) = parser::parse(&bad);
    let session = Session::new(&loader);
    session.enter(Some(path));
    let a = sema::analyze_with(&doc, Some(path), &session);
    let full = checks::collect_with(&a.nodes, &a.elements, Some(path), &session);
    let quick = checks::check_with(&a.nodes, &a.elements, Some(path), &session);
    let messages = |d: &[stoic::span::Diagnostic]| -> Vec<String> {
        d.iter()
            .map(|d| format!("{}: {}", d.span.start, d.message))
            .collect()
    };
    assert!(full.diags.len() >= 3, "{:?}", messages(&full.diags));
    assert_eq!(messages(&full.diags), messages(&quick.diags));
    assert!(quick.tests.is_empty());
}
