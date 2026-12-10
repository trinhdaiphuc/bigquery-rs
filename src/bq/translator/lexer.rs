use super::java::{is_digit, is_letter, is_letter_or_digit, is_whitespace};
use super::{Res, invalid_query};
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Space,
    Ident,
    Qident,
    String,
    Bytes,
    Number,
    NamedParam,
    PositionalParam,
    Punct,
    Raw,
}

#[derive(Debug)]
pub struct Token {
    pub kind: Kind,
    pub text: String,
    pub value: Option<String>,
    pub select_head: bool,
}

/// Java compares tokens by identity in a few maps, so tokens are shared and compared with `Rc::ptr_eq`.
pub type Tok = Rc<Token>;

impl Token {
    pub fn new(kind: Kind, text: impl Into<String>, value: Option<String>) -> Tok {
        Rc::new(Token {
            kind,
            text: text.into(),
            value,
            select_head: false,
        })
    }

    pub fn raw(text: impl Into<String>) -> Tok {
        let text = text.into();
        Rc::new(Token {
            kind: Kind::Raw,
            value: Some(text.clone()),
            text,
            select_head: false,
        })
    }

    pub fn raw_select_head(text: impl Into<String>) -> Tok {
        let text = text.into();
        Rc::new(Token {
            kind: Kind::Raw,
            value: Some(text.clone()),
            text,
            select_head: true,
        })
    }

    pub fn upper(&self) -> String {
        self.text.to_uppercase()
    }

    pub fn is_keyword(&self, keyword: &str) -> bool {
        self.kind == Kind::Ident && super::java::equals_ignore_case(&self.text, keyword)
            || self.select_head && keyword == "SELECT"
    }

    pub fn is_punct(&self, punct: &str) -> bool {
        self.kind == Kind::Punct && self.text == punct
    }

    pub fn identifier_text(&self) -> &str {
        if self.kind == Kind::Qident {
            self.value.as_deref().unwrap_or("")
        } else {
            &self.text
        }
    }

    pub fn val(&self) -> &str {
        self.value.as_deref().unwrap_or_default()
    }
}

impl std::fmt::Display for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}:{}", self.kind, self.text)
    }
}

pub struct Lexer {
    s: Vec<char>,
    pos: usize,
}

impl Lexer {
    pub fn new(s: &str) -> Self {
        Self {
            s: s.chars().collect(),
            pos: 0,
        }
    }

    fn sub(&self, from: usize, to: usize) -> String {
        self.s[from..to].iter().collect()
    }

    fn index_of(&self, needle: &[char], from: usize) -> Option<usize> {
        (from..self.s.len()).find(|&i| self.s[i..].starts_with(needle))
    }

    fn starts_with(&self, needle: &str, at: usize) -> bool {
        let mut i = at;
        for c in needle.chars() {
            if self.s.get(i) != Some(&c) {
                return false;
            }
            i += 1;
        }
        true
    }

    pub fn tokenize(mut self) -> Res<Vec<Tok>> {
        let mut out = Vec::new();
        while self.pos < self.s.len() {
            let c = self.s[self.pos];
            if is_whitespace(c) {
                let start = self.pos;
                while self.pos < self.s.len() && is_whitespace(self.s[self.pos]) {
                    self.pos += 1;
                }
                out.push(Token::new(Kind::Space, self.sub(start, self.pos), None));
            } else if c == '-' && self.peek(1) == '-' || c == '#' {
                while self.pos < self.s.len() && self.s[self.pos] != '\n' {
                    self.pos += 1;
                }
                out.push(Token::new(Kind::Space, " ", None));
            } else if c == '/' && self.peek(1) == '*' {
                let Some(close) = self.index_of(&['*', '/'], self.pos + 2) else {
                    return Err(invalid_query("Syntax error: Unclosed comment"));
                };
                self.pos = close + 2;
                out.push(Token::new(Kind::Space, " ", None));
            } else if c == '`' {
                let Some(close) = self.index_of(&['`'], self.pos + 1) else {
                    return Err(invalid_query("Syntax error: Unclosed identifier literal"));
                };
                let content = self.sub(self.pos + 1, close);
                self.pos = close + 1;
                out.push(Token::new(Kind::Qident, format!("`{content}`"), Some(content)));
            } else if self.is_string_start() {
                out.push(self.read_string()?);
            } else if is_digit(c) || (c == '.' && is_digit(self.peek(1))) {
                let start = self.pos;
                while self.pos < self.s.len() && {
                    let d = self.s[self.pos];
                    is_letter_or_digit(d)
                        || d == '.'
                        || ((d == '+' || d == '-')
                            && (self.s[self.pos - 1] == 'e' || self.s[self.pos - 1] == 'E'))
                } {
                    self.pos += 1;
                }
                out.push(Token::new(Kind::Number, self.sub(start, self.pos), None));
            } else if is_letter(c) || c == '_' {
                let start = self.pos;
                while self.pos < self.s.len()
                    && (is_letter_or_digit(self.s[self.pos]) || self.s[self.pos] == '_')
                {
                    self.pos += 1;
                }
                out.push(Token::new(Kind::Ident, self.sub(start, self.pos), None));
            } else if c == '@' && self.peek(1) == '@' {
                return Err(invalid_query(
                    "System variables (@@...) are not supported by the floci BigQuery emulator.",
                ));
            } else if c == '@' {
                self.pos += 1;
                let start = self.pos;
                if self.pos < self.s.len() && self.s[self.pos] == '`' {
                    let Some(close) = self.index_of(&['`'], self.pos + 1) else {
                        return Err(invalid_query("Syntax error: Unclosed identifier literal"));
                    };
                    let name = self.sub(self.pos + 1, close);
                    self.pos = close + 1;
                    out.push(Token::new(Kind::NamedParam, format!("@{name}"), Some(name)));
                    continue;
                }
                while self.pos < self.s.len()
                    && (is_letter_or_digit(self.s[self.pos]) || self.s[self.pos] == '_')
                {
                    self.pos += 1;
                }
                let name = self.sub(start, self.pos);
                out.push(Token::new(Kind::NamedParam, format!("@{name}"), Some(name)));
            } else if c == '?' {
                self.pos += 1;
                out.push(Token::new(Kind::PositionalParam, "?", None));
            } else {
                out.push(self.read_punct());
            }
        }
        Ok(out)
    }

