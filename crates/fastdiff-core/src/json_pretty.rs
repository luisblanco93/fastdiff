//! A lexical JSON re-indenter for the formatted view of a `.json` document.
//!
//! It walks the tokens and changes only whitespace: strings (with their escapes), numbers, and
//! literals are copied exactly as written, key order and duplicate keys are kept. A parse and
//! serialize round trip would sort keys, rewrite numbers and escapes, and drop duplicates.

use crate::{MAX_DIFF_ROWS, MAX_SOURCE_BYTES};

const INDENT: &str = "  ";
/// Deeper documents are refused, since the indentation of every line grows with the depth.
const MAX_DEPTH: usize = 256;
const MAX_OUTPUT_BYTES: usize = 3 * MAX_SOURCE_BYTES;
const BARE_END: &[u8] = b" \t\r\n{}[]:,\"";

#[derive(Clone, Copy, PartialEq)]
enum Container {
    Object,
    Array,
}

#[derive(Clone, Copy, PartialEq)]
enum Next {
    Value,
    ValueOrClose,
    KeyOrClose,
    Key,
    Colon,
    AfterValue,
    Done,
}

/// `text` re-indented with two spaces, one member or element per line, empty containers kept as
/// `{}` and `[]`, and a trailing newline. `None` when `text` is not strict JSON (comments,
/// trailing commas, mismatched brackets, bad strings or tokens, no value or several top-level
/// values), nests deeper than 256 levels, or formats to more than 30 MiB or `MAX_DIFF_ROWS` lines. A leading UTF-8 byte
/// order mark is dropped from the output.
pub fn pretty(text: &str) -> Option<String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    Printer {
        source: text,
        position: 0,
        out: String::with_capacity(text.len() + text.len() / 2),
        stack: Vec::new(),
        next: Next::Value,
        breaks: 0,
    }
    .run()
}

struct Printer<'a> {
    source: &'a str,
    position: usize,
    out: String,
    stack: Vec<Container>,
    next: Next,
    /// Line breaks written so far; the formatted text has one line more.
    breaks: usize,
}

impl Printer<'_> {
    fn run(mut self) -> Option<String> {
        while let Some(byte) = self.skip_whitespace() {
            match byte {
                b'{' => self.open(Container::Object)?,
                b'[' => self.open(Container::Array)?,
                b'}' => self.close(Container::Object)?,
                b']' => self.close(Container::Array)?,
                b':' => self.colon()?,
                b',' => self.comma()?,
                b'"' => self.string()?,
                _ => self.bare()?,
            }
            if self.out.len() > MAX_OUTPUT_BYTES || self.breaks >= MAX_DIFF_ROWS {
                return None;
            }
        }
        if self.next != Next::Done {
            return None;
        }
        self.out.push('\n');
        Some(self.out)
    }

    fn skip_whitespace(&mut self) -> Option<u8> {
        let bytes = self.source.as_bytes();
        while matches!(bytes.get(self.position), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.position += 1;
        }
        bytes.get(self.position).copied()
    }

    fn newline(&mut self, depth: usize) {
        self.out.push('\n');
        self.breaks += 1;
        for _ in 0..depth {
            self.out.push_str(INDENT);
        }
    }

    /// Checks that a value may start here; array elements begin on their own line.
    fn begin_value(&mut self) -> Option<()> {
        if !matches!(self.next, Next::Value | Next::ValueOrClose) {
            return None;
        }
        if self.stack.last() == Some(&Container::Array) {
            self.newline(self.stack.len());
        }
        Some(())
    }

    fn finish_value(&mut self) {
        self.next = if self.stack.is_empty() {
            Next::Done
        } else {
            Next::AfterValue
        };
    }

    fn open(&mut self, kind: Container) -> Option<()> {
        self.begin_value()?;
        if self.stack.len() >= MAX_DEPTH {
            return None;
        }
        self.stack.push(kind);
        let (bracket, next) = match kind {
            Container::Object => ('{', Next::KeyOrClose),
            Container::Array => ('[', Next::ValueOrClose),
        };
        self.out.push(bracket);
        self.next = next;
        self.position += 1;
        Some(())
    }

    fn close(&mut self, kind: Container) -> Option<()> {
        let empty = match (self.next, kind) {
            (Next::AfterValue, _) => false,
            (Next::KeyOrClose, Container::Object) | (Next::ValueOrClose, Container::Array) => true,
            _ => return None,
        };
        if self.stack.last() != Some(&kind) {
            return None;
        }
        self.stack.pop();
        if !empty {
            self.newline(self.stack.len());
        }
        self.out
            .push(if kind == Container::Object { '}' } else { ']' });
        self.position += 1;
        self.finish_value();
        Some(())
    }

    fn colon(&mut self) -> Option<()> {
        if self.next != Next::Colon {
            return None;
        }
        self.out.push_str(": ");
        self.next = Next::Value;
        self.position += 1;
        Some(())
    }

    fn comma(&mut self) -> Option<()> {
        if self.next != Next::AfterValue {
            return None;
        }
        self.out.push(',');
        self.next = match self.stack.last()? {
            Container::Object => Next::Key,
            Container::Array => Next::Value,
        };
        self.position += 1;
        Some(())
    }

    fn string(&mut self) -> Option<()> {
        let end = string_end(self.source.as_bytes(), self.position)?;
        let raw = &self.source[self.position..end];
        if matches!(self.next, Next::Key | Next::KeyOrClose) {
            self.newline(self.stack.len());
            self.out.push_str(raw);
            self.next = Next::Colon;
        } else {
            self.begin_value()?;
            self.out.push_str(raw);
            self.finish_value();
        }
        self.position = end;
        Some(())
    }

    /// A number or one of `true`, `false`, `null`.
    fn bare(&mut self) -> Option<()> {
        let rest = &self.source.as_bytes()[self.position..];
        let length = rest
            .iter()
            .position(|byte| BARE_END.contains(byte))
            .unwrap_or(rest.len());
        let end = self.position + length;
        let raw = &self.source[self.position..end];
        if !is_scalar(raw) {
            return None;
        }
        self.begin_value()?;
        self.out.push_str(raw);
        self.finish_value();
        self.position = end;
        Some(())
    }
}

