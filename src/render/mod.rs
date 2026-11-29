pub mod prose;
pub mod spec;

use crate::sema::{Element, Output};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Prose,
    Spec,
    Json,
}

impl std::str::FromStr for Format {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "prose" => Ok(Format::Prose),
            "spec" => Ok(Format::Spec),
            "json" => Ok(Format::Json),
            other => Err(format!(
                "unknown format `{other}` (expected prose, spec or json)"
            )),
        }
    }
}

/// Render a file: its elements and its file-level kept comments (`notes`).
pub fn render(elements: &[Element], notes: &[String], format: Format) -> String {
    match format {
        Format::Prose => prose::render(elements, notes),
        Format::Spec => spec::render(elements, notes),
        Format::Json => json(&Output {
            elements,
            comments: notes,
        }),
    }
}

/// Pretty JSON and a newline. Indentation makes it grow with the square of
/// the nesting depth (4.4 MB for 250 levels), so it's measured first and
/// written once into a buffer of the right size: growing one by doubling
/// copies it, holding up to twice the output at once.
fn json(model: &Output) -> String {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 += buf.len();
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut size = Count(0);
    serde_json::to_writer_pretty(&mut size, model).expect("IR serializes");
    let mut out = Vec::with_capacity(size.0 + 1);
    serde_json::to_writer_pretty(&mut out, model).expect("IR serializes");
    out.push(b'\n');
    String::from_utf8(out).expect("serde_json writes UTF-8")
}

#[cfg(test)]
mod tests {
    use crate::{Format, compile};

    const TEST: &str = r#"<form:accounts #username(>=3) @signup="create account" @add />
<test:taken"after ada"=accounts ^"ada signed up" ^"then bob signed up" #username="ADA"
  @signup =>"error taken" />
<test:args=accounts @add="'c', 199" =>"one more" />"#;

    fn out(format: Format) -> String {
        let o = compile(TEST, format);
        assert!(
            o.diagnostics.iter().all(|d| d.is_enforcement()),
            "{:?}",
            o.diagnostics
        );
        o.text.unwrap()
    }

    #[test]
    fn tests_read_with_their_steps_and_arguments() {
        let prose = out(Format::Prose);
        assert!(
            prose.contains(
                r#"A test `taken` ("after ada") of `accounts`: given ada signed up, then bob signed up, and `username` = "ADA", on signup, expect "error taken"."#
            ),
            "{prose}"
        );
        assert!(
            prose.contains(
                r#"A test `args` of `accounts`: on add with "'c', 199", expect "one more"."#
            ),
            "{prose}"
        );
        let spec = out(Format::Spec);
        assert!(
            spec.contains(
                "- test `taken` of accounts (\"after ada\")\n  - given \"ada signed up\"\n  - given \"then bob signed up\"\n  - given username: \"ADA\"\n  - on signup\n"
            ),
            "{spec}"
        );
        assert!(spec.contains("  - on add with \"'c', 199\"\n"), "{spec}");
    }

    fn json(src: &str) -> serde_json::Value {
        let o = compile(src, Format::Json);
        serde_json::from_str(&o.text.unwrap()).unwrap()
    }

    #[test]
    fn an_or_value_reads_as_an_exception_to_the_rules() {
        let text = |src: &str, f: Format| compile(src, f).text.unwrap();
        let src = "<m:f #d(>=1, |null, +=null, +=3, -=0) #e(>=1, <=9, |null) #g(|0) #h(>=1, |null, |0) @call />";
        let prose = text(src, Format::Prose);
        for said in [
            "Field `d` must be at least 1, or null, accepts null and 3, and rejects 0.",
            "Field `e` must be at least 1 and at most 9, or null.",
            "Field `g` may be 0.",
            "Field `h` must be at least 1, or null or 0.",
        ] {
            assert!(prose.contains(said), "{said}\n{prose}");
        }
        // Two clauses still read as two.
        assert!(
            text("<m #d(>=1, |null, +=null) />", Format::Prose)
                .contains("must be at least 1, or null, and accepts null."),
        );
        let spec = text(src, Format::Spec);
        assert!(
            spec.contains("      - limits: >= 1\n      - or: null\n"),
            "{spec}"
        );
        let v: serde_json::Value = serde_json::from_str(&text(src, Format::Json)).unwrap();
        assert_eq!(
            v["elements"][0]["fields"][1]["resolved"]["rules"],
            serde_json::json!([
                { "kind": "limit", "cmp": ">=", "value": 1 },
                { "kind": "limit", "cmp": "<=", "value": 9 },
                { "kind": "or", "value": "null" },
            ])
        );
    }

    #[test]
    fn json_has_kept_comments_on_elements_and_the_document() {
        // Without file-level ones: an object with the elements alone.
        let v = json("<!--! a's -->\n<a>\n  <!--!\n    b's,\n    two lines\n  -->\n  <b />\n</a>");
        let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["elements"]);
        let els = &v["elements"];
        assert_eq!(els[0]["comments"], serde_json::json!(["a's"]));
        assert_eq!(
            els[0]["children"][0]["comments"],
            serde_json::json!(["b's,\n    two lines"])
        );
        let v = json("<!-- private -->\n<a />");
        assert!(v["elements"][0].get("comments").is_none());
        assert!(v.get("comments").is_none());
        // With them: the same object, with the file's comments too.
        let v = json("<!--! left open: trimming -->\n\n<a />\n<!--! the end -->");
        assert_eq!(
            v["comments"],
            serde_json::json!(["left open: trimming", "the end"])
        );
        assert_eq!(v["elements"][0]["tag"], "a");
        assert!(v["elements"][0].get("comments").is_none());
        // Elements first, then the file's comments.
        let text = compile("<!--! n -->\n\n<a />", Format::Json).text.unwrap();
        assert!(text.starts_with("{\n  \"elements\": ["), "{text}");
        let empty = compile("", Format::Json).text.unwrap();
        assert_eq!(empty, "{\n  \"elements\": []\n}\n");
    }

    #[test]
    fn the_spec_hash_keeps_the_shape_it_always_had() {
        // Locks hash a file's elements as a plain array (or, with file-level
        // kept comments, `{"comments", "elements"}`), whatever JSON output
        // prints. These hashes were written by stoic before JSON output
        // became one object; they must never change.
        let spec = |src: &str| {
            let path = std::path::PathBuf::from("/p/a.stoic");
            let loader = crate::resolve::MapLoader([(path.clone(), src.to_string())].into());
            crate::lock::snapshot(&path, &loader).unwrap().spec
        };
        assert_eq!(
            spec("<a #x(>=1) />\n"),
            "776dabd1610390c24fdb5476f152c0a3488b8b5a3dc0b1a09d41f30b7960eb77"
        );
        assert_eq!(
            spec("<!--! Left open: rounding. -->\n\n<a #x(>=1) />\n"),
            "2563aefff1242addf14108b3f5d341c3360310c34fca87557dca86f9aee8309f"
        );
    }
}
