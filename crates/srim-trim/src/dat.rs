//! TRIM.DAT rows as VB5 `Input #` delivers them, and TRIM's row checks.

use crate::error::{Result, TrimError, BAD_FILE, END_OF_FILE, INVALID_NULL, TYPE_MISMATCH};
use crate::num::Num;
use srim_io::text::latin1_decode;
use srim_io::trimin::{native_event_header_lines, ole_date, radix};

/// One field of a row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Field {
    /// `#NULL#`
    Null,
    Num(Num),
    /// A quoted energy or depth: a String that compares above every number.
    Quoted(f64),
    /// Text in a direction cosine; error 13 only where the number is needed.
    Text,
}

impl Field {
    /// Numeric value; Null and text have none.
    pub fn num(self) -> Option<Num> {
        match self {
            Field::Num(v) => Some(v),
            Field::Quoted(v) => Some(Num::R8(v)),
            Field::Null | Field::Text => None,
        }
    }

    pub fn is_quoted(self) -> bool {
        matches!(self, Field::Quoted(_))
    }

    fn value(self) -> f64 {
        self.num().map_or(f64::NAN, Num::v)
    }
}

/// Z, energy (eV), x, y, z (Angstrom), cos x, cos y, cos z.
pub type Row = [Field; 8];

fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// The lines of a TRIM.DAT file; fewer than ten end in error 62.
pub fn lines(bytes: &[u8]) -> Result<Vec<String>> {
    let text = latin1_decode(bytes).replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    if lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    if lines.len() < 10 { Err(END_OF_FILE) } else { Ok(lines) }
}

/// The eighth line, which TRIM keeps as the run title.
pub fn title(bytes: &[u8]) -> String {
    latin1_decode(bytes).split('\n').nth(7).unwrap_or("").trim_end_matches('\r').to_owned()
}

struct Cursor {
    text: Vec<char>,
    at: usize,
}

impl Cursor {
    fn skip(&mut self, set: &[char]) {
        while self.text.get(self.at).is_some_and(|c| set.contains(c)) {
            self.at += 1;
        }
    }

    fn skip_delimiter(&mut self) {
        self.skip(&[' ', '\t']);
        if matches!(self.text.get(self.at), Some(',' | '\n')) {
            self.at += 1;
        }
    }

    fn until(&self, stop: &[char]) -> usize {
        let rest = &self.text[self.at..];
        rest.iter().position(|c| stop.contains(c)).unwrap_or(rest.len())
    }

    fn take(&mut self, count: usize) -> String {
        let out = self.text[self.at..self.at + count].iter().collect();
        self.at += count;
        self.skip_delimiter();
        out
    }
}

/// Rows after the ten header lines, and the error that ended reading.
///
/// TRIM still runs the complete rows before the error. `skip` rows are passed
/// by line (resumed runs); `ions` is set for modes that ignore column Z.
pub fn rows(lines: &[String], skip: usize, ions: bool) -> (Vec<Row>, Option<TrimError>) {
    let mut rows = Vec::new();
    let error = match native_event_header_lines(lines) {
        Some(12) => Some(END_OF_FILE),
        Some(_) => Some(TYPE_MISMATCH),
        None if lines.len() < 10 + skip => Some(END_OF_FILE),
        None => {
            let mut cursor = Cursor { text: lines[10 + skip..].join("\n").chars().collect(), at: 0 };
            loop {
                match row(&mut cursor, ions) {
                    Ok(Some(row)) => rows.push(row),
                    Ok(None) => break None,
                    Err(e) => break Some(e),
                }
            }
        }
    };
    (rows, error)
}