/// The index after the closing quote of the string that starts at `start`.
fn string_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut index = start + 1;
    loop {
        match *bytes.get(index)? {
            b'"' => return Some(index + 1),
            0..=0x1f => return None,
            b'\\' => match *bytes.get(index + 1)? {
                b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => index += 2,
                b'u' => {
                    let digits = bytes.get(index + 2..index + 6)?;
                    if !digits.iter().all(u8::is_ascii_hexdigit) {
                        return None;
                    }
                    index += 6;
                }
                _ => return None,
            },
            _ => index += 1,
        }
    }
}

fn is_scalar(raw: &str) -> bool {
    matches!(raw, "true" | "false" | "null") || is_number(raw)
}

/// The JSON number grammar: `-? (0 | [1-9][0-9]*) (. [0-9]+)? ([eE] [+-]? [0-9]+)?`.
fn is_number(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    let mut rest = bytes.strip_prefix(b"-").unwrap_or(bytes);
    rest = match rest {
        [b'0', tail @ ..] => tail,
        [b'1'..=b'9', ..] => skip_digits(rest),
        _ => return false,
    };
    if let [b'.', tail @ ..] = rest {
        let digits = skip_digits(tail);
        if digits.len() == tail.len() {
            return false;
        }
        rest = digits;
    }
    if let [b'e' | b'E', tail @ ..] = rest {
        let tail = tail
            .strip_prefix(b"+")
            .or(tail.strip_prefix(b"-"))
            .unwrap_or(tail);
        let digits = skip_digits(tail);
        if digits.len() == tail.len() {
            return false;
        }
        rest = digits;
    }
    rest.is_empty()
}

fn skip_digits(bytes: &[u8]) -> &[u8] {
    let count = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    &bytes[count..]
}

#[cfg(test)]
mod tests {
    use super::pretty;

    #[test]
    fn indents_and_keeps_every_token_as_written() {
        let text = "{\"b\":[1,{\"x\":null},[],{}],\"a\":{\"k\":\"v\"},\"b\":true}";
        let expected = "{\n  \"b\": [\n    1,\n    {\n      \"x\": null\n    },\n    [],\n    {}\n  ],\n  \"a\": {\n    \"k\": \"v\"\n  },\n  \"b\": true\n}\n";
        assert_eq!(pretty(text).as_deref(), Some(expected));
        let exact = r#"["a\"b\\c\u00e9\/","é😀",1e3,1.0,-0.50E+2,12345678901234567890123]"#;
        let lines = pretty(exact).unwrap();
        for token in [
            r#""a\"b\\c\u00e9\/""#,
            "\"é😀\"",
            "1e3",
            "1.0",
            "-0.50E+2",
            "12345678901234567890123",
        ] {
            assert!(lines.contains(&format!("  {token}")), "{token}");
        }
        assert_eq!(pretty("\u{feff} [ ] ").as_deref(), Some("[]\n"));
        assert_eq!(pretty("7").as_deref(), Some("7\n"));
        let backslash = r#"{"a\\":"b\\"}"#;
        let formatted = pretty(backslash).unwrap();
        assert!(formatted.contains(r#""a\\": "b\\""#));
        let elements = |count: usize| format!("[{}]", vec!["1"; count].join(","));
        assert!(pretty(&elements(99_000)).is_some());
        assert_eq!(pretty(&elements(100_001)), None);
    }

    #[test]
    fn rejects_what_is_not_strict_json() {
        for text in [
            "",
            "  \n",
            "// c\n{}",
            "{} // c",
            "/* c */ []",
            "[1,]",
            "{\"a\":1,}",
            "[1",
            "{\"a\":1",
            "[1}",
            "{\"a\":1]",
            "]",
            "\"open",
            "\"line\nbreak\"",
            "\"bad \\x escape\"",
            "\"\\u12G4\"",
            "{} {}",
            "1 2",
            "{\"a\" 1}",
            "{\"a\":}",
            "{1:2}",
            "[1 2]",
            "{'a':1}",
            "[tru]",
            "[NaN]",
            "[+1]",
            "[01]",
            "[1.]",
            "[1e]",
            "[-.5]",
            "[1-2]",
            "[1.2.3]",
            "[--1]",
            "[\"é\" é]",
        ] {
            assert_eq!(pretty(text), None, "{text:?}");
        }
        assert_eq!(pretty(&"[".repeat(300)), None);
    }

    #[test]
    fn formatting_twice_changes_nothing() {
        for text in [
            "{\"a\":[1,2,{\"b\":[]}],\"c\":{}}",
            "[ {\"k\" :\t\"v\" } ,\r\n 2 ]",
            "\"just a string\"",
        ] {
            let once = pretty(text).unwrap();
            assert_eq!(pretty(&once).as_deref(), Some(once.as_str()));
        }
    }
}
