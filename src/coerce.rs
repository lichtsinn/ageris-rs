// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! What Jackson makes of a JSON value that Ageris for Java reads as a flag's value or as a modifiers' `type`.
//!
//! Java loads a flag written as `"TRUE"` or `1`, and a `type` written as `5` or `1e2`; Rust loads them with the same
//! meaning. Each case was measured against Ageris for Java with Jackson 2.22.3.

use serde_json::value::RawValue;

/// A value, and whether it was coerced from another JSON type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Coerced<T> {
    pub(crate) value: T,
    pub(crate) coerced: bool,
}

/// Why a flag value cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ValueProblem {
    /// Java reads it as null: `null`, an empty or blank text, or the text `null`.
    Missing,
    /// Java refuses it, with this message.
    Refused(String),
}

/// The flag value written as `raw`.
pub(crate) fn flag_value(raw: &RawValue) -> Result<Coerced<bool>, ValueProblem> {
    let written = raw.get();
    let refused = || {
        ValueProblem::Refused(format!(
            "The value of a feature flag must be true or false, but was {written}"
        ))
    };
    match written.as_bytes().first() {
        Some(b't') => Ok(Coerced {
            value: true,
            coerced: false,
        }),
        Some(b'f') => Ok(Coerced {
            value: false,
            coerced: false,
        }),
        Some(b'n') => Err(ValueProblem::Missing),
        Some(b'"') => {
            let text: String = serde_json::from_str(written).map_err(|_| refused())?;
            // Java's String.trim: every char up to U+0020 counts as space.
            let trimmed = text.trim_matches(|c: char| c <= ' ');
            match trimmed {
                "" | "null" => Err(ValueProblem::Missing),
                "true" | "True" | "TRUE" => Ok(Coerced {
                    value: true,
                    coerced: true,
                }),
                "false" | "False" | "FALSE" => Ok(Coerced {
                    value: false,
                    coerced: true,
                }),
                _ => Err(refused()),
            }
        }
        Some(b'-' | b'0'..=b'9') if is_integer(written) => Ok(Coerced {
            // Jackson: zero is false, any other integer, of any size, is true.
            value: written.bytes().any(|b| (b'1'..=b'9').contains(&b)),
            coerced: true,
        }),
        _ => Err(refused()),
    }
}

/// Why a modifiers' `type` cannot be read.
#[derive(Debug)]
pub(crate) enum TypeProblem {
    /// `null`, a list or an object: there is no type.
    Missing,
    /// A text serde_json cannot decode, such as one with an unpaired surrogate escape.
    Undecodable(serde_json::Error),
}

/// The text of a modifiers' `type` written as `raw`. `null`, a list and an object have none.
pub(crate) fn type_text(raw: &RawValue) -> Result<Coerced<String>, TypeProblem> {
    let written = raw.get();
    let none = || TypeProblem::Missing;
    let coerced = |value: String| {
        Ok(Coerced {
            value,
            coerced: true,
        })
    };
    match written.as_bytes().first() {
        Some(b'"') => serde_json::from_str::<String>(written)
            .map(|value| Coerced {
                value,
                coerced: false,
            })
            .map_err(TypeProblem::Undecodable),
        Some(b't' | b'f') => coerced(written.to_owned()),
        Some(b'-' | b'0'..=b'9') if is_integer(written) => {
            // Jackson keeps an integer as a number node, which loses the sign of zero.
            let zero = !written.bytes().any(|b| (b'1'..=b'9').contains(&b));
            coerced(if zero {
                "0".to_owned()
            } else {
                written.to_owned()
            })
        }
        Some(b'-' | b'0'..=b'9') => {
            // Jackson keeps any other number as a double and writes it with Double.toString.
            let double: f64 = written.parse().map_err(|_| none())?;
            coerced(java_double(double))
        }
        _ => Err(none()),
    }
}

/// True if the JSON number `written` has no fraction and no exponent.
fn is_integer(written: &str) -> bool {
    !written.contains(['.', 'e', 'E'])
}

/// The text Java's `Double.toString` gives `x` (Java 19 and later): the shortest decimal that reads back as `x`, written
/// plainly from 10^-3 up to 10^7 and in scientific notation outside, always with a digit after the point.
pub(crate) fn java_double(x: f64) -> String {
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    let magnitude = x.abs();
    if magnitude == 0.0 {
        return format!("{sign}0.0");
    }
    let (digits, exponent) = shortest_digits(magnitude);
    let plain = (1e-3..1e7).contains(&magnitude);
    let text = if plain {
        plain_decimal(&digits, exponent)
    } else {
        let (first, rest) = digits.split_at(1);
        let rest = if rest.is_empty() { "0" } else { rest };
        format!("{first}.{rest}E{exponent}")
    };
    format!("{sign}{text}")
}

/// The significant digits of the positive `x` without trailing zeros, and the decimal exponent of the first one.
fn shortest_digits(x: f64) -> (String, i32) {
    let mut scientific = format!("{x:e}");
    // Java chooses among decimals of one or two digits when the shortest has one: the closest to x that reads back as x.
    if !scientific.contains('.') {
        let two_digits = format!("{x:.1e}");
        if two_digits.parse::<f64>() == Ok(x) {
            scientific = two_digits;
        }
    }
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent = exponent.parse().unwrap_or(0);
    let mut digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    while digits.len() > 1 && digits.ends_with('0') {
        digits.pop();
    }
    (digits, exponent)
}

