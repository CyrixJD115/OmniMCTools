//! SNBT rendering (the stringified-NBT syntax used by vanilla commands and
//! data packs) and parsing for the editor and plugins.

use crate::Tag;

/// Render in one line (clipboard-friendly).
pub fn to_snbt(tag: &Tag) -> String {
    let mut s = String::new();
    render(tag, &mut s, None, 0);
    s
}

/// Render with newlines and two-space indentation.
pub fn to_snbt_pretty(tag: &Tag) -> String {
    let mut s = String::new();
    render(tag, &mut s, Some(2), 0);
    s
}

fn render(tag: &Tag, out: &mut String, indent: Option<usize>, depth: usize) {
    match tag {
        Tag::Byte(v) => out.push_str(&format!("{v}b")),
        Tag::Short(v) => out.push_str(&format!("{v}s")),
        Tag::Int(v) => out.push_str(&format!("{v}")),
        Tag::Long(v) => out.push_str(&format!("{v}L")),
        Tag::Float(v) => {
            out.push_str(&float_snbt(*v as f64, "f", v.fract() == 0.0));
        }
        Tag::Double(v) => out.push_str(&float_snbt(*v, "d", v.fract() == 0.0)),
        Tag::ByteArray(v) => render_array(out, "B", v.iter().map(|b| b.to_string()), v.len(), indent, depth),
        Tag::String(v) => push_quoted(out, v),
        Tag::List(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            // In pretty mode, only break lists whose elements are themselves
            // containers; scalar lists stay inline (vanilla style).
            let break_lines = indent.is_some()
                && items.iter().any(|t| matches!(t, Tag::Compound(_) | Tag::List(_)));
            render_seq(out, items.iter(), items.len(), break_lines.then_some(indent.unwrap_or(2)), depth, |item, o, ind, d| {
                render(item, o, ind, d)
            });
        }
        Tag::Compound(entries) => {
            if entries.is_empty() {
                out.push_str("{}");
                return;
            }
            let (open, sep, close) = match indent {
                Some(_) => ("{\n", ",\n", "}"),
                None => ("{", ", ", "}"),
            };
            out.push_str(open);
            for (i, (name, child)) in entries.iter().enumerate() {
                if let Some(w) = indent {
                    push_indent(out, w, depth + 1);
                }
                push_key(out, name);
                out.push(':');
                if indent.is_some() {
                    out.push(' ');
                }
                render(child, out, indent, depth + 1);
                if i + 1 < entries.len() {
                    out.push_str(sep);
                } else if indent.is_some() {
                    out.push('\n');
                }
            }
            if let Some(w) = indent {
                push_indent(out, w, depth);
            }
            out.push_str(close);
        }
        Tag::IntArray(v) => render_array(out, "I", v.iter().map(|i| i.to_string()), v.len(), indent, depth),
        Tag::LongArray(v) => render_array(out, "L", v.iter().map(|i| i.to_string()), v.len(), indent, depth),
    }
}

fn render_array(
    out: &mut String,
    kind: &str,
    items: impl ExactSizeIterator<Item = String>,
    len: usize,
    indent: Option<usize>,
    depth: usize,
) {
    if len == 0 {
        out.push_str(&format!("[{kind};]"));
        return;
    }
    out.push_str(&format!("[{kind}; "));
    for (i, item) in items.enumerate() {
        out.push_str(&item);
        if i + 1 < len {
            out.push_str(", ");
        }
    }
    out.push(']');
    let _ = (indent, depth); // arrays stay inline
}

fn render_seq<'a>(
    out: &mut String,
    items: impl Iterator<Item = &'a Tag>,
    len: usize,
    indent: Option<usize>,
    depth: usize,
    mut f: impl FnMut(&Tag, &mut String, Option<usize>, usize),
) {
    out.push('[');
    for (i, item) in items.enumerate() {
        if let Some(w) = indent
            && i > 0
        {
            push_indent(out, w, depth + 1);
        }
        f(item, out, child_indent(indent, item), depth + 1);
        if i + 1 < len {
            out.push_str(if indent.is_some() { ",\n" } else { ", " });
        }
    }
    if len > 0
        && let Some(w) = indent
    {
        push_indent(out, w, depth);
    }
    out.push(']');
}

