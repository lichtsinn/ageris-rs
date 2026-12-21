// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! Numbers in config values that `serde_json::Value` cannot hold as Ageris for Java holds them.
//!
//! Java reads a config value into a Jackson tree: `1e400` becomes `Infinity`, an integer beyond 64 bits stays exact, and
//! `-0` is the integer 0. serde_json refuses the first, rounds the second to a double and reads the third as `-0.0`. So
//! Rust refuses the first two, naming the number, rather than answer something Java would not, and reads `-0` as 0.

use std::borrow::Cow;

/// The text of one JSON value, ready for serde_json: an integer written `-0` becomes ` 0`, and a number serde_json
/// cannot hold as Java does is refused. Borrowed when nothing changed.
pub(crate) fn normalized(value: &str) -> Result<Cow<'_, str>, String> {
    let bytes = value.as_bytes();
    let mut minus_zeros = Vec::new();
    let mut position = 0;
    while let Some(&byte) = bytes.get(position) {
        match byte {
            b'"' => position = after_text(bytes, position),
            b'-' | b'0'..=b'9' => {
                let end = bytes[position..]
                    .iter()
                    .position(|b| !matches!(b, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'))
                    .map_or(bytes.len(), |length| position + length);
                let token = value.get(position..end).unwrap_or_default();
                if check(token)? {
                    minus_zeros.push(position);
                }
                position = end;
            }
            _ => position += 1,
        }
    }
    if minus_zeros.is_empty() {
        return Ok(Cow::Borrowed(value));
    }
    let mut text = value.to_owned();
    for at in minus_zeros {
        // Both bytes are ASCII, so the text stays valid UTF-8.
        text.replace_range(at..at + 2, " 0");
    }
    Ok(Cow::Owned(text))
}

/// Checks one number token; true if it is the integer `-0`.
fn check(token: &str) -> Result<bool, String> {
    let integer = !token.contains(['.', 'e', 'E']);
    if integer {
        if token == "-0" {
            return Ok(true);
        }
        let fits = if token.starts_with('-') {
            token.parse::<i64>().is_ok()
        } else {
            token.parse::<u64>().is_ok()
        };
        if !fits {
            return Err(format!("number {token} does not fit in 64 bits"));
        }
    } else if token.parse::<f64>().is_ok_and(f64::is_infinite) {
        return Err(format!("number {token} is out of range of a double"));
    }
    Ok(false)
}

/// The position just after the text that starts at `start` with a quote.
fn after_text(bytes: &[u8], start: usize) -> usize {
    let mut position = start + 1;
    while let Some(&byte) = bytes.get(position) {
        match byte {
            b'\\' => position += 2,
            b'"' => return position + 1,
            _ => position += 1,
        }
    }
    position
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unchanged(text: &str) {
        assert!(
            matches!(normalized(text), Ok(Cow::Borrowed(same)) if same == text),
            "{text} -> {:?}",
            normalized(text)
        );
    }

    #[test]
    fn plain_values_are_borrowed_and_unchanged() {
        unchanged("{\"a\":1}");
        unchanged("1e-400");
        unchanged("18446744073709551615");
        unchanged("-9223372036854775808");
        unchanged("0.12345678901234567890123");
        unchanged("[true,null,\"x\",-1,-0.0,1E2,0e5]");
    }

    #[test]
    fn integer_minus_zero_reads_as_zero() {
        assert_eq!(normalized("-0").as_deref(), Ok(" 0"));
        assert_eq!(
            normalized("[-0,-0.0,\"-0\",{\"a\":-0}]").as_deref(),
            Ok("[ 0,-0.0,\"-0\",{\"a\": 0}]")
        );
    }

    #[test]
    fn numbers_beyond_a_double_are_refused() {
        assert_eq!(
            normalized("1e400"),
            Err("number 1e400 is out of range of a double".to_owned())
        );
        assert_eq!(
            normalized("[1,-1e400]"),
            Err("number -1e400 is out of range of a double".to_owned())
        );
    }

    #[test]
    fn integers_beyond_64_bits_are_refused() {
        assert_eq!(
            normalized("18446744073709551616"),
            Err("number 18446744073709551616 does not fit in 64 bits".to_owned())
        );
        assert_eq!(
            normalized("{\"a\":-9223372036854775809}"),
            Err("number -9223372036854775809 does not fit in 64 bits".to_owned())
        );
    }

    #[test]
    fn numbers_inside_texts_are_not_read() {
        unchanged("\"1e400 \\\" 99999999999999999999 -0\"");
        unchanged("{\"-0\":\"\\\\\",\"b\":1}");
    }
}