/// `digits` with the decimal point placed for `exponent`, with at least one digit on each side.
fn plain_decimal(digits: &str, exponent: i32) -> String {
    if exponent < 0 {
        let zeros = "0".repeat(usize::try_from(-exponent - 1).unwrap_or(0));
        return format!("0.{zeros}{digits}");
    }
    let integer_len = usize::try_from(exponent).unwrap_or(0) + 1;
    if digits.len() <= integer_len {
        let zeros = "0".repeat(integer_len - digits.len());
        format!("{digits}{zeros}.0")
    } else {
        let (integer, fraction) = digits.split_at(integer_len);
        format!("{integer}.{fraction}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(json: &str) -> Box<RawValue> {
        RawValue::from_string(json.to_owned()).unwrap()
    }

    fn value(json: &str) -> Result<Coerced<bool>, ValueProblem> {
        flag_value(&raw(json))
    }

    fn coerced<T>(value: T) -> Coerced<T> {
        Coerced {
            value,
            coerced: true,
        }
    }

    fn as_written<T>(value: T) -> Coerced<T> {
        Coerced {
            value,
            coerced: false,
        }
    }

    #[test]
    fn booleans_are_read_as_written() {
        assert_eq!(value("true"), Ok(as_written(true)));
        assert_eq!(value("false"), Ok(as_written(false)));
    }

    #[test]
    fn texts_of_true_and_false_are_coerced() {
        for json in [
            r#""true""#,
            r#""True""#,
            r#""TRUE""#,
            r#"" true ""#,
            r#""\ttrue\n""#,
            r#""\u0001true""#,
            r#""TRUE ""#,
        ] {
            assert_eq!(value(json), Ok(coerced(true)), "{json}");
        }
        for json in [r#""false""#, r#""False""#, r#""FALSE""#] {
            assert_eq!(value(json), Ok(coerced(false)), "{json}");
        }
    }

    #[test]
    fn integers_are_coerced_zero_to_false() {
        for json in [
            "1",
            "2",
            "-1",
            "10000000000",
            "123456789012345678901234567890",
        ] {
            assert_eq!(value(json), Ok(coerced(true)), "{json}");
        }
        for json in ["0", "-0"] {
            assert_eq!(value(json), Ok(coerced(false)), "{json}");
        }
    }

    #[test]
    fn null_and_empty_texts_are_missing() {
        for json in ["null", r#""""#, r#""  ""#, r#""null""#, r#"" null ""#] {
            assert_eq!(value(json), Err(ValueProblem::Missing), "{json}");
        }
    }

    #[test]
    fn everything_else_is_refused() {
        for json in [
            r#""tRUE""#,
            r#""yes""#,
            r#""1""#,
            r#""NULL""#,
            r#""Null""#,
            r#""fALSE""#,
            r#"" true""#,
            "0.0",
            "1.0",
            "1e2",
            "[true]",
            "[]",
            "{}",
            r#"{"value":true}"#,
        ] {
            assert_eq!(
                value(json),
                Err(ValueProblem::Refused(format!(
                    "The value of a feature flag must be true or false, but was {json}"
                ))),
                "{json}"
            );
        }
    }

    #[test]
    fn types_are_read_as_java_reads_them() {
        let cases = [
            ("5", "5"),
            ("-0", "0"),
            ("0", "0"),
            ("-5", "-5"),
            ("1.50", "1.5"),
            ("1e2", "100.0"),
            ("1E2", "100.0"),
            ("1E+2", "100.0"),
            ("0.1", "0.1"),
            ("1.0", "1.0"),
            ("100.0", "100.0"),
            ("1e-7", "1.0E-7"),
            ("1.0E10", "1.0E10"),
            ("123456789.123", "1.23456789123E8"),
            ("1e400", "Infinity"),
            ("-1e400", "-Infinity"),
            ("5.0e0", "5.0"),
            ("-0.0", "-0.0"),
            ("0.0", "0.0"),
            ("1e7", "1.0E7"),
            ("9999999.0", "9999999.0"),
            ("1e-3", "0.001"),
            ("0.00099", "9.9E-4"),
            ("12345678901234567890", "12345678901234567890"),
            (
                "123456789012345678901234567890",
                "123456789012345678901234567890",
            ),
            (
                "-123456789012345678901234567890",
                "-123456789012345678901234567890",
            ),
            ("1e23", "1.0E23"),
            ("2e-44", "2.0E-44"),
            ("4.9e-324", "4.9E-324"),
            ("1e-400", "0.0"),
            ("true", "true"),
            ("false", "false"),
            ("2147483648", "2147483648"),
            ("9223372036854775808", "9223372036854775808"),
        ];
        for (json, text) in cases {
            assert_eq!(
                type_text(&raw(json)).ok(),
                Some(coerced(text.to_owned())),
                "{json}"
            );
        }
    }

    #[test]
    fn texts_are_types_as_written() {
        assert_eq!(
            type_text(&raw(r#""user""#)).ok(),
            Some(as_written("user".to_owned()))
        );
        assert_eq!(
            type_text(&raw(r#""""#)).ok(),
            Some(as_written(String::new()))
        );
    }

    #[test]
    fn null_lists_and_objects_are_no_type() {
        for json in ["null", r#"["x"]"#, "{}"] {
            assert!(
                matches!(type_text(&raw(json)), Err(TypeProblem::Missing)),
                "{json}"
            );
        }
    }

    #[test]
    fn text_with_an_unpaired_surrogate_is_undecodable() {
        assert!(matches!(
            type_text(&raw(r#""\ud83d""#)),
            Err(TypeProblem::Undecodable(_))
        ));
    }
}
