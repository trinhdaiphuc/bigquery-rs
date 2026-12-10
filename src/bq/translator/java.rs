pub fn is_whitespace(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | '\u{1c}'..='\u{1f}')
        || c.is_whitespace() && !matches!(c, '\u{85}' | '\u{a0}' | '\u{2007}' | '\u{202f}')
}

pub fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || is_decimal(c)
}

// ponytail: Nd approximated by the common non-ASCII decimal blocks; add a Unicode table if a case needs more.
fn is_decimal(c: char) -> bool {
    let u = c as u32;
    [0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66, 0xe50, 0xed0, 0xf20, 0x1040, 0xff10]
        .iter()
        .any(|&z| (z..z + 10).contains(&u))
}

pub fn is_letter(c: char) -> bool {
    c.is_ascii_alphabetic() || !c.is_ascii() && c.is_alphabetic()
}

pub fn is_letter_or_digit(c: char) -> bool {
    is_letter(c) || is_digit(c)
}

pub fn equals_ignore_case(a: &str, b: &str) -> bool {
    let (mut x, mut y) = (a.chars(), b.chars());
    loop {
        match (x.next(), y.next()) {
            (None, None) => return true,
            (Some(p), Some(q)) => {
                if p != q && upper(p) != upper(q) && lower(upper(p)) != lower(upper(q)) {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

fn upper(c: char) -> char {
    let mut u = c.to_uppercase();
    match (u.next(), u.next()) {
        (Some(v), None) => v,
        _ => c,
    }
}

fn lower(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(v), None) => v,
        _ => c,
    }
}

// ponytail: indexes count chars, not UTF-16 units; differs from Java only past U+FFFF.
pub fn jlen(s: &str) -> i32 {
    s.chars().count() as i32
}

pub fn jsub(s: &str, from: i32, to: i32) -> String {
    s.chars().skip(from as usize).take((to - from) as usize).collect()
}

pub fn jsub_from(s: &str, from: i32) -> String {
    s.chars().skip(from as usize).collect()
}

pub fn jchar_at(s: &str, i: i32) -> char {
    s.chars().nth(i as usize).expect("StringIndexOutOfBoundsException")
}

pub fn jindex_of(s: &str, needle: &str, from: i32) -> i32 {
    let from = from.max(0) as usize;
    let Some((byte, _)) = s.char_indices().nth(from).or((from == s.chars().count()).then_some((s.len(), ' '))) else {
        return -1;
    };
    s[byte..].find(needle).map_or(-1, |b| (from + s[byte..byte + b].chars().count()) as i32)
}

pub fn jlast_index_of(s: &str, needle: &str) -> i32 {
    s.rfind(needle).map_or(-1, |b| s[..b].chars().count() as i32)
}

pub fn jtrim(s: &str) -> &str {
    s.trim_matches(|c: char| c <= ' ')
}

pub fn jstrip(s: &str) -> &str {
    s.trim_matches(is_whitespace)
}

pub fn jis_blank(s: &str) -> bool {
    s.chars().all(is_whitespace)
}

pub fn jupper(s: &str) -> String {
    s.to_uppercase()
}

pub fn jlower(s: &str) -> String {
    s.to_lowercase()
}

// Java drops trailing empty strings from split results.
pub fn jsplit(s: &str, re: &regex::Regex) -> Vec<String> {
    if s.is_empty() {
        return vec![String::new()];
    }
    let mut parts: Vec<String> = re.split(s).map(str::to_string).collect();
    if parts.first().is_some_and(String::is_empty) && re.find(s).is_some_and(|m| m.start() == 0 && m.end() == 0) {
        parts.remove(0);
    }
    while parts.len() > 1 && parts.last().is_some_and(String::is_empty) {
        parts.pop();
    }
    if parts.len() == 1 && parts[0].is_empty() && re.is_match(s) {
        parts.clear();
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_char_classes() {
        assert!(is_whitespace('\u{1f}') && !is_whitespace('\u{a0}') && is_whitespace('\u{2003}'));
        assert!(is_digit('7') && is_digit('\u{663}') && !is_digit('²'));
        assert!(is_letter('é') && !is_letter('_'));
        assert!(equals_ignore_case("select", "SELECT") && !equals_ignore_case("select", "selec"));
        assert_eq!(jindex_of("aé.b.c", ".", 3), 4);
        assert_eq!(jindex_of("ab", "", 2), 2);
        assert_eq!(jsub("aéb", 1, 2), "é");
        assert_eq!(jtrim("\u{1}x\u{a0}"), "x\u{a0}");
        let comma = regex::Regex::new(",").unwrap();
        assert_eq!(jsplit("a,b,,", &comma), ["a", "b"]);
        assert_eq!(jsplit(",a", &comma), ["", "a"]);
        assert_eq!(jsplit(",,", &comma), Vec::<String>::new());
    }
}
