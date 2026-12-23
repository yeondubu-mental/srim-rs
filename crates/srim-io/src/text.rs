//! Latin-1/CP1252 text and the whitespace and line rules of the reference.

use crate::{Error, Result};

pub fn latin1_decode(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

pub fn latin1_encode(text: &str) -> Result<Vec<u8>> {
    text.chars()
        .map(|c| u8::try_from(c as u32).map_err(|_| Error::format(format!("{c:?} is not Latin-1"))))
        .collect()
}

pub fn cp1252_decode(bytes: &[u8]) -> Result<String> {
    const HIGH: [u16; 32] = [
        0x20AC, 0, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0,
        0x017D, 0, 0, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A,
        0x0153, 0, 0x017E, 0x0178,
    ];
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9f => match HIGH[(b - 0x80) as usize] {
                0 => Err(Error::format(format!("byte 0x{b:02x} is undefined in CP1252"))),
                u => Ok(char::from_u32(u as u32).unwrap()),
            },
            _ => Ok(b as char),
        })
        .collect()
}

/// Whitespace as `str.isspace` sees it (adds 0x1c..0x1f to Unicode whitespace).
pub(crate) fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

pub(crate) fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

pub(crate) fn lstrip(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

pub(crate) fn rstrip(s: &str) -> &str {
    s.trim_end_matches(is_space)
}

pub(crate) fn split(s: &str) -> Vec<&str> {
    s.split(is_space).filter(|t| !t.is_empty()).collect()
}

/// CRLF and lone CR become LF.
pub(crate) fn universal_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Lines split at every Unicode line boundary, without terminators.
pub(crate) fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = s;
    while !rest.is_empty() {
        let boundary = |c: char| {
            matches!(c, '\n' | '\r' | '\x0b' | '\x0c' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}')
        };
        let Some(i) = rest.find(boundary) else {
            out.push(rest);
            break;
        };
        out.push(&rest[..i]);
        let width = if rest[i..].starts_with("\r\n") { 2 } else { rest[i..].chars().next().unwrap().len_utf8() };
        rest = &rest[i + width..];
    }
    out
}

/// Byte lines including their CR, LF or CRLF terminators.
pub(crate) fn byte_lines(b: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < b.len() {
        let width = match b[i] {
            b'\r' if b.get(i + 1) == Some(&b'\n') => 2,
            b'\r' | b'\n' => 1,
            _ => 0,
        };
        i += width.max(1);
        if width > 0 {
            out.push(&b[start..i]);
            start = i;
        }
    }
    if start < b.len() {
        out.push(&b[start..]);
    }
    out
}

/// Text file with CRLF line endings, as VB `Print #` writes it.
#[derive(Debug, Clone, Default)]
pub struct CrlfWriter {
    text: String,
}

impl CrlfWriter {
    pub fn new() -> Self {
        Self::default()
    }
    /// `Print #n, text;`
    pub fn print(&mut self, text: &str) -> &mut Self {
        self.text.push_str(text);
        self
    }
    /// `Print #n, text`
    pub fn line(&mut self, text: &str) -> &mut Self {
        self.text.push_str(text);
        self.text.push_str("\r\n");
        self
    }
    /// A line of `count` copies of `c`.
    pub fn rule(&mut self, count: usize, c: char) -> &mut Self {
        self.text.extend(std::iter::repeat_n(c, count));
        self.line("")
    }
    pub fn as_str(&self) -> &str {
        &self.text
    }
    pub fn into_latin1(self) -> Result<Vec<u8>> {
        latin1_encode(&self.text)
    }
}
