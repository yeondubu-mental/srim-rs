//! Emulation of VB `Line Input #` and `Input #`.

use crate::num::{parse_vb_number, VbNum};
use crate::text::{latin1_decode, strip, universal_newlines};
use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct VbReader {
    text: Vec<char>,
    pos: usize,
}

impl VbReader {
    /// CRLF, CR and LF all end a line.
    pub fn new(text: &str) -> Self {
        VbReader { text: universal_newlines(text).chars().collect(), pos: 0 }
    }

    pub fn from_latin1(bytes: &[u8]) -> Self {
        Self::new(&latin1_decode(bytes))
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn at_end(&self) -> bool {
        self.pos >= self.text.len()
    }

    pub(crate) fn rest(&self) -> &[char] {
        &self.text[self.pos.min(self.text.len())..]
    }

    pub(crate) fn advance(&mut self, count: usize) {
        self.pos += count;
    }

    pub(crate) fn peek(&self) -> Option<char> {
        self.text.get(self.pos).copied()
    }

    /// `Line Input #`: the rest of the current line.
    pub fn line(&mut self) -> String {
        let rest = self.rest();
        let end = rest.iter().position(|c| *c == '\n');
        let line = rest[..end.unwrap_or(rest.len())].iter().collect();
        self.pos = end.map_or(self.text.len(), |i| self.pos + i + 1);
        line
    }

    pub(crate) fn skip_delimiter(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.pos += 1;
        }
        if matches!(self.peek(), Some(',' | '\n')) {
            self.pos += 1;
        }
    }

    pub(crate) fn skip_blank(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n')) {
            self.pos += 1;
        }
    }

    fn item(&mut self, string: bool) -> Result<String> {
        self.skip_blank();
        if self.peek() == Some('"') {
            let body = &self.text[self.pos + 1..];
            let end = body.iter().position(|c| *c == '"').ok_or_else(|| Error::format("unterminated quoted token"))?;
            let token = body[..end].iter().collect();
            self.pos += end + 2;
            self.skip_delimiter();
            return Ok(token);
        }
        let rest = self.rest();
        let stop = |c: &char| matches!(c, ',' | '\n') || (!string && matches!(c, ' ' | '\t'));
        let end = rest.iter().position(stop).unwrap_or(rest.len());
        let token: String = rest[..end].iter().collect();
        self.pos += end;
        self.skip_delimiter();
        Ok(if string { strip(&token).to_owned() } else { token })
    }

    /// `Input #` into a numeric or Variant variable; blanks also end the token.
    pub fn token(&mut self) -> Result<String> {
        self.item(false)
    }

    /// `Input #` into a String variable; only a comma or line end stops it.
    pub fn string(&mut self) -> Result<String> {
        self.item(true)
    }

    pub fn num(&mut self) -> Result<VbNum> {
        parse_vb_number(&self.token()?)
    }

    pub(crate) fn int(&mut self) -> Result<i32> {
        self.num()?.trunc_i32()
    }
}
