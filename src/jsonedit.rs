//! Adding one entry to a JSON config file in place, as text: what was
//! there keeps its order, spacing and comments-free layout, and only the
//! entry (with any object it needs) is inserted. `serde_json` alone would
//! rewrite the whole file with its keys sorted.

/// `text` with `entry` (JSON) appended to the array at `path` (object keys
/// from the top), creating the objects and the array that are missing.
/// `Err` when `text` isn't a JSON object, or something on the path isn't
/// an object (the last: an array).
pub fn append(text: &str, path: &[&str], entry: &serde_json::Value) -> Result<String, String> {
    let bytes = text.as_bytes();
    let start = skip_ws(bytes, 0);
    if bytes.get(start) != Some(&b'{') {
        return Err("it isn't a JSON object".into());
    }
    let mut obj = start;
    let mut depth = 1;
    for (i, key) in path.iter().enumerate() {
        let last = i + 1 == path.len();
        match member(bytes, obj, key)? {
            Some((v_start, v_end)) => {
                let want = if last { b'[' } else { b'{' };
                if bytes[v_start] != want {
                    let what = if last { "an array" } else { "an object" };
                    return Err(format!("`{}` isn't {what}", path[..=i].join(".")));
                }
                if last {
                    return Ok(push_into_array(text, v_start, v_end, entry, depth + 1));
                }
                obj = v_start;
                depth += 1;
            }
            None => {
                // The rest of the path, built: `"key": {"next": [entry]}`.
                let mut value = serde_json::Value::Array(vec![entry.clone()]);
                for k in path[i + 1..].iter().rev() {
                    let mut m = serde_json::Map::new();
                    m.insert(k.to_string(), value);
                    value = serde_json::Value::Object(m);
                }
                return Ok(insert_member(text, obj, key, &value, depth));
            }
        }
    }
    Err("an empty path".into())
}

