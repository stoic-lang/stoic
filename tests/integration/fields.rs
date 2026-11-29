//! Field sentences in the prose: what a field without rules says.

use stoic::{Format, compile};

fn prose(src: &str) -> String {
    let out = compile(src, Format::Prose);
    out.text
        .unwrap_or_else(|| panic!("{:?}", out.diagnostics))
        .trim_end()
        .to_string()
}

#[test]
fn a_note_without_rules_is_said_on_its_own() {
    assert_eq!(
        prose(r#"<method:checkout #results"the line totals" />"#),
        "A method `checkout`. Field `results`: the line totals."
    );
    // A note that already ends a sentence keeps its own punctuation.
    assert_eq!(
        prose(r#"<method:f #ok"is it done?" />"#),
        "A method `f`. Field `ok`: is it done?"
    );
}

#[test]
fn a_field_with_nothing_is_one_short_sentence() {
    let text = prose(r#"<method:remove #item @call="drop item" />"#);
    assert_eq!(
        text,
        "A method `remove` that does \"drop item\" on call. It has a field `item`."
    );
    assert!(!text.contains("no rules"));
}

#[test]
fn strictness_still_shows_without_rules() {
    assert_eq!(
        prose(r#"<f #a? #b?"maybe" />"#),
        "A f. It has a field `a` (can bend). Field `b` (can bend): maybe."
    );
}

#[test]
fn a_field_with_rules_still_keeps_its_note_in_brackets() {
    assert_eq!(
        prose(r#"<form #email"company domain only"("email") />"#),
        "A form. Field `email` (\"company domain only\") must match \"email\"."
    );
}
