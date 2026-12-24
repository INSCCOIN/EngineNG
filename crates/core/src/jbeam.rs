//! Tolerant JBeam parser. JBeam is JSON with comments, optional commas and
//! a number of sloppy habits that the game accepts, so we accept them too.
use serde_json::{Map, Number, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    pub line: usize,
    pub msg: String,
}
impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.msg)
    }
}
impl std::error::Error for ParseError {}

const MAX_DEPTH: usize = 128;

struct P<'a> {
    s: &'a [u8],
    i: usize,
}

pub fn parse(src: &str) -> Result<Value, ParseError> {
    let mut p = P { s: src.trim_start_matches('\u{feff}').as_bytes(), i: 0 };
    p.ws();
    // Modders disable files by commenting out all of them.
    if p.peek().is_none() {
        return Ok(Value::Object(Map::new()));
    }
    // Anything after the closing brace is ignored, as stray braces are common.
    p.value(0)
}

/// Decode file bytes; older mods are sometimes Latin-1 rather than UTF-8.
pub fn decode(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

impl P<'_> {
    fn err<T>(&self, msg: impl Into<String>) -> Result<T, ParseError> {
        let end = self.i.min(self.s.len());
        let line = 1 + self.s[..end].iter().filter(|&&b| b == b'\n').count();
        Err(ParseError { line, msg: msg.into() })
    }
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    /// Skip whitespace, commas and comments.
    fn ws(&mut self) {
        while let Some(c) = self.peek() {
            match c {
                b' ' | b'\t' | b'\r' | b'\n' | b',' => self.i += 1,
                b'/' if self.s.get(self.i + 1) == Some(&b'/') => {
                    while self.peek().is_some_and(|c| c != b'\n') {
                        self.i += 1;
                    }
                }
                b'/' if self.s.get(self.i + 1) == Some(&b'*') => {
                    self.i += 2;
                    while self.i < self.s.len() && !self.s[self.i..].starts_with(b"*/") {
                        self.i += 1;
                    }
                    self.i = (self.i + 2).min(self.s.len());
                }
                // Non-breaking space in UTF-8, seen in hand-edited files.
                0xC2 if self.s.get(self.i + 1) == Some(&0xA0) => self.i += 2,
                _ => break,
            }
        }
    }
    fn value(&mut self, depth: usize) -> Result<Value, ParseError> {
        if depth > MAX_DEPTH {
            return self.err("nesting too deep");
        }
        match self.peek() {
            None => self.err("unexpected end of file"),
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => Ok(Value::String(self.string()?)),
            Some(c) if c == b'-' || c == b'+' || c == b'.' || c.is_ascii_digit() => self.number(),
            Some(c) if c.is_ascii_alphabetic() => self.word(),
            Some(c) => self.err(format!("unexpected character '{}'", c as char)),
        }
    }
    fn object(&mut self, depth: usize) -> Result<Value, ParseError> {
        self.i += 1;
        let mut m = Map::new();
        loop {
            self.ws();
            match self.peek() {
                None => return self.err("unclosed '{'"),
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Value::Object(m));
                }
                Some(b'"') => {
                    let k = self.string()?;
                    self.ws();
                    if self.peek() != Some(b':') {
                        return self.err(format!("expected ':' after \"{k}\""));
                    }
                    self.i += 1;
                    self.ws();
                    let v = self.value(depth + 1)?;
                    m.insert(k, v);
                }
                Some(c) => return self.err(format!("expected a key, found '{}'", c as char)),
            }
        }
    }
    fn array(&mut self, depth: usize) -> Result<Value, ParseError> {
        self.i += 1;
        let mut a = Vec::new();
        loop {
            self.ws();
            match self.peek() {
                None => return self.err("unclosed '['"),
                Some(b']') => {
                    self.i += 1;
                    return Ok(Value::Array(a));
                }
                _ => a.push(self.value(depth + 1)?),
            }
        }
    }
    fn string(&mut self) -> Result<String, ParseError> {
        self.i += 1;
        let mut out = Vec::new();
        while let Some(c) = self.peek() {
            self.i += 1;
            match c {
                b'"' => return Ok(String::from_utf8_lossy(&out).into_owned()),
                b'\\' => {
                    let Some(e) = self.peek() else { break };
                    self.i += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'"' | b'\\' | b'/' => out.push(e),
                        other => out.extend([b'\\', other]),
                    }
                }
                _ => out.push(c),
            }
        }
        self.err("unterminated string")
    }
    fn number(&mut self) -> Result<Value, ParseError> {
        let start = self.i;
        self.i += 1;
        while let Some(c) = self.peek() {
            let exp_sign = (c == b'-' || c == b'+') && matches!(self.s[self.i - 1], b'e' | b'E');
            if c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E') || exp_sign {
                self.i += 1;
            } else {
                break;
            }
        }
        let t = std::str::from_utf8(&self.s[start..self.i]).unwrap().trim_start_matches('+');
        if let Ok(i) = t.parse::<i64>() {
            return Ok(Value::Number(i.into()));
        }
        match t.parse::<f64>().ok().and_then(Number::from_f64) {
            Some(n) => Ok(Value::Number(n)),
            None => self.err(format!("bad number '{t}'")),
        }
    }
    fn word(&mut self) -> Result<Value, ParseError> {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_') {
            self.i += 1;
        }
        match &self.s[start..self.i] {
            b"true" => Ok(Value::Bool(true)),
            b"false" => Ok(Value::Bool(false)),
            b"null" | b"nil" => Ok(Value::Null),
            w => {
                let w = String::from_utf8_lossy(w).into_owned();
                self.err(format!("unexpected word '{w}'"))
            }
        }
    }
}