fn child_indent(indent: Option<usize>, _item: &Tag) -> Option<usize> {
    indent
}

fn push_indent(out: &mut String, width: usize, depth: usize) {
    for _ in 0..width * depth {
        out.push(' ');
    }
}

/// Keys may be unquoted when they look like vanilla identifiers.
fn push_key(out: &mut String, name: &str) {
    if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' || c == '+') {
        out.push_str(name);
    } else {
        push_quoted(out, name);
    }
}

fn push_quoted(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('"');
}

/// Vanilla prints floats with a decimal point or exponent; `1.0f`, `1e-3f`.
fn float_snbt(v: f64, suffix: &str, _is_whole: bool) -> String {
    if v.is_nan() {
        return format!("NaN{suffix}");
    }
    if v.is_infinite() {
        return format!("{}Inf{suffix}", if v > 0.0 { "" } else { "-" });
    }
    let mut s = format!("{v:?}"); // Debug = shortest round-trip representation
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        s.push_str(".0");
    }
    s.push_str(suffix);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalars() {
        assert_eq!(to_snbt(&Tag::Byte(-3)), "-3b");
        assert_eq!(to_snbt(&Tag::Short(7)), "7s");
        assert_eq!(to_snbt(&Tag::Int(42)), "42");
        assert_eq!(to_snbt(&Tag::Long(-9)), "-9L");
        assert_eq!(to_snbt(&Tag::Float(1.5)), "1.5f");
        assert_eq!(to_snbt(&Tag::Double(2.0)), "2.0d");
        assert_eq!(to_snbt(&Tag::String("hi".into())), "\"hi\"");
    }

    #[test]
    fn containers() {
        let c = Tag::Compound(vec![
            ("plain".into(), Tag::Int(1)),
            ("with space".into(), Tag::String("v".into())),
            ("list".into(), Tag::List(vec![Tag::Int(1), Tag::Int(2)])),
        ]);
        assert_eq!(
            to_snbt(&c),
            "{plain:1, \"with space\":\"v\", list:[1, 2]}"
        );
        assert_eq!(to_snbt(&Tag::List(vec![])), "[]");
        assert_eq!(to_snbt(&Tag::IntArray(vec![1, 2, 3])), "[I; 1, 2, 3]");
    }
}

// ===========================================================================
// Parser (M2): from_snbt — the inverse of to_snbt above.
// ====================================================================================

#[derive(Debug, thiserror::Error)]
#[error("SNBT error at {line}:{col}: {message}")]
pub struct SnbtError {
    pub line: usize,
    pub col: usize,
    pub message: String,
}

pub type SnbtResult<T> = std::result::Result<T, SnbtError>;

/// Parse an SNBT string into a `Tag`. Accepts a bare value or a compound;
/// most callers pass the output of [`to_snbt`].
pub fn from_snbt(input: &str) -> SnbtResult<Tag> {
    let mut p = Parser::new(input);
    p.skip_ws();
    let tag = p.value()?;
    p.skip_ws();
    if p.pos < p.src.len() {
        return Err(p.err("unexpected trailing characters"));
    }
    Ok(tag)
}

