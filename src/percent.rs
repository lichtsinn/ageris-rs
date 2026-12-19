// Copyright 2026 Mario Lichtsinn
// SPDX-License-Identifier: Apache-2.0

//! The `percent` of a rule, read exactly as it is written in the file.
//!
//! A JSON number is never taken through `f64` here: a double drops decimals beyond the sixteenth or so, and Ageris for
//! Java counts the decimals as written.

use crate::coerce::Coerced;

/// The number of buckets, from 0 to 10,000, that a `percent` written as `written` (the JSON number text) stands for;
/// coerced when Java could not read the number exactly and read it as the double 0, as for `1e-2147483648`.
pub(crate) fn threshold(written: &str) -> Result<Coerced<u32>, String> {
    let number = Written::parse(written)
        .ok_or_else(|| format!("\"percent\" must be a number in a rule, but was {written}"))?;
    let out_of_range =
        || format!("\"percent\" must be between 0 and 100 in a rule, but was {written}");
    let exact = |value| Coerced {
        value,
        coerced: false,
    };
    if number.digits.is_empty() {
        return Ok(exact(0));
    }
    if number.beyond_java_decimal {
        // Java's BigDecimal refuses the number, so Java checks the double instead: 0 for a negative exponent, infinite
        // for a positive one.
        return if number.exponent < 0 {
            Ok(Coerced {
                value: 0,
                coerced: true,
            })
        } else {
            Err(out_of_range())
        };
    }
    if number.scale > MAX_DECIMALS {
        return Err(format!(
            "\"percent\" may have at most two decimals in a rule, but was {written}"
        ));
    }
    if number.negative {
        return Err(out_of_range());
    }
    // The value times 100 is digits * 10^(2 - scale), a whole number since the scale is at most 2.
    let digits: u64 = number.digits.parse().map_err(|_| out_of_range())?;
    let power =
        u32::try_from(MAX_DECIMALS.saturating_sub(number.scale)).map_err(|_| out_of_range())?;
    let buckets = 10u64
        .checked_pow(power)
        .and_then(|factor| digits.checked_mul(factor))
        .ok_or_else(out_of_range)?;
    u32::try_from(buckets)
        .ok()
        .filter(|buckets| *buckets <= MAX_BUCKETS)
        .map(exact)
        .ok_or_else(out_of_range)
}

const MAX_DECIMALS: i64 = 2;
const MAX_BUCKETS: u32 = 10_000;

/// A JSON number as written: its significant digits without leading or trailing zeros, and its scale, the number of
/// decimal places the digits are shifted by. Zero has no digits and scale 0.
struct Written {
    negative: bool,
    digits: String,
    scale: i64,
    exponent: i64,
    /// True when Java's `new BigDecimal(written)` throws: the exponent, or the fraction digits less the exponent, do
    /// not fit an `int`.
    beyond_java_decimal: bool,
}

impl Written {
    fn parse(written: &str) -> Option<Self> {
        let (negative, rest) = match written.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, written),
        };
        let (mantissa, exponent) = match rest.find(['e', 'E']) {
            Some(at) => (&rest[..at], saturating_exponent(&rest[at + 1..])?),
            None => (rest, 0),
        };
        let (integer, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let all_digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        if !all_digits(integer) || (mantissa.contains('.') && !all_digits(fraction)) {
            return None;
        }
        let joined = format!("{integer}{fraction}");
        let significant = joined.trim_start_matches('0');
        let digits = significant.trim_end_matches('0');
        if digits.is_empty() {
            return Some(Self {
                negative,
                digits: String::new(),
                scale: 0,
                exponent,
                beyond_java_decimal: false,
            });
        }
        let dropped = i64::try_from(significant.len() - digits.len()).unwrap_or(i64::MAX);
        let fraction_len = i64::try_from(fraction.len()).unwrap_or(i64::MAX);
        let fits_int = |value: i64| i32::try_from(value).is_ok();
        let beyond_java_decimal =
            !fits_int(exponent) || !fits_int(fraction_len.saturating_sub(exponent));
        let scale = fraction_len
            .saturating_sub(exponent)
            .saturating_sub(dropped);
        Some(Self {
            negative,
            digits: digits.to_owned(),
            scale,
            exponent,
            beyond_java_decimal,
        })
    }
}

