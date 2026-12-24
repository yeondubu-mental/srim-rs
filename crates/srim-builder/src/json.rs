//! A strict JSON reader for choice files. Numbers keep their text, because
//! `3` and `3.0` are different kinds of number in a choice.

use crate::error::{invalid, BuildError, Result};

/// No choice nests deeper than 5; the limit keeps hostile input off the stack.
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// The number as written.
    Number(String),
    String(String),
    Array(Vec<Json>),
    /// Members in file order.
    Object(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(text: &str) -> Result<Json> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut p = Parser { text, at: 0 };
        let value = p.value(0)?;
        p.blanks();
        if p.at < text.len() {
            return Err(p.error("unexpected text after the value"));
        }
        Ok(value)
    }

    /// Member `key`; the last one if the key repeats.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(members) => members.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub(crate) fn require(&self, key: &str) -> Result<&Json> {
        self.get(key).ok_or_else(|| invalid(format!("missing required field: {key}")))
    }

    /// Member `key`, with `null` counting as absent.
    pub(crate) fn non_null(&self, key: &str) -> Option<&Json> {
        self.get(key).filter(|v| **v != Json::Null)
    }

    pub(crate) fn members(&self, name: &str) -> Result<&[(String, Json)]> {
        match self {
            Json::Object(members) => Ok(members),
            _ => Err(invalid(format!("{name} must be an object"))),
        }
    }

    /// Reject members outside `allowed`.
    pub(crate) fn only(&self, name: &str, allowed: &[&str]) -> Result<()> {
        match self.members(name)?.iter().find(|(k, _)| !allowed.contains(&k.as_str())) {
            Some((k, _)) => Err(invalid(format!("unsupported {name} field: {k}"))),
            None => Ok(()),
        }
    }

    pub(crate) fn array(&self, name: &str) -> Result<&[Json]> {
        match self {
            Json::Array(items) => Ok(items),
            _ => Err(invalid(format!("{name} must be an array"))),
        }
    }

    pub(crate) fn text(&self, name: &str) -> Result<&str> {
        match self {
            Json::String(s) => Ok(s),
            _ => Err(invalid(format!("{name} must be a string"))),
        }
    }

    pub(crate) fn number(&self, name: &str) -> Result<f64> {
        let Json::Number(text) = self else {
            return Err(invalid(format!("{name} must be a JSON number")));
        };
        match text.parse::<f64>() {
            Ok(v) if v.is_finite() => Ok(v),
            _ => Err(invalid(format!("{name} must be finite"))),
        }
    }

    pub(crate) fn numbers(&self, name: &str) -> Result<Vec<f64>> {
        self.array(name)?.iter().map(|v| v.number(name)).collect()
    }

    /// An integer literal: no fraction, no exponent.
    pub(crate) fn integer<T: TryFrom<i64>>(&self, name: &str) -> Result<T> {
        let value = match self {
            Json::Number(text) => text.parse::<i64>().ok().and_then(|v| T::try_from(v).ok()),
            _ => None,
        };
        value.ok_or_else(|| invalid(format!("{name} must be an integer in range")))
    }

    /// A number without a fraction, written as `3` or `3.0`.
    pub(crate) fn whole<T: TryFrom<i64>>(&self, name: &str) -> Result<T> {
        let v = self.number(name)?;
        let whole = v == v.trunc() && v.abs() <= 9007199254740992.0;
        let value = if whole { T::try_from(v as i64).ok() } else { None };
        value.ok_or_else(|| invalid(format!("{name} must be an integer in range")))
    }
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl Parser<'_> {
    fn error(&self, message: &str) -> BuildError {
        let before = &self.text[..self.at];
        BuildError::Json {
            line: before.matches('\n').count() + 1,
            column: before.chars().rev().take_while(|c| *c != '\n').count() + 1,
            message: message.into(),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn blanks(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, b: u8) -> bool {
        let found = self.peek() == Some(b);
        self.at += usize::from(found);
        found
    }

    fn value(&mut self, depth: usize) -> Result<Json> {
        self.blanks();
        if depth > MAX_DEPTH {
            return Err(self.error("nested too deeply"));
        }
        match self.peek() {
            Some(b'{') => {
                let mut members = Vec::new();
                self.list(b'}', |p| {
                    p.blanks();
                    if p.peek() != Some(b'"') {
                        return Err(p.error("expected a member name in double quotes"));
                    }
                    let key = p.string()?;
                    p.blanks();
                    if !p.eat(b':') {
                        return Err(p.error("expected ':'"));
                    }
                    members.push((key, p.value(depth + 1)?));
                    Ok(())
                })?;
                Ok(Json::Object(members))
            }
            Some(b'[') => {
                let mut items = Vec::new();
                self.list(b']', |p| {
                    items.push(p.value(depth + 1)?);
                    Ok(())
                })?;
                Ok(Json::Array(items))
            }
            Some(b'"') => Ok(Json::String(self.string()?)),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => {
                for (word, value) in [("null", Json::Null), ("true", Json::Bool(true)), ("false", Json::Bool(false))] {
                    if self.text[self.at..].starts_with(word) {
                        self.at += word.len();
                        return Ok(value);
                    }
                }
                Err(self.error("expected a value"))
            }
        }
    }

    /// Comma-separated items up to `close`, starting on the opening bracket.
    fn list(&mut self, close: u8, mut item: impl FnMut(&mut Self) -> Result<()>) -> Result<()> {
        self.at += 1;
        self.blanks();
        if self.eat(close) {
            return Ok(());
        }
        loop {
            item(self)?;
            self.blanks();
            if self.eat(close) {
                return Ok(());
            }
            if !self.eat(b',') {
                return Err(self.error(&format!("expected ',' or '{}'", close as char)));
            }
        }
    }

    fn digits(&mut self) -> Result<()> {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        if self.at == start { Err(self.error("expected a digit")) } else { Ok(()) }
    }

    fn number(&mut self) -> Result<Json> {
        let start = self.at;
        self.eat(b'-');
        if !self.eat(b'0') {
            self.digits()?;
        }
        if self.eat(b'.') {
            self.digits()?;
        }
        if self.eat(b'e') || self.eat(b'E') {
            let _ = self.eat(b'+') || self.eat(b'-');
            self.digits()?;
        }
        Ok(Json::Number(self.text[start..self.at].into()))
    }

    fn string(&mut self) -> Result<String> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let Some(c) = self.text[self.at..].chars().next() else {
                return Err(self.error("unterminated string"));
            };
            if c < ' ' {
                return Err(self.error("control character in a string"));
            }
            self.at += c.len_utf8();
            match c {
                '"' => return Ok(out),
                '\\' => out.push(self.escape()?),
                c => out.push(c),
            }
        }
    }

    fn escape(&mut self) -> Result<char> {
        let c = match self.peek() {
            Some(b'b') => '\u{8}',
            Some(b'f') => '\u{c}',
            Some(b'n') => '\n',
            Some(b'r') => '\r',
            Some(b't') => '\t',
            Some(b @ (b'"' | b'\\' | b'/')) => b as char,
            Some(b'u') => {
                self.at += 1;
                let mut units = vec![self.hex4()?];
                if (0xd800..0xdc00).contains(&units[0]) && self.text[self.at..].starts_with("\\u") {
                    self.at += 2;
                    units.push(self.hex4()?);
                }
                return match String::from_utf16(&units) {
                    Ok(s) => Ok(s.chars().next().unwrap()),
                    Err(_) => Err(self.error("unpaired surrogate escape")),
                };
            }
            _ => return Err(self.error("unknown escape")),
        };
        self.at += 1;
        Ok(c)
    }

    fn hex4(&mut self) -> Result<u16> {
        let digits = self.text.get(self.at..self.at + 4).filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit()));
        let Some(digits) = digits else {
            return Err(self.error("expected four hexadecimal digits"));
        };
        self.at += 4;
        Ok(u16::from_str_radix(digits, 16).unwrap())
    }
}