/// The value at `path`, parsed, for checking what's there.
pub fn at<'a>(value: &'a serde_json::Value, path: &[&str]) -> Option<&'a serde_json::Value> {
    path.iter().try_fold(value, |v, k| v.get(k))
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// The end (exclusive) of the JSON value starting at `i`.
fn value_end(b: &[u8], i: usize) -> Result<usize, String> {
    match b.get(i) {
        Some(b'"') => string_end(b, i),
        Some(b'{') | Some(b'[') => {
            let mut depth = 0usize;
            let mut j = i;
            while j < b.len() {
                match b[j] {
                    b'"' => {
                        j = string_end(b, j)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Ok(j + 1);
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            Err("it ends inside a value".into())
        }
        Some(_) => {
            let mut j = i;
            while j < b.len() && !matches!(b[j], b',' | b'}' | b']') && !b[j].is_ascii_whitespace()
            {
                j += 1;
            }
            Ok(j)
        }
        None => Err("it ends where a value should be".into()),
    }
}

fn string_end(b: &[u8], i: usize) -> Result<usize, String> {
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            b'"' => return Ok(j + 1),
            _ => j += 1,
        }
    }
    Err("it ends inside a string".into())
}

/// The span of `key`'s value in the object starting at `obj`.
fn member(b: &[u8], obj: usize, key: &str) -> Result<Option<(usize, usize)>, String> {
    let mut i = skip_ws(b, obj + 1);
    while i < b.len() && b[i] != b'}' {
        if b[i] != b'"' {
            return Err("it isn't valid JSON".into());
        }
        let k_end = string_end(b, i)?;
        let k: String = serde_json::from_slice(&b[i..k_end]).map_err(|e| e.to_string())?;
        i = skip_ws(b, k_end);
        if b.get(i) != Some(&b':') {
            return Err("it isn't valid JSON".into());
        }
        let v_start = skip_ws(b, i + 1);
        let v_end = value_end(b, v_start)?;
        if k == key {
            return Ok(Some((v_start, v_end)));
        }
        i = skip_ws(b, v_end);
        if b.get(i) == Some(&b',') {
            i = skip_ws(b, i + 1);
        }
    }
    Ok(None)
}

/// `value` pretty-printed, its lines after the first indented `depth`
/// levels of two spaces.
fn pretty(value: &serde_json::Value, depth: usize) -> String {
    let text = serde_json::to_string_pretty(value).expect("JSON");
    let pad = "  ".repeat(depth);
    text.lines()
        .enumerate()
        .map(|(n, l)| {
            if n == 0 {
                l.to_string()
            } else {
                format!("{pad}{l}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `text` with `"key": value` added last in the object at `obj`, nested
/// `depth` levels deep.
fn insert_member(
    text: &str,
    obj: usize,
    key: &str,
    value: &serde_json::Value,
    depth: usize,
) -> String {
    let b = text.as_bytes();
    let end = value_end(b, obj).expect("checked") - 1; // the `}`
    let inner = text[obj + 1..end].trim();
    let pad = "  ".repeat(depth);
    let close_pad = "  ".repeat(depth - 1);
    let member = format!(
        "{pad}{}: {}",
        serde_json::to_string(key).expect("JSON"),
        pretty(value, depth)
    );
    let before = text[..end].trim_end();
    if inner.is_empty() {
        format!("{}\n{member}\n{close_pad}{}", &text[..=obj], &text[end..])
    } else {
        format!("{before},\n{member}\n{close_pad}{}", &text[end..])
    }
}

/// `text` with `entry` added last in the array spanning `start..end`.
fn push_into_array(
    text: &str,
    start: usize,
    end: usize,
    entry: &serde_json::Value,
    depth: usize,
) -> String {
    let close = end - 1; // the `]`
    let inner = text[start + 1..close].trim();
    let pad = "  ".repeat(depth);
    let close_pad = "  ".repeat(depth - 1);
    let item = format!("{pad}{}", pretty(entry, depth));
    if inner.is_empty() {
        format!("{}\n{item}\n{close_pad}{}", &text[..=start], &text[close..])
    } else {
        format!(
            "{},\n{item}\n{close_pad}{}",
            text[..close].trim_end(),
            &text[close..]
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parsed(s: &str) -> serde_json::Value {
        serde_json::from_str(s).unwrap_or_else(|e| panic!("{e}:\n{s}"))
    }

    #[test]
    fn missing_objects_and_the_array_are_created_and_the_rest_kept_in_order() {
        let text = "{\n  \"zeta\": 1,\n  \"alpha\": {\"x\": [1, 2]}\n}\n";
        let out = append(text, &["hooks", "PreToolUse"], &json!({"a": 1})).unwrap();
        assert!(
            out.starts_with("{\n  \"zeta\": 1,\n  \"alpha\": {\"x\": [1, 2]},\n  \"hooks\""),
            "{out}"
        );
        assert_eq!(parsed(&out)["hooks"]["PreToolUse"], json!([{"a": 1}]));
        assert_eq!(parsed(&out)["zeta"], json!(1));
    }

    #[test]
    fn an_entry_is_appended_to_an_array_that_exists() {
        let text = "{\"hooks\": {\"PreToolUse\": [{\"old\": true}], \"Stop\": []}}";
        let out = append(text, &["hooks", "PreToolUse"], &json!({"new": "a \"q\""})).unwrap();
        assert_eq!(
            parsed(&out)["hooks"]["PreToolUse"],
            json!([{"old": true}, {"new": "a \"q\""}])
        );
        assert_eq!(parsed(&out)["hooks"]["Stop"], json!([]));
        let empty = append("{}", &["a"], &json!(1)).unwrap();
        assert_eq!(parsed(&empty), json!({"a": [1]}));
        let empty_array = append("{\"a\": [ ]}", &["a"], &json!(1)).unwrap();
        assert_eq!(parsed(&empty_array), json!({"a": [1]}));
    }

    #[test]
    fn what_isnt_an_object_or_array_on_the_path_is_an_error() {
        assert_eq!(
            append("[]", &["a"], &json!(1)).unwrap_err(),
            "it isn't a JSON object"
        );
        assert_eq!(
            append("{\"a\": 1}", &["a", "b"], &json!(1)).unwrap_err(),
            "`a` isn't an object"
        );
        assert_eq!(
            append("{\"a\": {}}", &["a"], &json!(1)).unwrap_err(),
            "`a` isn't an array"
        );
    }
}