/// The exponent of a JSON number, saturated at the bounds of `i64`: any exponent that large is out of range anyway.
fn saturating_exponent(written: &str) -> Option<i64> {
    let (negative, digits) = match written.as_bytes().first() {
        Some(b'-') => (true, &written[1..]),
        Some(b'+') => (false, &written[1..]),
        _ => (false, written),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let magnitude = digits.parse::<i64>().unwrap_or(i64::MAX);
    Some(if negative { -magnitude } else { magnitude })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepted_ways_of_writing_a_percentage() {
        let accepted = [
            ("0", 0),
            ("10", 1000),
            ("2.94", 294),
            ("2.93", 293),
            ("10.00", 1000),
            ("10.000", 1000),
            ("1e1", 1000),
            ("1E2", 10000),
            ("1E+2", 10000),
            ("100", 10000),
            ("100.0", 10000),
            ("99.99", 9999),
            ("0.01", 1),
            ("-0", 0),
            ("-0.0", 0),
            ("0e5", 0),
            ("0.10", 10),
            ("0.000e-400", 0),
            ("1000e-1", 10000),
        ];
        for (written, buckets) in accepted {
            assert_eq!(
                threshold(written),
                Ok(Coerced {
                    value: buckets,
                    coerced: false
                }),
                "{written}"
            );
        }
    }

    /// Java's BigDecimal cannot hold these, so Java falls back to the double, which is 0: they load as 0 percent.
    #[test]
    fn exponents_java_cannot_hold_are_read_as_java_reads_them() {
        for written in [
            "1e-2147483648",
            "1.5e-2147483647",
            "5e-99999999999999999999",
            "0.5e-2147483647",
            "-1.00e-2147483646",
            "1000e-2147483649",
            "1e-00000000002147483648",
            "1e-9999999999",
            "-1e-2147483648",
        ] {
            assert_eq!(
                threshold(written),
                Ok(Coerced {
                    value: 0,
                    coerced: true
                }),
                "{written}"
            );
        }
        assert_eq!(
            threshold("0e9999999999"),
            Ok(Coerced {
                value: 0,
                coerced: false
            })
        );
        assert_eq!(
            threshold("0e-9999999999"),
            Ok(Coerced {
                value: 0,
                coerced: false
            })
        );
        assert_eq!(
            threshold("1e-000000000001"),
            Ok(Coerced {
                value: 10,
                coerced: false
            })
        );
        assert_eq!(
            threshold("1e+00000000001"),
            Ok(Coerced {
                value: 1000,
                coerced: false
            })
        );
        for written in [
            "1e-2147483647",
            "1.5e-2147483646",
            "1e-999999999",
            "12345678901e-2147483640",
            "1e-0000000000100",
        ] {
            assert_eq!(
                threshold(written),
                Err(format!(
                    "\"percent\" may have at most two decimals in a rule, but was {written}"
                )),
                "{written}"
            );
        }
        for written in ["1e9999999999", "1e2147483648"] {
            assert_eq!(
                threshold(written),
                Err(format!(
                    "\"percent\" must be between 0 and 100 in a rule, but was {written}"
                )),
                "{written}"
            );
        }
    }

    #[test]
    fn more_than_two_decimals_are_refused() {
        for written in [
            "0.125",
            "0.10000000000000001",
            "100.00000000000000001",
            "9.999999999999999999",
            "1e-400",
            "-0.125",
            "150.125",
        ] {
            let message = threshold(written).unwrap_err();
            assert_eq!(
                message,
                format!("\"percent\" may have at most two decimals in a rule, but was {written}")
            );
        }
    }

    #[test]
    fn values_outside_zero_to_hundred_are_refused() {
        for written in [
            "150",
            "-1",
            "1e400",
            "100.01",
            "1e1234567890123456789012345",
            "-1e400",
            "-0.01",
            "123456789012345678901234567890",
        ] {
            let message = threshold(written).unwrap_err();
            assert_eq!(
                message,
                format!("\"percent\" must be between 0 and 100 in a rule, but was {written}")
            );
        }
    }
}