    fn is_string_start(&self) -> bool {
        let c = self.s[self.pos];
        if c == '\'' || c == '"' {
            return true;
        }
        let lower = c.to_ascii_lowercase();
        if lower == 'r' || lower == 'b' {
            let n1 = self.peek(1);
            let boundary = self.pos == 0 || !is_letter_or_digit(self.s[self.pos - 1]);
            if n1 == '\'' || n1 == '"' {
                return boundary;
            }
            let lower_n1 = n1.to_ascii_lowercase();
            if (lower_n1 == 'r' || lower_n1 == 'b')
                && lower_n1 != lower
                && (self.peek(2) == '\'' || self.peek(2) == '"')
            {
                return boundary;
            }
        }
        false
    }

    fn read_string(&mut self) -> Res<Tok> {
        let start = self.pos;
        let mut raw = false;
        let mut bytes = false;
        while self.s[self.pos] != '\'' && self.s[self.pos] != '"' {
            let p = self.s[self.pos].to_ascii_lowercase();
            self.pos += 1;
            raw |= p == 'r';
            bytes |= p == 'b';
        }
        let quote = self.s[self.pos];
        let triple = self.peek(1) == quote && self.peek(2) == quote;
        let delimiter: String = if triple {
            std::iter::repeat_n(quote, 3).collect()
        } else {
            quote.to_string()
        };
        self.pos += delimiter.chars().count();
        let mut value = String::new();
        loop {
            if self.pos >= self.s.len() {
                return Err(invalid_query("Syntax error: Unclosed string literal"));
            }
            if self.starts_with(&delimiter, self.pos) {
                self.pos += delimiter.chars().count();
                break;
            }
            let c = self.s[self.pos];
            self.pos += 1;
            if c == '\\' && self.pos < self.s.len() {
                let e = self.s[self.pos];
                self.pos += 1;
                if raw {
                    value.push('\\');
                    value.push(e);
                    continue;
                }
                match e {
                    'a' => value.push('\u{7}'),
                    'b' => value.push('\u{8}'),
                    'f' => value.push('\u{c}'),
                    'n' => value.push('\n'),
                    't' => value.push('\t'),
                    'r' => value.push('\r'),
                    'v' => value.push('\u{b}'),
                    'x' | 'X' => {
                        let v = self.read_escape_digits(2, 16, "hexadecimal")?;
                        value.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                    }
                    'u' => self.append_unicode_escape(&mut value, bytes, 4)?,
                    'U' => self.append_unicode_escape(&mut value, bytes, 8)?,
                    '0'..='7' => {
                        let octal = (e as u32 - '0' as u32) * 64 + self.read_escape_digits(2, 8, "octal")?;
                        if octal > 0xff {
                            return Err(invalid_query(
                                "Syntax error: Octal escape sequence exceeds one byte",
                            ));
                        }
                        value.push(char::from_u32(octal).unwrap_or('\u{fffd}'));
                    }
                    _ => value.push(e),
                }
                continue;
            }
            if bytes && c as u32 > 0x7f {
                return Err(invalid_query(
                    "BYTES literals may contain only ASCII characters or byte escapes",
                ));
            }
            value.push(c);
        }
        Ok(Token::new(
            if bytes { Kind::Bytes } else { Kind::String },
            self.sub(start, self.pos),
            Some(value),
        ))
    }

    fn read_escape_digits(&mut self, count: usize, radix: u32, description: &str) -> Res<u32> {
        if self.pos + count > self.s.len() {
            return Err(invalid_query(format!(
                "Syntax error: Incomplete {description} escape sequence"
            )));
        }
        let mut value: u32 = 0;
        for _ in 0..count {
            let c = self.s[self.pos];
            self.pos += 1;
            let Some(digit) = c.to_digit(radix) else {
                return Err(invalid_query(format!(
                    "Syntax error: Invalid {description} escape sequence"
                )));
            };
            value = value.wrapping_mul(radix).wrapping_add(digit);
        }
        Ok(value)
    }

    fn append_unicode_escape(&mut self, value: &mut String, bytes: bool, digits: usize) -> Res<()> {
        if bytes {
            return Err(invalid_query(
                "Unicode escape sequences are not allowed in BYTES literals",
            ));
        }
        let code_point = self.read_escape_digits(digits, 16, "Unicode")?;
        match char::from_u32(code_point) {
            Some(c) => {
                value.push(c);
                Ok(())
            }
            None => Err(invalid_query(
                "Syntax error: Invalid Unicode code point in escape sequence",
            )),
        }
    }

    fn read_punct(&mut self) -> Tok {
        for m in ["<=", ">=", "<>", "!=", "||", "<<", ">>", "=>"] {
            if self.starts_with(m, self.pos) {
                self.pos += 2;
                return Token::new(Kind::Punct, m, None);
            }
        }
        let c = self.s[self.pos];
        self.pos += 1;
        Token::new(Kind::Punct, c.to_string(), None)
    }

    fn peek(&self, offset: usize) -> char {
        self.s.get(self.pos + offset).copied().unwrap_or('\0')
    }
}
