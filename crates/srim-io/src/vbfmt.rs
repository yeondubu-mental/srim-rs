//! VB5 number formatting: `CStr`, `Str$`, `Print #` items and `Format$`.
//!
//! `CStr`/`Str$` use 15 significant digits (7 for a Single). `Format$` first
//! converts to 15 digits for fixed-point masks and to 17 when the mask
//! contains an `E`, and only then rounds half-up to the mask's precision.

use crate::{Error, Result, VbNum};

/// Decimal number `digits * 10^exponent`.
#[derive(Clone)]
struct Decimal {
    negative: bool,
    digits: Vec<u8>,
    /// Power of ten of the last digit.
    exponent: i32,
}

impl Decimal {
    fn from_f64(v: f64, significant: usize) -> Self {
        let text = format!("{:.*e}", significant - 1, v.abs());
        let (mantissa, exponent) = text.split_once('e').unwrap();
        Decimal {
            negative: v < 0.0,
            digits: mantissa.bytes().filter(|b| *b != b'.').map(|b| b - b'0').collect(),
            exponent: exponent.parse::<i32>().unwrap() - (significant as i32 - 1),
        }
        .normalized()
    }

    fn from_int(v: i32) -> Self {
        Decimal {
            negative: v < 0,
            digits: v.unsigned_abs().to_string().bytes().map(|b| b - b'0').collect(),
            exponent: 0,
        }
    }

    fn normalized(mut self) -> Self {
        if self.is_zero() {
            self.digits = vec![0];
            self.exponent = 0;
        }
        self
    }

    fn is_zero(&self) -> bool {
        self.digits.iter().all(|d| *d == 0)
    }

    /// Decimal exponent of the leading digit.
    fn adjusted(&self) -> i32 {
        self.exponent + self.digits.len() as i32 - 1
    }

    /// Integer and fraction digits after half-up rounding to `places`,
    /// without leading zeros in the integer part.
    fn fixed(&self, places: usize) -> (String, String) {
        let mut digits = self.digits.clone();
        let drop = -(places as i64) - i64::from(self.exponent);
        if drop > 0 {
            let keep = digits.len() as i64 - drop;
            let up = keep >= 0 && digits[keep as usize] >= 5;
            digits.truncate(keep.max(0) as usize);
            if up {
                let mut i = digits.len();
                loop {
                    if i == 0 {
                        digits.insert(0, 1);
                        break;
                    }
                    i -= 1;
                    if digits[i] < 9 {
                        digits[i] += 1;
                        break;
                    }
                    digits[i] = 0;
                }
            }
        } else {
            digits.extend(std::iter::repeat_n(0, -drop as usize));
        }
        if digits.len() < places {
            digits.splice(0..0, std::iter::repeat_n(0, places - digits.len()));
        }
        let text: String = digits.iter().map(|d| (d + b'0') as char).collect();
        let (integer, fraction) = text.split_at(text.len() - places);
        (integer.trim_start_matches('0').to_owned(), fraction.to_owned())
    }
}

/// `CStr(x)`: no sign blank, a zero before the decimal point.
pub fn vb_cstr(x: impl Into<VbNum>) -> String {
    match x.into() {
        VbNum::Int(v) => v.to_string(),
        VbNum::Single(v) => cstr_digits(v.into(), 7),
        VbNum::Double(v) => cstr_digits(v, 15),
    }
}

/// `CStr` of a binary64 value with an explicit number of significant digits
/// (7 for a value that VB holds as Single, 15 for Double).
pub fn cstr_digits(v: f64, significant: usize) -> String {
    if v == 0.0 {
        return "0".into();
    }
    if !v.is_finite() {
        return if v.is_nan() { "NaN" } else if v < 0.0 { "-Infinity" } else { "Infinity" }.into();
    }
    let d = Decimal::from_f64(v, significant);
    let sign = if d.negative { "-" } else { "" };
    let exponent = d.adjusted();
    let digits: String = d.digits.iter().map(|d| (d + b'0') as char).collect();
    let digits = digits.trim_end_matches('0');
    if exponent >= significant as i32 || exponent < -4 {
        let (first, rest) = digits.split_at(1);
        let point = if rest.is_empty() { "" } else { "." };
        let exponent_sign = if exponent < 0 { '-' } else { '+' };
        return format!("{sign}{first}{point}{rest}E{exponent_sign}{:02}", exponent.abs());
    }
    if exponent < 0 {
        return format!("{sign}0.{}{digits}", "0".repeat((-exponent - 1) as usize));
    }
    let integers = exponent as usize + 1;
    if digits.len() <= integers {
        format!("{sign}{digits}{}", "0".repeat(integers - digits.len()))
    } else {
        format!("{sign}{}.{}", &digits[..integers], &digits[integers..])
    }
}

