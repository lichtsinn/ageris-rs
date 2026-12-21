// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The limits Jackson puts on what it reads, checked before parsing, so that Rust refuses exactly the files that Ageris
//! for Java refuses for their size. Only the first JSON value of the content is scanned, as Jackson reads only that.

use crate::Error;

/// Deepest nesting of objects and lists, the outermost object counting 1.
pub(crate) const MAX_DEPTH: usize = 1000;

/// Longest number, in digits of its integer, fraction and exponent together.
const MAX_NUMBER_DIGITS: usize = 1000;

/// Longest text, in UTF-16 units after unescaping, as Java counts the length of a string.
const MAX_STRING_UNITS: usize = 20_000_000;

/// Longest key of an object, in UTF-16 units after unescaping.
const MAX_NAME_UNITS: usize = 50_000;

/// Scans the first JSON value of `content` and returns its deepest nesting. Malformed JSON is left for the parser.
pub(crate) fn check(content: &str) -> Result<usize, Error> {
    let bytes = content.as_bytes();
    let mut position = 0;
    // For each open container: true for an object, whose next text is a key.
    let mut open: Vec<bool> = Vec::new();
    let mut expect_key = false;
    let mut deepest = 0;
    while let Some(&byte) = bytes.get(position) {
        match byte {
            b'{' | b'[' => {
                open.push(byte == b'{');
                if open.len() > MAX_DEPTH {
                    return Err(exceeds("document nesting depth", open.len(), MAX_DEPTH));
                }
                deepest = deepest.max(open.len());
                expect_key = byte == b'{';
                position += 1;
            }
            b'}' | b']' => {
                if open.pop().is_none() {
                    return Ok(deepest);
                }
                position += 1;
                if open.is_empty() {
                    return Ok(deepest);
                }
                expect_key = false;
            }
            b',' => {
                expect_key = open.last() == Some(&true);
                position += 1;
            }
            b'"' => {
                let (units, end) = string_units(bytes, position + 1);
                let (what, limit) = if expect_key {
                    ("name length", MAX_NAME_UNITS)
                } else {
                    ("string value length", MAX_STRING_UNITS)
                };
                if units > limit {
                    return Err(exceeds(what, units, limit));
                }
                position = end;
                expect_key = false;
                if open.is_empty() {
                    return Ok(deepest);
                }
            }
            b'-' | b'0'..=b'9' => {
                let end = bytes[position..]
                    .iter()
                    .position(|b| !matches!(b, b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'))
                    .map_or(bytes.len(), |length| position + length);
                let digits = bytes[position..end]
                    .iter()
                    .filter(|b| b.is_ascii_digit())
                    .count();
                if digits > MAX_NUMBER_DIGITS {
                    return Err(exceeds("number value length", digits, MAX_NUMBER_DIGITS));
                }
                position = end;
                if open.is_empty() {
                    return Ok(deepest);
                }
            }
            b':' | b' ' | b'\t' | b'\n' | b'\r' => position += 1,
            b't' | b'f' | b'n' => {
                let end = bytes[position..]
                    .iter()
                    .position(|b| !b.is_ascii_alphabetic())
                    .map_or(bytes.len(), |length| position + length);
                position = end;
                if open.is_empty() {
                    return Ok(deepest);
                }
            }
            // Not JSON: the parser says what is wrong.
            _ => return Ok(deepest),
        }
    }
    Ok(deepest)
}

/// The UTF-16 length of the text whose content starts at `start`, and the position after its closing quote.
fn string_units(bytes: &[u8], start: usize) -> (usize, usize) {
    let mut units = 0;
    let mut position = start;
    while let Some(&byte) = bytes.get(position) {
        match byte {
            b'"' => return (units, position + 1),
            // An escape is one unit; \uXXXX is one unit too, and a surrogate pair is two escapes.
            b'\\' => {
                units += 1;
                position += if bytes.get(position + 1) == Some(&b'u') {
                    6
                } else {
                    2
                };
            }
            // A four-byte UTF-8 character is a surrogate pair in UTF-16; continuation bytes count nothing.
            0xF0..=0xF7 => {
                units += 2;
                position += 1;
            }
            0x80..=0xBF => position += 1,
            _ => {
                units += 1;
                position += 1;
            }
        }
    }
    (units, position)
}

fn exceeds(what: &str, found: usize, limit: usize) -> Error {
    Error::Format(format!(
        "{what} ({found}) exceeds the maximum allowed ({limit})"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nested_lists(depth: usize) -> String {
        // The comment's lists sit at depth 4 and deeper: file object 1, feature-flags 2, entry 3.
        let lists = depth - 3;
        format!(
            r#"{{ "feature-flags": {{ "f": {{ "comment": {}{}, "value": true }} }} }}"#,
            "[".repeat(lists),
            "]".repeat(lists)
        )
    }

    fn refused(content: &str) -> String {
        match check(content) {
            Err(Error::Format(message)) => message,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    fn comment(json: &str) -> String {
        format!(r#"{{ "feature-flags": {{ "f": {{ "comment": {json}, "value": true }} }} }}"#)
    }

    #[test]
    fn depth_up_to_a_thousand() {
        assert_eq!(check(&nested_lists(1000)), Ok(1000));
        assert_eq!(
            refused(&nested_lists(1001)),
            "document nesting depth (1001) exceeds the maximum allowed (1000)"
        );
        assert_eq!(check("{}"), Ok(1));
        assert_eq!(check("5"), Ok(0));
    }

    #[test]
    fn numbers_up_to_a_thousand_digits() {
        let ones = |n: usize| "1".repeat(n);
        let too_long = "number value length (1001) exceeds the maximum allowed (1000)";
        assert!(check(&comment(&ones(1000))).is_ok());
        assert_eq!(refused(&comment(&ones(1001))), too_long);
        assert!(check(&comment(&format!("-{}", ones(1000)))).is_ok());
        assert!(check(&comment(&format!("1.{}", ones(999)))).is_ok());
        assert_eq!(refused(&comment(&format!("1.{}", ones(1000)))), too_long);
        assert!(check(&comment(&format!("{}.{}", ones(500), ones(500)))).is_ok());
        assert_eq!(
            refused(&comment(&format!("{}.{}", ones(500), ones(501)))),
            too_long
        );
        assert!(check(&comment(&format!("{}e1", ones(999)))).is_ok());
        assert_eq!(refused(&comment(&format!("{}e1", ones(1000)))), too_long);
        assert_eq!(refused(&comment(&format!("1.0e{}", ones(999)))), too_long);
        assert_eq!(refused(&comment(&format!("1e-{}", ones(1000)))), too_long);
    }

    #[test]
    fn strings_up_to_twenty_million_utf16_units() {
        assert!(check(&comment(&format!("\"{}\"", "\\n".repeat(20_000_000)))).is_ok());
        assert!(
            check(&comment(&format!(
                "\"{}\"",
                "\\uD83D\\uDE00".repeat(10_000_000)
            )))
            .is_ok()
        );
        assert_eq!(
            refused(&comment(&format!(
                "\"{}\"",
                "\\uD83D\\uDE00".repeat(10_000_001)
            ))),
            "string value length (20000002) exceeds the maximum allowed (20000000)"
        );
        // A character outside the basic plane, written as itself, is two units as well.
        assert_eq!(
            refused(&comment(&format!(
                "\"{}a\"",
                "\u{1F600}".repeat(10_000_000)
            ))),
            "string value length (20000001) exceeds the maximum allowed (20000000)"
        );
        assert!(check(&comment(&format!("\"{}\"", "é".repeat(20_000_000)))).is_ok());
    }

    #[test]
    fn names_up_to_fifty_thousand_utf16_units() {
        assert!(
            check(&comment(&format!(
                "{{ \"{}\": 1 }}",
                "\\uD83D\\uDE00".repeat(25_000)
            )))
            .is_ok()
        );
        assert_eq!(
            refused(&comment(&format!(
                "{{ \"{}\": 1 }}",
                "\\uD83D\\uDE00".repeat(25_001)
            ))),
            "name length (50002) exceeds the maximum allowed (50000)"
        );
        // A long text as a value is no name.
        assert!(
            check(&comment(&format!(
                "{{ \"a\": \"{}\" }}",
                "b".repeat(60_000)
            )))
            .is_ok()
        );
    }

    #[test]
    fn only_the_first_value_is_scanned() {
        assert_eq!(check(&format!("{{}} {}", "[".repeat(2000))), Ok(1));
        assert_eq!(check(&format!("{{}} {}", "1".repeat(2000))), Ok(1));
    }

    #[test]
    fn malformed_content_is_left_for_the_parser() {
        for content in ["", "nope", "{", "{\"a\": [1, 2", "\"open", "{\"a\" 1}"] {
            assert!(check(content).is_ok(), "{content}");
        }
    }
}
