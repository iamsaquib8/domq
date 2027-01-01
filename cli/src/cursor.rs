//! Cursors: the opaque tokens that say where the next page of a list
//! starts.
//!
//! A cursor belongs to the call that made it: it carries a checksum of
//! the tool, the arguments that decide what the list is and the page it
//! read, so a cursor cannot be carried over to another list. The server
//! keeps no state: the cursor says everything the next page needs.
//!
//! The checksum is not a secret: it catches a cursor used with the wrong
//! call, not an attacker.

use crate::hash::Fnv;
use crate::json::Value;

/// A cursor: where the next page starts, and the checksum of the call it
/// belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cursor {
    /// The index of the first item of the next page.
    pub(crate) start: usize,
    /// The checksum of the call the cursor was made for.
    pub(crate) checksum: u64,
}

impl Cursor {
    /// The cursor as the model sees it: opaque, and passed back as it is.
    pub(crate) fn encode(&self) -> String {
        format!("{}:{:016x}", self.start, self.checksum)
    }

    /// A cursor the model sent back, or `None` when it is not one of ours.
    pub(crate) fn decode(text: &str) -> Option<Cursor> {
        let (start, checksum) = text.split_once(':')?;
        Some(Cursor {
            start: start.parse().ok()?,
            checksum: u64::from_str_radix(checksum, 16).ok()?,
        })
    }
}

/// A checksum of the call a cursor belongs to: the tool, the arguments
/// that decide what the list is and the page it reads. The same call
/// gets the same checksum; another one gets another, so a cursor cannot
/// be carried over to a different list.
///
/// The arguments that do not decide the list are left out: the page
/// itself (hashed as the text it is), the cursor (it changes with every
/// page) and the limit (it changes how the list is cut, not what it is).
pub(crate) fn checksum(tool: &str, schema: &Value, members: &[(String, Value)], page: &str) -> u64 {
    let mut hash = Fnv::new();
    hash.field(tool.as_bytes());
    let properties: &[(String, Value)] = match schema.get("properties") {
        Some(Value::Object(members)) => members,
        _ => &[],
    };
    // The arguments in a fixed order, so that the order they came in is
    // not part of the call.
    let mut names: Vec<&str> = properties.iter().map(|(name, _)| name.as_str()).collect();
    names.sort_unstable();
    for name in names {
        if matches!(name, "html" | "path" | "cursor" | "limit") {
            continue;
        }
        // The value the call had: what was passed, or the default it
        // takes when left out.
        let value = members
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
            .filter(|value| **value != Value::Null)
            .or_else(|| {
                properties
                    .iter()
                    .find(|(key, _)| key == name)
                    .and_then(|(_, spec)| spec.get("default"))
            });
        if let Some(value) = value {
            hash.field(name.as_bytes());
            hash_value(&mut hash, value);
        }
    }
    // The page itself: the same text gives the same list.
    hash.field(page.as_bytes());
    hash.0
}

/// The value in the hash, with a tag for its type, so that the string
/// "1" and the number 1 are not the same.
fn hash_value(hash: &mut Fnv, value: &Value) {
    match value {
        Value::Null => hash.field(b"null"),
        Value::Bool(yes) => {
            hash.field(b"bool");
            hash.field(if *yes { b"1" } else { b"0" });
        }
        Value::Number(number) => {
            hash.field(b"number");
            // A number the model wrote as a float ("50.0") is the same
            // number as the default ("50").
            let number = number.parse::<u64>().map_or_else(
                |_| {
                    number
                        .parse::<f64>()
                        .ok()
                        .filter(|n| n.fract() == 0.0 && (0.0..=1e15).contains(n))
                        .map_or_else(|| number.clone(), |n| format!("{n}"))
                },
                |n| n.to_string(),
            );
            hash.field(number.as_bytes());
        }
        Value::String(text) => {
            hash.field(b"string");
            hash.field(text.as_bytes());
        }
        Value::Array(items) => {
            hash.field(b"array");
            // The count: a list has no end marker either, so without
            // it the items of one list and the fields around it hash
            // the same.
            hash.field(items.len().to_string().as_bytes());
            for item in items {
                hash_value(hash, item);
            }
        }
        Value::Object(members) => {
            hash.field(b"object");
            // The count of members: an object has no end marker, so
            // without it the members of one object and the fields
            // around it hash the same.
            hash.field(members.len().to_string().as_bytes());
            // Sorted by name: the order the members came in is not part
            // of the call.
            let mut members: Vec<&(String, Value)> = members.iter().collect();
            members.sort_by(|(name, _), (other, _)| name.cmp(other));
            for (name, value) in members {
                hash.field(name.as_bytes());
                hash_value(hash, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_round_trips() {
        let cursor = Cursor {
            start: 50,
            checksum: 0x0123_4567_89ab_cdef,
        };
        assert_eq!(Cursor::decode(&cursor.encode()), Some(cursor));
    }

    #[test]
    fn a_cursor_that_is_not_one_is_none() {
        for text in ["", "50", "abc:0123", "50:", "50:zz", "-1:00"] {
            assert_eq!(Cursor::decode(text), None, "{text:?}");
        }
    }

    #[test]
    fn the_members_of_an_object_are_counted() {
        // The fields of one `extract` call and the fields of another
        // hash the same without a count: `fields` with one member and
        // `selector` beside it, or `fields` with both as members.
        let schema = crate::json::parse(
            r#"{"properties":{"fields":{"type":"object"},"selector":{"type":"string"}}}"#,
        )
        .expect("the schema");
        let arguments = |text: &str| match crate::json::parse(text).expect("the arguments") {
            Value::Object(members) => members,
            _ => panic!("not an object"),
        };
        let beside = arguments(r#"{"fields":{"a":"p"},"selector":".card"}"#);
        let inside = arguments(r#"{"fields":{"a":"p","selector":".card"}}"#);
        assert_ne!(
            checksum("extract", &schema, &beside, "<p>"),
            checksum("extract", &schema, &inside, "<p>")
        );
    }
}
