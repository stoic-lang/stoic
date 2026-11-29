//! Common vocabulary, used only for completion suggestions. Nothing here is
//! enforced or translated: any event name or capability is valid and passes
//! through verbatim, for whoever reads the output to interpret.

/// Event names offered by completion. Suggestions only.
pub const COMMON_EVENTS: &[&str] = &[
    "click",
    "dblclick",
    "hover",
    "focus",
    "blur",
    "input",
    "change",
    "submit",
    "keydown",
    "keyup",
    "scroll",
    "load",
    "mouseenter",
    "mouseleave",
    "contextmenu",
];

/// Field capabilities offered by completion. Suggestions only.
pub const COMMON_CAPABILITIES: &[&str] = &[
    "sort", "filter", "search", "edit", "hide", "resize", "group", "copy", "reorder",
];

pub const ACTIONS: &[&str] = &[
    "add",
    "remove",
    "update",
    "duplicate",
    "archive",
    "export",
    "view",
];

pub const FORMATS: &[&str] = &[
    "email", "url", "phone", "date", "number", "uuid", "password",
];

pub const TAGS: &[&str] = &[
    "button", "table", "row", "form", "input", "textarea", "select", "list", "item", "link",
    "image",
];
