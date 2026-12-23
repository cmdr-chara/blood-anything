// Blood functions emitted only when a translated body calls them. They follow
// the standard library where the closest Blood builtin behaves differently.

// Blood's own trim stops at ASCII. Rust removes the Unicode White_Space set.
const WHITESPACE: &str = "fn baWhitespace(c: u32) -> bool {
    (c >= 9 && c <= 13) || c == 32 || c == 133 || c == 160 || c == 5760
        || (c >= 8192 && c <= 8202) || c == 8232 || c == 8233 || c == 8239
        || c == 8287 || c == 12288
}";

const TRIM_START: &str = "fn baTrimStart(s: str) -> u64 {
    let at: u64 = 0
    for c in s.chars() {
        if !baWhitespace(c) {
            break
        }
        at += baCharWidth(c)
    }
    at
}";

const TRIM_END: &str = "fn baTrimEnd(s: str) -> u64 {
    let at: u64 = 0
    let end: u64 = 0
    for c in s.chars() {
        at += baCharWidth(c)
        if !baWhitespace(c) {
            end = at
        }
    }
    end
}";

const TRIM: &str = "fn baTrim(s: str) -> str {
    let start: u64 = baTrimStart(s)
    let end: u64 = baTrimEnd(s)
    if start >= end {
        return \"\"
    }
    (s[start..end]).clone()
}";

const SPLIT_ONCE: &str = "fn baSplitOnce(s: str, by: str) -> Option<(str, str)> {
    let at: u64 = match (try s.find(by)) { .Ok(i) => i, .Err(_) => return .None }
    .Some(((s[0..at]).clone(), (s[at + by.len()..]).clone()))
}";

// Accumulate below zero so the minimum value needs no special case.
const PARSE_SIGNED: &str = "fn baParseSigned(s: str, max: i64) -> Option<i64> {
    let bytes: [u8] = s
    let at: u64 = 0
    let negative: bool = false
    if bytes.len() > 0 && (bytes[0] == 43 || bytes[0] == 45) {
        negative = bytes[0] == 45
        at = 1
    }
    if at == bytes.len() {
        return .None
    }
    let low: i64 = if negative { -max - 1 } else { -max }
    let value: i64 = 0
    while at < bytes.len() {
        if bytes[at] < 48 || bytes[at] > 57 {
            return .None
        }
        let digit: i64 = (bytes[at] - 48).to_i64()
        if value < (low + digit) / 10 {
            return .None
        }
        value = value * 10 - digit
        at += 1
    }
    .Some(if negative { value } else { -value })
}";

const PARSE_UNSIGNED: &str = "fn baParseUnsigned(s: str, max: u64) -> Option<u64> {
    let bytes: [u8] = s
    let at: u64 = 0
    if bytes.len() > 0 && bytes[0] == 43 {
        at = 1
    }
    if at == bytes.len() {
        return .None
    }
    let value: u64 = 0
    while at < bytes.len() {
        if bytes[at] < 48 || bytes[at] > 57 {
            return .None
        }
        let digit: u64 = (bytes[at] - 48).to_u64()
        if digit > max || value > (max - digit) / 10 {
            return .None
        }
        value = value * 10 + digit
        at += 1
    }
    .Some(value)
}";

const CHAR_WIDTH: &str = "fn baCharWidth(c: u32) -> u64 {
    if c < 128 { 1 } else if c < 2048 { 2 } else if c < 65536 { 3 } else { 4 }
}";

const SPLIT_WHITESPACE: &str = "fn baSplitWhitespace(s: str) -> Vec<str> {
    let parts: Vec<str> = []
    let from: u64 = 0
    let at: u64 = 0
    for c in s.chars() {
        let next: u64 = at + baCharWidth(c)
        if baWhitespace(c) {
            if from < at {
                parts.push((s[from..at]).clone())
            }
            from = next
        }
        at = next
    }
    if from < at {
        parts.push((s[from..at]).clone())
    }
    parts
}";

const SPLIT_AFTER_WHITESPACE: &str = "fn baSplitAfterWhitespace(s: str) -> Vec<str> {
    let parts: Vec<str> = []
    let from: u64 = 0
    let at: u64 = 0
    for c in s.chars() {
        at += baCharWidth(c)
        if baWhitespace(c) {
            parts.push((s[from..at]).clone())
            from = at
        }
    }
    if from < at {
        parts.push((s[from..at]).clone())
    }
    parts
}";

const MATCH_CHARS: &str = "fn baMatchChars(s: str, set: [u32]) -> Vec<(u64, str)> {
    let found: Vec<(u64, str)> = []
    let at: u64 = 0
    for c in s.chars() {
        let next: u64 = at + baCharWidth(c)
        for wanted in set {
            if c == wanted {
                found.push((at, (s[at..next]).clone()))
                break
            }
        }
        at = next
    }
    found
}";

pub fn sources(name: &str) -> &'static [&'static str] {
    match name {
        "baTrim" => &[WHITESPACE, CHAR_WIDTH, TRIM_START, TRIM_END, TRIM],
        "baSplitWhitespace" => &[WHITESPACE, CHAR_WIDTH, SPLIT_WHITESPACE],
        "baSplitAfterWhitespace" => &[WHITESPACE, CHAR_WIDTH, SPLIT_AFTER_WHITESPACE],
        "baMatchChars" => &[CHAR_WIDTH, MATCH_CHARS],
        "baSplitOnce" => &[SPLIT_ONCE],
        "baParseSigned" => &[PARSE_SIGNED],
        "baParseUnsigned" => &[PARSE_UNSIGNED],
        _ => unreachable!("unknown helper {name}"),
    }
}