/// Compact-but-readable JBeam: leaf arrays and objects stay on one line.
pub fn to_string(v: &Value) -> String {
    let mut s = String::new();
    emit(v, 0, &mut s);
    s.push('\n');
    s
}

fn is_flat(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().all(|x| !x.is_array() && is_flat(x)),
        Value::Object(o) => o.len() <= 12 && o.values().all(|x| !x.is_array() && !x.is_object()),
        _ => true,
    }
}

fn emit(v: &Value, ind: usize, out: &mut String) {
    if is_flat(v) {
        out.push_str(&serde_json::to_string(v).unwrap());
        return;
    }
    let pad = "    ".repeat(ind + 1);
    let (open, close, n) = match v {
        Value::Array(a) => ('[', ']', a.len()),
        Value::Object(o) => ('{', '}', o.len()),
        _ => unreachable!(),
    };
    out.push(open);
    out.push('\n');
    let mut item = |k: Option<&String>, x: &Value, i: usize| {
        out.push_str(&pad);
        if let Some(k) = k {
            out.push_str(&serde_json::to_string(k).unwrap());
            out.push_str(": ");
        }
        emit(x, ind + 1, out);
        out.push_str(if i + 1 < n { ",\n" } else { "\n" });
    };
    match v {
        Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| item(None, x, i)),
        Value::Object(o) => o.iter().enumerate().for_each(|(i, (k, x))| item(Some(k), x, i)),
        _ => {}
    }
    out.push_str(&"    ".repeat(ind));
    out.push(close);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sloppy_syntax() {
        let v = parse("{ // c\n \"a\":[1 2,,-.5 1e3{\"b\":true}] /* x */ \"c\" : +4.0 }}").unwrap();
        assert_eq!(v, json!({"a":[1,2,-0.5,1000.0,{"b":true}],"c":4.0}));
    }
    #[test]
    fn keeps_key_order_and_round_trips() {
        let v = parse(r#"{"z":1,"a":{"x":[["r","t"],[0,0],{"g":""}]},"m":"\\path"}"#).unwrap();
        assert_eq!(v.as_object().unwrap().keys().collect::<Vec<_>>(), ["z", "a", "m"]);
        assert_eq!(parse(&to_string(&v)).unwrap(), v);
    }
    #[test]
    fn errors_have_lines() {
        assert_eq!(parse("{\n\"a\":\n?}").unwrap_err().line, 3);
        assert_eq!(parse("/* {\"a\":1}").unwrap(), json!({}));
        assert!(parse("[[[").is_err());
        assert!(parse(&"[".repeat(5000)).is_err());
    }
}