struct Parser<'a> {
    src: &'a [u8],
    text: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self { src: text.as_bytes(), text, pos: 0 }
    }

    fn err(&self, message: impl Into<String>) -> SnbtError {
        // An invalid escape may have consumed the leading byte of a UTF-8 character.
        let mut pos = self.pos.min(self.text.len());
        while !self.text.is_char_boundary(pos) { pos -= 1; }
        let consumed = &self.text[..pos];
        let line = consumed.matches('\n').count() + 1;
        let col = consumed.rsplit('\n').next().unwrap_or_default().chars().count() + 1;
        SnbtError { line, col, message: message.into() }
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek();
        if b.is_some() {
            self.pos += 1;
        }
        b
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, byte: u8) -> SnbtResult<()> {
        if self.peek() == Some(byte) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.err(format!("expected {:?}, found {:?}", byte as char, self.peek().map(|b| b as char).unwrap_or('\0'))))
        }
    }

    /// Keep the parser stack on the heap. Nested pasted text and plugin
    /// messages must obey the binary codec's depth and list constraints.
    fn value(&mut self) -> SnbtResult<Tag> {
        use std::collections::HashMap;
        enum Frame {
            Compound(Vec<(String, Tag)>, HashMap<String, usize>, String),
            List(Vec<Tag>),
        }

        let mut stack = Vec::new();
        'value: loop {
            if stack.len() >= usize::from(crate::MAX_DEPTH) {
                return Err(self.err("NBT nesting exceeds 512 levels"));
            }
            let mut value = match self.peek() {
                Some(b'{') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() != Some(b'}') {
                        stack.push(Frame::Compound(Vec::new(), HashMap::new(), self.key()?));
                        continue;
                    }
                    self.pos += 1;
                    Tag::Compound(Vec::new())
                }
                Some(b'[') => {
                    self.pos += 1;
                    self.skip_ws();
                    if let Some(kind) = self.array_kind() {
                        self.typed_array(kind)?
                    } else if self.peek() == Some(b']') {
                        self.pos += 1;
                        Tag::List(Vec::new())
                    } else {
                        stack.push(Frame::List(Vec::new()));
                        continue;
                    }
                }
                Some(b'"' | b'\'') => Tag::String(self.quoted_string()?),
                _ => self.scalar()?,
            };

            while let Some(mut frame) = stack.pop() {
                let close = match &mut frame {
                    Frame::List(items) => {
                        if items.first().is_some_and(|first| first.id() != value.id()) {
                            return Err(self.err("list elements must share an NBT type"));
                        }
                        items.push(value);
                        b']'
                    }
                    Frame::Compound(entries, positions, key) => {
                        // Last duplicate wins, preserving the first key's position.
                        let name = std::mem::take(key);
                        if let Some(&i) = positions.get(&name) {
                            entries[i].1 = value;
                        } else {
                            positions.insert(name.clone(), entries.len());
                            entries.push((name, value));
                        }
                        b'}'
                    }
                };
                self.skip_ws();
                if self.peek() == Some(b',') {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() != Some(close) {
                        if let Frame::Compound(_, _, key) = &mut frame {
                            *key = self.key()?;
                        }
                        stack.push(frame);
                        continue 'value;
                    }
                }
                self.expect(close)?;
                value = match frame {
                    Frame::List(items) => Tag::List(items),
                    Frame::Compound(entries, ..) => Tag::Compound(entries),
                };
            }
            return Ok(value);
        }
    }

    fn key(&mut self) -> SnbtResult<String> {
        let key = if matches!(self.peek(), Some(b'"' | b'\'')) {
            self.quoted_string()?
        } else {
            let key = self.bareword("compound key");
            if key.is_empty() {
                return Err(self.err("expected a compound key"));
            }
            key
        };
        self.skip_ws();
        self.expect(b':')?;
        self.skip_ws();
        Ok(key)
    }

    fn array_kind(&mut self) -> Option<u8> {
        let b = self.peek()?.to_ascii_uppercase();
        if !matches!(b, b'B' | b'I' | b'L') { return None; }
        let save = self.pos;
        self.pos += 1;
        self.skip_ws();
        if self.peek() == Some(b';') {
            self.pos += 1;
            Some(b)
        } else {
            self.pos = save;
            None
        }
    }

    fn typed_array(&mut self, kind: u8) -> SnbtResult<Tag> {
        let mut bytes = Vec::new();
        let mut ints = Vec::new();
        let mut longs = Vec::new();
        self.skip_ws();
        while self.peek() != Some(b']') {
            let start = self.pos;
            let invalid = "array element is not an integer in range";
            let n = self.scalar()?.as_i64().ok_or_else(|| self.clone_position(start).err(invalid))?;
            match kind {
                b'B' => bytes.push(i8::try_from(n).map_err(|_| self.clone_position(start).err(invalid))?),
                b'I' => ints.push(i32::try_from(n).map_err(|_| self.clone_position(start).err(invalid))?),
                _ => longs.push(n),
            }
            self.skip_ws();
            if self.peek() != Some(b',') { break; }
            self.pos += 1;
            self.skip_ws();
        }
        self.expect(b']')?;
        Ok(match kind {
            b'B' => Tag::ByteArray(bytes),
            b'I' => Tag::IntArray(ints),
            _ => Tag::LongArray(longs),
        })
    }

    fn quoted_string(&mut self) -> SnbtResult<String> {
        let quote = self.bump().unwrap();
        let mut out = String::new();
        loop {
            match self.bump() {
                None => return Err(self.err("unterminated string")),
                Some(b) if b == quote => return Ok(out),
                Some(b'\\') => match self.bump() {
                    Some(b'"') => out.push('"'),
                    Some(b'\'') => out.push('\''),
                    Some(b'\\') => out.push('\\'),
                    Some(b'n') => out.push('\n'),
                    Some(b'r') => out.push('\r'),
                    Some(b't') => out.push('\t'),
                    Some(b'b') => out.push('\u{8}'),
                    Some(b'f') => out.push('\u{c}'),
                    Some(other) => {
                        return Err(self.err(format!("unknown escape \\{}", other as char)));
                    }
                    None => return Err(self.err("unterminated escape")),
                },
                Some(b) => {
                    // Collect the (possibly multi-byte) character.
                    let start = self.pos - 1;
                    let mut end = self.pos;
                    while end < self.src.len() && (self.src[end] & 0xc0) == 0x80 {
                        end += 1;
                    }
                    self.pos = end;
                    out.push_str(&self.text[start..end]);
                    let _ = b;
                }
            }
        }
    }

    /// A bareword: everything up to a SNBT delimiter.
    fn bareword(&mut self, what: &str) -> String {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if matches!(b, b'{' | b'}' | b'[' | b']' | b':' | b',' | b'"' | b'\'' | b' ' | b'\t' | b'\n' | b'\r') {
                break;
            }
            self.pos += 1;
        }
        let _ = what;
        self.text[start..self.pos].to_string()
    }

    /// A scalar: numbers (with optional suffixes), booleans, bareword strings.
    fn scalar(&mut self) -> SnbtResult<Tag> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if matches!(b, b'{' | b'}' | b'[' | b']' | b':' | b',' | b'"' | b'\'' | b' ' | b'\t' | b'\n' | b'\r') {
                break;
            }
            self.pos += 1;
        }
        if self.pos == start {
            return Err(self.err("expected a value"));
        }
        let word = &self.text[start..self.pos];
        parse_scalar(word).ok_or_else(|| {
            let p = self.clone_position(start);
            p.err(format!("invalid value {word:?}"))
        })
    }

    fn clone_position(&self, pos: usize) -> Parser<'a> {
        Parser { src: self.src, text: self.text, pos }
    }
}

