//! Exact decimal strings and calendar days, with no dependency and no floating point.

use std::cmp::Ordering;

use crate::limits::MAX_DECIMAL_CHARS;

/// A decimal string of the contract: an optional `-`, digits, an optional `.` and digits, at most 30 characters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Decimal {
    neg: bool,
    /// The digits of the integer and the fraction together, without leading zeros (empty is zero).
    mag: Vec<u8>,
    /// How many of the last digits of `mag` are the fraction.
    scale: usize,
}

impl Decimal {
    pub(crate) fn parse(s: &str) -> Option<Self> {
        if s.is_empty() || s.len() > MAX_DECIMAL_CHARS {
            return None;
        }
        let (neg, rest) = match s.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, s),
        };
        let (int, frac) = match rest.split_once('.') {
            Some((i, f)) => (i, f),
            None => (rest, ""),
        };
        let all_digits = |p: &str| p.bytes().all(|b| b.is_ascii_digit());
        if int.is_empty()
            || !all_digits(int)
            || (rest.contains('.') && (frac.is_empty() || !all_digits(frac)))
        {
            return None;
        }
        let digits: Vec<u8> = int.bytes().chain(frac.bytes()).map(|b| b - b'0').collect();
        let mag = strip(digits);
        let neg = neg && !mag.is_empty();
        Some(Self {
            neg,
            mag,
            scale: frac.len(),
        })
    }

    /// The magnitude with the fraction padded to `scale` digits.
    fn at_scale(&self, scale: usize) -> Vec<u8> {
        let mut v = self.mag.clone();
        if !v.is_empty() {
            v.extend(std::iter::repeat_n(0, scale - self.scale));
        }
        v
    }

    pub(crate) fn cmp(&self, other: &Self) -> Ordering {
        let scale = self.scale.max(other.scale);
        let (a, b) = (self.at_scale(scale), other.at_scale(scale));
        match (self.neg, other.neg) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => cmp_mag(&a, &b),
            (true, true) => cmp_mag(&b, &a),
        }
    }

    pub(crate) fn is_positive(&self) -> bool {
        !self.neg && !self.mag.is_empty()
    }

    /// Whether `self - from` is a whole number of `step`s. `step` must be positive.
    pub(crate) fn is_on_step(&self, from: &Self, step: &Self) -> bool {
        let scale = self.scale.max(from.scale).max(step.scale);
        let (v, f, s) = (
            self.at_scale(scale),
            from.at_scale(scale),
            step.at_scale(scale),
        );
        let diff = if self.neg == from.neg {
            if cmp_mag(&v, &f) == Ordering::Less {
                sub_mag(&f, &v)
            } else {
                sub_mag(&v, &f)
            }
        } else {
            add_mag(&v, &f)
        };
        rem_is_zero(&diff, &s)
    }
}

fn strip(mut v: Vec<u8>) -> Vec<u8> {
    let zeros = v.iter().take_while(|d| **d == 0).count();
    v.drain(..zeros);
    v
}

fn cmp_mag(a: &[u8], b: &[u8]) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn add_mag(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(a.len().max(b.len()) + 1);
    let (mut i, mut j, mut carry) = (a.len(), b.len(), 0u8);
    while i > 0 || j > 0 || carry > 0 {
        let x = if i > 0 {
            i -= 1;
            a[i]
        } else {
            0
        };
        let y = if j > 0 {
            j -= 1;
            b[j]
        } else {
            0
        };
        let s = x + y + carry;
        out.push(s % 10);
        carry = s / 10;
    }
    out.reverse();
    strip(out)
}

/// `a - b`, where `a >= b`.
fn sub_mag(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(a.len());
    let (mut i, mut j, mut borrow) = (a.len(), b.len(), 0i8);
    while i > 0 {
        i -= 1;
        let y = if j > 0 {
            j -= 1;
            b[j] as i8
        } else {
            0
        };
        let mut d = a[i] as i8 - y - borrow;
        borrow = 0;
        if d < 0 {
            d += 10;
            borrow = 1;
        }
        out.push(d as u8);
    }
    out.reverse();
    strip(out)
}

/// Long division, keeping only the remainder. `d` is not zero.
fn rem_is_zero(n: &[u8], d: &[u8]) -> bool {
    let mut r: Vec<u8> = Vec::new();
    for &digit in n {
        r.push(digit);
        r = strip(r);
        while cmp_mag(&r, d) != Ordering::Less {
            r = sub_mag(&r, d);
        }
    }
    r.is_empty()
}