/// `Str$(x)`: leading blank for non-negative numbers, no zero before the point.
pub fn vb_str(x: impl Into<VbNum>) -> String {
    str_from_cstr(&vb_cstr(x))
}

pub(crate) fn str_from_cstr(s: &str) -> String {
    match s.strip_prefix('-') {
        Some(rest) if rest.starts_with("0.") => format!("-{}", &rest[1..]),
        Some(_) => s.to_owned(),
        None if s.starts_with("0.") => format!(" {}", &s[1..]),
        None => format!(" {s}"),
    }
}

/// Text of a number written by `Print #`: sign column, digits, one blank.
pub fn vb_print_num(x: impl Into<VbNum>) -> String {
    let s = vb_cstr(x);
    if s.starts_with('-') { s + " " } else { format!(" {s} ") }
}

/// `Print #` items separated by commas: each starts at the next 14-column zone.
pub fn print_zones<S: AsRef<str>>(items: &[S]) -> String {
    let mut line = String::new();
    let mut column = 0;
    for (k, item) in items.iter().enumerate() {
        if k > 0 {
            let gap = 14 - column % 14;
            line.push_str(&" ".repeat(gap));
            column += gap;
        }
        line.push_str(item.as_ref());
        column += item.as_ref().chars().count();
    }
    line
}

/// `RSet`: right-align in `width` columns; longer text keeps its left part.
pub fn rset(s: &str, width: usize) -> String {
    let n = s.chars().count();
    if n > width { s.chars().take(width).collect() } else { " ".repeat(width - n) + s }
}

/// `Right$(Space$(width) + s, width)`: longer text keeps its right part.
pub fn right_field(s: &str, width: usize) -> String {
    let n = s.chars().count();
    if n > width { s.chars().skip(n - width).collect() } else { " ".repeat(width - n) + s }
}

/// `LSet`: left-align in `width` columns; longer text is cut at the right.
pub fn lset(s: &str, width: usize) -> String {
    let n = s.chars().count();
    if n > width { s.chars().take(width).collect() } else { s.to_owned() + &" ".repeat(width - n) }
}

enum Part {
    Literal(String),
    Number(String),
}

fn sections(mask: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    for c in mask.chars() {
        quoted ^= c == '"';
        if c == ';' && !quoted {
            out.push(String::new());
        } else {
            out.last_mut().unwrap().push(c);
        }
    }
    out
}

fn parse(section: &str) -> Result<Vec<Part>> {
    let s: Vec<char> = section.chars().collect();
    let mut out: Vec<Part> = Vec::new();
    let mut numeric = false;
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        let exponent = matches!(c, 'E' | 'e') && numeric && matches!(s.get(i + 1), Some('+' | '-'));
        if matches!(c, '0' | '#' | '.') || exponent {
            if !numeric {
                numeric = true;
                out.push(Part::Number(String::new()));
            }
            // Placeholders after the first numeric field join whatever part is last.
            let (Part::Literal(spec) | Part::Number(spec)) = out.last_mut().unwrap();
            spec.push(c);
            i += 1;
            if exponent {
                spec.push(s[i]);
                i += 1;
                while i < s.len() && matches!(s[i], '0' | '#') {
                    spec.push(s[i]);
                    i += 1;
                }
            }
            continue;
        }
        let mut literal = String::new();
        if c == '"' {
            let end = s[i + 1..].iter().position(|c| *c == '"');
            let end = i + 1 + end.ok_or_else(|| Error::format("unterminated literal in format mask"))?;
            literal.extend(&s[i + 1..end]);
            i = end;
        } else if c == '\\' && i + 1 < s.len() {
            i += 1;
            literal.push(s[i]);
        } else {
            literal.push(c);
        }
        match out.last_mut() {
            Some(Part::Literal(text)) => text.push_str(&literal),
            _ => out.push(Part::Literal(literal)),
        }
        i += 1;
    }
    Ok(out)
}