fn row(c: &mut Cursor, ions: bool) -> Result<Option<Row>> {
    let line: Vec<char> = loop {
        if c.at >= c.text.len() {
            return Ok(None);
        }
        let end = c.until(&['\n']);
        let line = &c.text[c.at..c.at + end];
        if !line.iter().all(|c| is_space(*c)) {
            break line.to_vec();
        }
        c.at = (c.at + end + 1).min(c.text.len());
    };
    if c.text.len() - c.at < 6 {
        return Err(END_OF_FILE);
    }
    if line.starts_with(&['B', ' ']) {
        // BACKSCAT separates the minus sign of the depth from its digits.
        let tail: String = line.iter().skip(6).map(|c| if *c == ',' { ' ' } else { *c }).collect();
        let tokens: Vec<&str> = tail.split(is_space).filter(|t| !t.is_empty()).collect();
        let digit = |t: &str| t.starts_with(|c: char| c.is_ascii_digit() || "²³¹".contains(c));
        if tokens.len() == 9 && tokens[2] == "-" && digit(tokens[3]) {
            return Err(END_OF_FILE);
        }
    }
    c.at += 6; // ion label, Input$(6)
    let mut row = [Field::Null; 8];
    for (k, cell) in row.iter_mut().enumerate() {
        c.skip(&[' ', '\t', '\n']);
        let start = c.at;
        let first = *c.text.get(start).ok_or(END_OF_FILE)?;
        let (quoted, date) = (first == '"', first == '#');
        let token = if quoted {
            c.at += 1;
            let end = c.until(&['"']);
            if c.at + end >= c.text.len() {
                return Err(END_OF_FILE);
            }
            let token = c.text[c.at..c.at + end].iter().collect();
            c.at += end + 1;
            c.skip_delimiter();
            token
        } else if date {
            // A token that is not a number runs to the comma or line end, blanks included.
            let end = c.until(&[',', '\n']);
            c.take(end).trim_end_matches([' ', '\t']).to_owned()
        } else {
            let end = c.until(&[' ', '\t', '\n', ',']);
            c.take(end)
        };
        if k == 0 && ions {
            *cell = Field::Num(Num::R8(0.0));
            continue;
        }
        let number = match number(&token, quoted) {
            Ok(v) => v,
            Err(e) if ions || k < 5 => return Err(e),
            Err(_) => {
                // Recoil rows convert the cosines only where they are needed.
                if !quoted && !date {
                    c.at = start;
                    let end = c.until(&[',', '\n']);
                    c.take(end);
                }
                *cell = Field::Text;
                continue;
            }
        };
        *cell = match number {
            None => Field::Null,
            Some(v) if quoted && (k == 1 || k == 2) => Field::Quoted(v),
            // Recoil rows use the Variants directly, so whole numbers stay Integers.
            Some(v) if !ions && !quoted && v.trunc() == v && v.abs() <= 2147483648.0 && v < 2147483648.0 && plain(&token) => {
                Field::Num(Num::Int(v as i64))
            }
            Some(v) => Field::Num(Num::R8(v)),
        };
    }
    Ok(Some(row))
}

/// Decimal text without an exponent, a radix literal or a Boolean.
fn plain(token: &str) -> bool {
    let body = token.strip_prefix(['+', '-']).unwrap_or(token);
    body.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        || body.starts_with('&')
        || token.eq_ignore_ascii_case("#true#")
        || token.eq_ignore_ascii_case("#false#")
}

/// Length of `[+-]?(d+(.d*)?|.d+)([eE][+-]?d+)?` at the start of `b`.
fn number_prefix(b: &[u8]) -> usize {
    let digits = |mut i: usize| {
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i
    };
    let start = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let mut end = digits(start);
    if end > start {
        if b.get(end) == Some(&b'.') {
            end = digits(end + 1);
        }
    } else if b.get(end) == Some(&b'.') && digits(end + 1) > end + 1 {
        end = digits(end + 1);
    } else {
        return 0;
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let from = end + 1 + usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
        if digits(from) > from {
            end = digits(from);
        }
    }
    end
}

