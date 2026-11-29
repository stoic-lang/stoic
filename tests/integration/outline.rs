//! The brief's layout of a spec: a block per top-level element, a bullet
//! per event and field, children indented. `stoic FILE` keeps its prose.

use stoic::render::prose::outline;
use stoic::resolve::FsLoader;
use stoic::{Format, check_in, compile, parser::parse};

fn elements(src: &str) -> Vec<stoic::sema::Element> {
    let out = check_in(&parse(src).0, None, &FsLoader);
    // What verify can't enforce is beside the point of a layout.
    assert!(
        out.diagnostics.iter().all(|d| d.is_enforcement()),
        "{:?}",
        out.diagnostics
    );
    out.elements
}

#[test]
fn each_element_is_a_block_with_a_bullet_per_event_and_field() {
    let src = r#"<method:add"adds an item" #item("sku") #qty(>=1) @call="push item" @fail="log it" />
<method:undo @call="revert the last change" />"#;
    assert_eq!(
        outline(&elements(src)),
        "A method `add` (\"adds an item\").
- Does \"push item\" on call.
- Does \"log it\" on fail.
- Field `item` must match \"sku\".
- Field `qty` must be at least 1.

A method `undo`.
- Does \"revert the last change\" on call.
"
    );
}

#[test]
fn children_are_indented_under_their_parent() {
    let src = r#"<list=todos #more([remove])>
  <item* @click="toggle done" #title(edit) />
  <footer><button @click="clear done todos" /></footer>
</list>
<text=todos />"#;
    assert_eq!(
        outline(&elements(src)),
        "A list bound to `todos`.
- Field `more` provides actions on each item: remove.
- It has one item per entry in `todos`.
  - Does \"toggle done\" on click.
  - Field `title` supports `edit`.
- It contains a footer.
  - It contains a button.
    - Does \"clear done todos\" on click.

A text bound to `todos`.

`todos` is shared state: the button does \"clear done todos\" on click; the list and the text are bound to it.
"
    );
}

#[test]
fn tests_and_wildcards_stay_readable() {
    let src = r#"<form:f #a(+"x") @submit="save" @*! />
<test:t=f #a="x" @submit =>"saved" />"#;
    assert_eq!(
        outline(&elements(src)),
        "A form `f`.
- Does \"save\" on submit.
- Also handles every other event (strict).
- Field `a` accepts \"x\".

A test `t` of `f`: given `a` = \"x\", on submit, expect \"saved\".
"
    );
}

#[test]
fn plain_prose_is_unchanged() {
    let src = r#"<method:add #item("sku") @call="push item" />"#;
    assert_eq!(
        compile(src, Format::Prose).text.unwrap(),
        "A method `add` that does \"push item\" on call. Field `item` must match \"sku\".\n"
    );
}