/// Parse a bare scalar token into a Tag.
pub(crate) fn parse_scalar(word: &str) -> Option<Tag> {
    // Boolean sugar (vanilla command syntax).
    match word {
        "true" => return Some(Tag::Byte(1)),
        "false" => return Some(Tag::Byte(0)),
        _ => {}
    }
    // Suffix dispatch.
    let (body, suffix) = match word.as_bytes()[word.len() - 1].to_ascii_lowercase() {
        b'b' | b's' | b'l' | b'f' | b'd' => {
            (&word[..word.len() - 1], word.as_bytes()[word.len() - 1].to_ascii_lowercase())
        }
        _ => (word, 0u8),
    };
    match suffix {
        b'b' => body.parse::<i8>().ok().map(Tag::Byte).or_else(|| Some(Tag::String(word.to_string()))),
        b's' => body.parse::<i16>().ok().map(Tag::Short).or_else(|| Some(Tag::String(word.to_string()))),
        b'l' => body.parse::<i64>().ok().map(Tag::Long).or_else(|| Some(Tag::String(word.to_string()))),
        b'f' => body.parse::<f32>().ok().map(Tag::Float).or_else(|| Some(Tag::String(word.to_string()))),
        b'd' => body.parse::<f64>().ok().map(Tag::Double).or_else(|| Some(Tag::String(word.to_string()))),
        _ => {
            // Unsuffixed: i32 if it fits, else i64 (long), else double.
            if let Ok(i) = body.parse::<i32>() {
                Some(Tag::Int(i))
            } else if let Ok(l) = body.parse::<i64>() {
                Some(Tag::Long(l))
            } else if let Ok(f) = body.parse::<f64>() {
                Some(Tag::Double(f))
            } else {
                Some(Tag::String(word.to_string()))
            }
        }
    }
}
