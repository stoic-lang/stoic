//! Shared-state sentences: when the prose links a bound name to the
//! handlers that mention it, and when it must not.

use stoic::{Format, compile};

fn prose(src: &str) -> String {
    let out = compile(src, Format::Prose);
    out.text
        .unwrap_or_else(|| panic!("{:?}", out.diagnostics))
        .trim_end()
        .to_string()
}

/// The link lines only: the sentences after the element descriptions.
fn links(src: &str) -> Vec<String> {
    let out = stoic::check_in(
        &stoic::parser::parse(src).0,
        None,
        &stoic::resolve::FsLoader,
    );
    stoic::render::prose::links(&out.elements)
}

#[test]
fn a_button_and_a_text_share_state() {
    let text = prose(r#"<button @click="increment x"/> <text=x/>"#);
    assert!(
        text.ends_with(
            "`x` is shared state: the button does \"increment x\" on click; \
             the text is bound to it."
        ),
        "{text}"
    );
    assert_eq!(
        links(r#"<button @click="increment x"/> <text=x/>"#).len(),
        1
    );
}

/// Elements named after methods, whose handlers mention each other and are
/// bound to (or tested against) each other: none of that is state.
const METHODS: &str = r#"<method:add #item("sku") @call="push item, then remove duplicates" />
<method:remove #item @call="drop item; undo can restore it" />
<method:checkout @call="sum items after remove and add" />
<method:rename=undo @call="rename, then record for undo" />
<method:undo @call="revert the last rename" />
<test:removes=remove #item="a" @call =>"item gone" />
<test:undoes=undo @call =>"name restored" />"#;

#[test]
fn methods_that_mention_each_other_share_nothing() {
    let text = prose(METHODS);
    assert!(!text.contains("shared"), "{text}");
    assert!(links(METHODS).is_empty());
}

#[test]
fn element_names_and_tags_never_link() {
    // `undo` is a method's name, `list` a tag: neither is state.
    assert!(links(r#"<method:undo /> <x=undo /> <button @click="call undo now" />"#).is_empty());
    assert!(links(r#"<list /> <x=list /> <button @click="clear the list" />"#).is_empty());
}

#[test]
fn tests_are_neither_readers_nor_writers() {
    assert!(
        links(r#"<form:f #a @submit="save f" /> <test:t=f #a="x" @submit =>"ok" />"#).is_empty()
    );
}

#[test]
fn a_mention_is_a_whole_word() {
    // Punctuation around the word doesn't hide it…
    assert_eq!(
        links(r#"<button @click="add x, then save" /> <text=x />"#).len(),
        1
    );
    assert_eq!(
        links(r#"<button @click="reset (x)." /> <text=x />"#).len(),
        1
    );
    // …but a word that merely contains it isn't a mention.
    assert!(links(r#"<button @click="add xs" /> <text=x />"#).is_empty());
    assert!(links(r#"<button @click="reset x_total" /> <text=x />"#).is_empty());
    // A one-word handler is a verb, not a mention.
    assert!(links(r#"<button @click="x" /> <text=x />"#).is_empty());
}

#[test]
fn the_reader_must_be_another_element() {
    // Only the input mentions and binds `draft`: nothing is shared.
    assert!(links(r#"<input=draft @keydown="add draft to todos" />"#).is_empty());
    // Once a button also mentions it, the input's own handler counts too.
    let l = links(
        r#"<input=draft @keydown="add draft to todos" /> <button @click="add draft to todos" />"#,
    );
    assert_eq!(l.len(), 1);
    assert!(l[0].contains("the input does \"add draft"), "{}", l[0]);
    assert!(l[0].contains("the button does"), "{}", l[0]);
}