fn assemble(integer: &str, fraction: &str, int_mask: &str, frac_mask: &str, point: bool, out: &mut String) {
    let required = int_mask.matches('0').count();
    out.push_str(&"0".repeat(required.saturating_sub(integer.len())));
    out.push_str(integer);
    if point {
        out.push('.');
        // Trailing '#' positions are optional digits.
        let mut keep = fraction.len();
        for (mask, digit) in frac_mask.bytes().rev().zip(fraction.bytes().rev()) {
            if mask != b'#' || digit != b'0' {
                break;
            }
            keep -= 1;
        }
        out.push_str(&fraction[..keep]);
    }
}

fn format_number(d: &Decimal, spec: &str, out: &mut String) {
    let (mantissa, exponent) = match spec.find(['E', 'e']) {
        Some(i) => (&spec[..i], Some(&spec[i..])),
        None => (spec, None),
    };
    let (int_mask, frac_mask, point) = match mantissa.split_once('.') {
        Some((i, f)) => (i, f, true),
        None => (mantissa, "", false),
    };
    let places = frac_mask.len();
    let Some(exponent) = exponent else {
        let (integer, fraction) = d.fixed(places);
        return assemble(&integer, &fraction, int_mask, frac_mask, point, out);
    };
    let int_digits = int_mask.len();
    let mut e = 0;
    let mut scaled = d.clone();
    if !d.is_zero() {
        e = d.adjusted() - (int_digits as i32 - 1);
        scaled.exponent -= e;
    }
    let (mut integer, mut fraction) = scaled.fixed(places);
    if integer.len() > int_digits {
        e += 1;
        scaled.exponent -= 1;
        (integer, fraction) = scaled.fixed(places);
    }
    assemble(&integer, &fraction, &"0".repeat(int_digits), frac_mask, point, out);
    out.push_str(&exponent[..1]);
    if e < 0 {
        out.push('-');
    } else if exponent[1..].starts_with('+') {
        out.push('+');
    }
    out.push_str(&format!("{:0width$}", e.abs(), width = exponent.len() - 2));
}

/// `Format$(x, mask)` for masks built from `0 # . E+ E-`, literals, `%` and
/// `positive;negative;zero` sections.
///
/// Errors on a non-finite number or an unterminated `"` in the mask.
pub fn vb_format(x: impl Into<VbNum>, mask: &str) -> Result<String> {
    let x = x.into();
    let d = match x {
        VbNum::Int(v) => Decimal::from_int(v),
        _ => {
            let v = x.as_f64();
            if !v.is_finite() {
                return Err(Error::format("Format$ of a non-finite number"));
            }
            Decimal::from_f64(v, if mask.contains(['E', 'e']) { 17 } else { 15 })
        }
    };
    let all = sections(mask);
    let pick = |k: usize| all.get(k).filter(|s| !s.is_empty());
    let mut explicit_sign = false;
    let mut section = &all[0];
    if d.negative {
        if let Some(s) = pick(1) {
            section = s;
            explicit_sign = true;
        }
    }
    if d.is_zero() {
        section = pick(2).unwrap_or(section);
    }
    let parts = parse(section)?;
    let mut magnitude = d.clone();
    if !d.is_zero() && parts.iter().any(|p| matches!(p, Part::Literal(t) if t.contains('%'))) {
        magnitude.exponent += 2;
    }
    let mut out = String::new();
    if d.negative && !explicit_sign {
        out.push('-');
    }
    for part in &parts {
        match part {
            Part::Literal(text) => out.push_str(text),
            Part::Number(spec) => format_number(&magnitude, spec, &mut out),
        }
    }
    Ok(out)
}

/// `Format$` of an optional Variant: Empty/Null text is the empty string.
pub fn vb_format_opt(x: Option<VbNum>, mask: &str) -> Result<String> {
    x.map_or(Ok(String::new()), |v| vb_format(v, mask))
}
