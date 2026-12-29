// The input rows come from the dependency. Independently compare the
// public regex API including the offsets of empty slices, then emit the
// expected output bytes from that API.
use regex_automata::{Span, meta, util::syntax};

fn emit<'h>(
    mode: &str,
    method: &str,
    data: &'h [u8],
    input: impl Iterator<Item = Span>,
    mut public: impl Iterator<Item = &'h [u8]>,
) {
    let mut spans = Vec::new();
    let mut expected = Vec::new();
    for span in input {
        let value = public.next().unwrap();
        assert_eq!(value.as_ptr(), data[span].as_ptr());
        assert_eq!(value, &data[span]);
        spans.push([span.start, span.end]);
        expected.push(value);
    }
    assert!(public.next().is_none());
    assert!(public.next().is_none());
    println!(r#"["{mode}", "{method}", {data:?}, {spans:?}, {expected:?}]"#);
}

fn emit_captures(meta: &meta::Regex, re: &regex::bytes::Regex, data: &[u8]) {
    let mut cursor = meta.captures_iter(data);
    let mut groups = Vec::new();
    assert_eq!(
        cursor.regex().static_captures_len(),
        re.static_captures_len()
    );
    for captures in re.captures_iter(data) {
        let item = cursor.next().unwrap();
        assert_eq!(item.group_len(), captures.len());
        let mut row = Vec::new();
        for i in 0..captures.len() {
            let span = item.get_group(i);
            let m = captures.get(i);
            assert_eq!(span.map(|s| s.range()), m.map(|m| m.range()));
            if let Some(m) = m {
                assert_eq!(m.as_bytes().as_ptr(), data[m.range()].as_ptr());
            }
            // Encode the slots using the same nonzero representation as
            // the dependency's Option<NonMaxUsize>.
            row.extend(span.map_or([0, 0], |s| [s.start + 1, s.end + 1]));
        }
        groups.push(row);
    }
    assert!(cursor.next().is_none());
    assert!(cursor.next().is_none());
    let count = re.static_captures_len().unwrap_or(0);
    println!(r#"["bytes", "CaptureMatches", {data:?}, {groups:?}, {count}]"#);
}

fn main() {
    let samples: &[(&str, &[u8])] = &[
        ("", b""),
        ("", "aé!".as_bytes()),
        ("a+", b"aaaa,aa,a"),
        ("z", b"abc"),
        ("^|a|$", b"aa"),
        ("[,;]", b",x;;y,"),
        ("(é)|(x)", "éxβé".as_bytes()),
        (r"(?-u:\xFF)", b"\xffa\xff"),
    ];
    for &(pattern, data) in samples {
        for utf8 in [false, true] {
            let meta = meta::Regex::builder()
                .configure(meta::Regex::config().utf8_empty(utf8))
                .syntax(syntax::Config::new().utf8(utf8))
                .build(pattern);
            if utf8 {
                let Ok(text) = std::str::from_utf8(data) else {
                    continue;
                };
                let meta = meta.unwrap();
                let re = regex::Regex::new(pattern).unwrap();
                emit(
                    "string",
                    "Split",
                    data,
                    meta.split(data),
                    re.split(text).map(str::as_bytes),
                );
                for n in [0, 1, 2, 9] {
                    emit(
                        "string",
                        "SplitN",
                        data,
                        meta.splitn(data, n),
                        re.splitn(text, n).map(str::as_bytes),
                    );
                }
            } else {
                let meta = meta.unwrap();
                let re = regex::bytes::Regex::new(pattern).unwrap();
                emit_captures(&meta, &re, data);
                emit(
                    "bytes",
                    "Matches",
                    data,
                    meta.find_iter(data).map(|m| m.span()),
                    re.find_iter(data).map(|m| m.as_bytes()),
                );
                emit("bytes", "Split", data, meta.split(data), re.split(data));
                for n in [0, 1, 2, 9] {
                    emit(
                        "bytes",
                        "SplitN",
                        data,
                        meta.splitn(data, n),
                        re.splitn(data, n),
                    );
                }
            }
        }
    }
    for (pattern, text) in [
        ("(a)?(b)", "bab"),
        ("((ab)*)", "abacabab"),
        ("(a)|(b)(c)", "abc"),
    ] {
        let meta = meta::Regex::builder()
            .configure(meta::Regex::config().utf8_empty(false))
            .syntax(syntax::Config::new().utf8(false))
            .build(pattern)
            .unwrap();
        let re = regex::bytes::Regex::new(pattern).unwrap();
        emit_captures(&meta, &re, text.as_bytes());
    }
}