/// Whether `s` is a calendar day `YYYY-MM-DD`: four digits, a real month and a real day, no time and no zone. Two
/// such strings compare as the days do.
pub(crate) fn is_day(s: &str) -> bool {
    let b = s.as_bytes();
    if !s.is_ascii() || b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let num = |r: std::ops::Range<usize>| -> Option<u32> {
        let part = &s[r]; // `s` is ASCII, so every slice is on a character boundary
        if part.bytes().all(|c| c.is_ascii_digit()) {
            part.parse().ok()
        } else {
            None
        }
    };
    let (Some(y), Some(m), Some(d)) = (num(0..4), num(5..7), num(8..10)) else {
        return false;
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&d)
}

/// Whether `pattern` (`image/png`, `image/*` or `*/*`) allows `media_type`. Case and parameters after `;` do not count.
pub(crate) fn media_type_matches(pattern: &str, media_type: &str) -> bool {
    let essence = |s: &str| {
        s.split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
    };
    let (pattern, media_type) = (essence(pattern), essence(media_type));
    if pattern == "*/*" {
        return true;
    }
    match (pattern.split_once('/'), media_type.split_once('/')) {
        (Some((pt, "*")), Some((mt, _))) => pt == mt,
        (Some(_), Some(_)) => pattern == media_type,
        _ => false,
    }
}

/// A media type pattern: `type/subtype`, `type/*` or `*/*`.
pub(crate) fn is_media_pattern(p: &str) -> bool {
    let token = |t: &str| {
        !t.is_empty()
            && t.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
    };
    match p.split_once('/') {
        Some(("*", "*")) => true,
        Some((t, "*")) => token(t),
        Some((t, s)) => token(t) && token(s),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Decimal {
        Decimal::parse(s).unwrap()
    }

    #[test]
    fn parses_only_the_contract_grammar() {
        for ok in [
            "0",
            "-0",
            "12.5",
            "-3.25",
            "007",
            "123456789012345678901234567890",
        ] {
            assert!(Decimal::parse(ok).is_some(), "{ok}");
        }
        for bad in [
            "",
            "-",
            ".5",
            "5.",
            "1e3",
            "+1",
            "1,5",
            " 1",
            "1 ",
            "--1",
            "1.2.3",
            "1234567890123456789012345678901",
        ] {
            assert!(Decimal::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn compares_exactly() {
        assert_eq!(d("1.10").cmp(&d("1.1")), Ordering::Equal);
        assert_eq!(d("-0").cmp(&d("0")), Ordering::Equal);
        assert_eq!(d("-2").cmp(&d("-1.5")), Ordering::Less);
        assert_eq!(d("0.30000000000000004").cmp(&d("0.3")), Ordering::Greater);
        assert_eq!(d("10").cmp(&d("9.99")), Ordering::Greater);
    }

    #[test]
    fn steps_count_from_min() {
        assert!(!d("47500").is_on_step(&d("20000"), &d("5000")));
        assert!(d("45000").is_on_step(&d("20000"), &d("5000")));
        assert!(d("0.3").is_on_step(&d("0"), &d("0.1")));
        assert!(!d("0.35").is_on_step(&d("0"), &d("0.1")));
        assert!(d("-1").is_on_step(&d("-2.5"), &d("0.5")));
        assert!(d("-3").is_on_step(&d("1"), &d("2")));
        assert!(
            d("100000000000000000000000000000")
                .is_on_step(&d("0"), &d("0.0000000000000000000000000001"))
        );
    }

    #[test]
    fn days_are_real() {
        for ok in ["2026-11-20", "2024-02-29", "2000-02-29", "0001-01-01"] {
            assert!(is_day(ok), "{ok}");
        }
        for bad in [
            "2026-02-30",
            "2025-02-29",
            "1900-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-11-00",
            "26-11-20",
            "2026/11/20",
            "2026-1-20",
            "",
            "20 Nov 2026",
            "2026-11-2a",
            "２０２６-11-20",
        ] {
            assert!(!is_day(bad), "{bad}");
        }
    }

    #[test]
    fn media_types() {
        assert!(media_type_matches("image/*", "image/png"));
        assert!(media_type_matches("text/csv", "Text/CSV; charset=utf-8"));
        assert!(!media_type_matches("image/*", "application/pdf"));
        assert!(media_type_matches("*/*", "application/pdf"));
        assert!(
            is_media_pattern("image/*") && is_media_pattern("text/csv") && is_media_pattern("*/*")
        );
        assert!(
            !is_media_pattern("image") && !is_media_pattern("*/png") && !is_media_pattern("/png")
        );
    }
}