/// Numeric, date, Boolean, Null and radix forms seen through `Input #`.
fn number(token: &str, quoted: bool) -> Result<Option<f64>> {
    let mut token = token.trim_matches(is_space);
    if !quoted {
        let upper = token.to_ascii_uppercase();
        match upper.as_str() {
            "#NULL#" => return Ok(None),
            "" | "#FALSE#" => return Ok(Some(0.0)),
            "#TRUE#" => return Ok(Some(-1.0)),
            _ => {}
        }
        let date = upper.strip_prefix('#').and_then(|t| t.strip_suffix('#')).and_then(ole_date);
        if let Some(v) = date.or_else(|| radix(&upper)) {
            return Ok(Some(v));
        }
        // The leading number counts and the rest is dropped: 1D3 is 1, 24JUNK is 24.
        let end = number_prefix(token.as_bytes());
        if end > 0 && !matches!(token.as_bytes().get(end), Some(b'e' | b'E')) {
            token = &token[..end];
        }
    }
    if number_prefix(token.as_bytes()) != token.len() || token.is_empty() {
        return Err(TYPE_MISMATCH);
    }
    token.parse().ok().filter(|v: &f64| v.is_finite()).map(Some).ok_or(TYPE_MISMATCH)
}

/// The rows a run uses.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    pub rows: Vec<Row>,
    /// Line number of every kept row, from 1.
    pub sources: Vec<i32>,
    /// Rows TRIM rejected with a message box.
    pub omitted: Vec<i32>,
    /// The last row of `rows` was rejected and runs all the same.
    pub rejected_last: bool,
    pub error: Option<TrimError>,
}

/// Ion rows (modes 4, 5 and 8), 0x449c10: a depth below the target or an energy
/// above E0 omits the row. After an omitted row TRIM goes back to its `EOF` test;
/// at the end of the file it leaves with that row in memory and runs it.
pub fn select_ions(rows: Vec<Row>, error: Option<TrimError>, skip: i32, total: f64, e0: f64) -> Selection {
    let last = skip + rows.len() as i32;
    let mut out = Selection { error, ..Selection::default() };
    for (k, row) in rows.into_iter().enumerate() {
        let n = skip + k as i32 + 1;
        let quoted = row[1].is_quoted() || row[2].is_quoted();
        if quoted || row[2].value() > total || row[1].value() > e0 {
            out.omitted.push(n);
            out.rejected_last = n == last && out.error.is_none();
            if !out.rejected_last {
                continue;
            }
        }
        out.sources.push(n);
        out.rows.push(row);
    }
    out
}

/// Recoil rows (modes 6 and 7), `FUN_00449330`: an illegal row makes the reader
/// call itself for the next one. The frame that meets the end of the file
/// closes it, and `EOF` in an outer frame is then error 52.
pub fn select_recoils(rows: Vec<Row>, error: Option<TrimError>, skip: i32, total: f64, e0: f64, z: &[i32]) -> Selection {
    let mut out = Selection { error, ..Selection::default() };
    let (count, mut frames) = (rows.len(), 0);
    for (k, row) in rows.into_iter().enumerate() {
        let n = skip + k as i32 + 1;
        let last = k + 1 == count && out.error.is_none();
        // As for ions, a String lies above every limit.
        let outside = |f: Field, limit: f64| f.is_quoted() || f.value() < 0.0 || f.value() > limit;
        let known = row[0].num().is_some_and(|v| z.iter().any(|z| f64::from(*z) == v.v()));
        let rejected = !known || outside(row[1], e0) || outside(row[2], total);
        if rejected {
            out.omitted.push(n);
            frames += 1;
            if !last {
                continue;
            }
        }
        if last && frames > i32::from(rejected) {
            out.error = Some(match row[5] {
                Field::Null => INVALID_NULL,
                Field::Text => TYPE_MISMATCH,
                _ => BAD_FILE,
            });
            break;
        }
        frames = 0;
        out.sources.push(n);
        out.rows.push(row);
    }
    out
}
