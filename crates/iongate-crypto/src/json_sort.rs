//! JSON key sorting + custom URL encoding — compatible with Java
//! `JSONObjectSortUtils`.
//!
//! The encoding matches Java's `URLEncoder.encode(value, "UTF-8")` with the
//! standard post-encode replacements that Java libraries apply.

use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use serde_json::Value;

// ---------------------------------------------------------------------------
// Custom percent-encoding set
// ---------------------------------------------------------------------------

/// Characters that Java's URLEncoder does **not** encode, minus the ones we
/// handle in the post-replacements.  We encode everything except unreserved
/// chars and then apply Java-compatible fixups.
const JAVA_ENCODE_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'!')
    .add(b'"')
    .add(b'#')
    .add(b'$')
    .add(b'%')
    .add(b'&')
    .add(b'\'')
    .add(b'(')
    .add(b')')
    .add(b'+')
    .add(b',')
    .add(b'/')
    .add(b':')
    .add(b';')
    .add(b'<')
    .add(b'=')
    .add(b'>')
    .add(b'?')
    .add(b'@')
    .add(b'[')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}')
    .add(b'~')
    .add(b'\r')
    .add(b'\n');

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Recursively sort JSON keys alphabetically and concatenate all leaf values
/// (in sorted-key order) into a single `String`.
///
/// Arrays are iterated in order; nested objects have their keys sorted too.
pub fn sort_value(json: &str) -> Result<String, serde_json::Error> {
    let v: Value = serde_json::from_str(json)?;
    let mut buf = String::new();
    collect_sorted(&v, &mut buf);
    Ok(buf)
}

/// Like [`sort_value`] but also applies Java-compatible URL encoding on the
/// concatenated result.
pub fn sort_value_and_encode(json: &str) -> Result<String, serde_json::Error> {
    let concatenated = sort_value(json)?;
    Ok(java_url_encode(&concatenated))
}

// ---------------------------------------------------------------------------
// Internals
// ---------------------------------------------------------------------------

fn collect_sorted(val: &Value, buf: &mut String) {
    match val {
        Value::Object(map) => {
            // Collect keys, sort alphabetically.
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for k in keys {
                if let Some(v) = map.get(k) {
                    collect_sorted(v, buf);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_sorted(item, buf);
            }
        }
        Value::String(s) => buf.push_str(s),
        Value::Number(n) => buf.push_str(&n.to_string()),
        Value::Bool(b) => buf.push_str(&b.to_string()),
        Value::Null => {}
    }
}

/// URL-encode a string the way Java's `URLEncoder.encode(s, "UTF-8")` does,
/// with the standard post-replacements.
fn java_url_encode(input: &str) -> String {
    let encoded = utf8_percent_encode(input, JAVA_ENCODE_SET).to_string();

    // Java-compatible post-replacements:
    //   + -> %20   (Java uses + for space; we percent-encode space, so this
    //               is already %20 from percent_encoding. But if a literal +
    //               appears it should become %20 — however percent_encoding
    //               already encodes + to %2B. We match the Java fixup list.)
    //   %21 -> !
    //   ' -> %27   (percent_encoding already encodes ' to %27)
    //   ( -> %28   (already encoded)
    //   ) -> %29   (already encoded)
    //   ~ -> %7E   (already encoded)
    //   \r -> %0D  (already encoded)
    //   \n -> %0A  (already encoded)
    //
    // The net effect: we only need to convert %21 back to !
    encoded
        .replace("%21", "!")
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_sort() {
        let json = r#"{"b":"2","a":"1","c":"3"}"#;
        assert_eq!(sort_value(json).unwrap(), "123");
    }

    #[test]
    fn nested_sort() {
        let json = r#"{"z":{"b":"B","a":"A"},"a":"first"}"#;
        let result = sort_value(json).unwrap();
        // "a" < "z", so "first" comes first, then inside z: "a"="A" < "b"="B"
        assert_eq!(result, "firstAB");
    }

    #[test]
    fn array_values() {
        let json = r#"{"items":[1,2,3],"name":"test"}"#;
        let result = sort_value(json).unwrap();
        // "items" < "name"
        assert_eq!(result, "123test");
    }

    #[test]
    fn encode_special_chars() {
        let json = r#"{"a":"hello world!","b":"foo&bar"}"#;
        let result = sort_value_and_encode(json).unwrap();
        // "hello world!" -> "hello%20world!" (%21 -> !)
        // "foo&bar" -> "foo%26bar"
        assert_eq!(result, "hello%20world!foo%26bar");
    }

    #[test]
    fn boolean_and_null() {
        let json = r#"{"flag":true,"nothing":null,"count":42}"#;
        let result = sort_value(json).unwrap();
        // "count" < "flag" < "nothing"
        assert_eq!(result, "42true");
    }

    #[test]
    fn empty_object() {
        assert_eq!(sort_value("{}").unwrap(), "");
    }

    #[test]
    fn tilde_encoded() {
        let json = r#"{"a":"hello~world"}"#;
        let result = sort_value_and_encode(json).unwrap();
        assert_eq!(result, "hello%7Eworld");
    }

    #[test]
    fn parentheses_encoded() {
        let json = r#"{"a":"(test)"}"#;
        let result = sort_value_and_encode(json).unwrap();
        assert_eq!(result, "%28test%29");
    }
}
