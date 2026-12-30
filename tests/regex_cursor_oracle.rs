// The input rows come from the dependency. Independently compare the
// public regex API including the offsets of empty slices, then emit the
// expected output bytes from that API.
use regex_automata::{Span, meta, util::syntax};

fn emit<'h>(
    mode: &str,
    method: &str,
    data: &'h [u8],
    limit: usize,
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
    println!(r#"["{mode}", "{method}", {data:?}, {spans:?}, {expected:?}, {limit}]"#);
}

fn emit_captures(
    mode: &str,
    meta: &meta::Regex,
    data: &[u8],
    count: Option<usize>,
    groups: impl Iterator<Item = Vec<Option<std::ops::Range<usize>>>>,
) {
    let mut cursor = meta.captures_iter(data);
    let mut rows = Vec::new();
    assert_eq!(cursor.regex().static_captures_len(), count);
    for captures in groups {
        let item = cursor.next().unwrap();
        assert_eq!(item.group_len(), captures.len());
        let mut row = Vec::new();
        for (i, expected) in captures.into_iter().enumerate() {
            let span = item.get_group(i);
            assert_eq!(span.map(|s| s.range()), expected);
            // Encode Option<NonMaxUsize> as in the dependency.
            row.extend(span.map_or([0, 0], |s| [s.start + 1, s.end + 1]));
        }
        rows.push(row);
    }
    assert!(cursor.next().is_none());
    assert!(cursor.next().is_none());
    let count = count.unwrap_or(0);
    println!(r#"["{mode}", "CaptureMatches", {data:?}, {rows:?}, {count}]"#);
}

fn byte_captures(meta: &meta::Regex, re: &regex::bytes::Regex, data: &[u8]) {
    let groups = re.captures_iter(data).map(|c| {
        c.iter()
            .map(|m| {
                m.map(|m| {
                    assert_eq!(m.as_bytes().as_ptr(), data[m.range()].as_ptr());
                    m.range()
                })
            })
            .collect()
    });
    emit_captures("bytes", meta, data, re.static_captures_len(), groups);
}

fn check_counts<I: Iterator, J: Iterator>(public: impl Fn() -> I, external: impl Fn() -> J) {
    let length = public().collect::<Vec<_>>().len();
    for n in 0..=length + 1 {
        let mut cursor = public();
        let mut dependency = external();
        for _ in 0..n {
            assert_eq!(cursor.next().is_some(), dependency.next().is_some());
        }
        let expected = length.saturating_sub(n);
        assert_eq!(cursor.count(), expected);
        assert_eq!(dependency.count(), expected);
    }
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
                check_counts(|| re.find_iter(text), || meta.find_iter(data));
                check_counts(|| re.captures_iter(text), || meta.captures_iter(data));
                let groups = re.captures_iter(text).map(|c| {
                    c.iter()
                        .map(|m| {
                            m.map(|m| {
                                assert_eq!(m.as_str().as_ptr(), data[m.range()].as_ptr());
                                m.range()
                            })
                        })
                        .collect()
                });
                emit_captures("string", &meta, data, re.static_captures_len(), groups);
                emit(
                    "string",
                    "Matches",
                    data,
                    0,
                    meta.find_iter(data).map(|m| m.span()),
                    re.find_iter(text).map(|m| m.as_str().as_bytes()),
                );
                emit(
                    "string",
                    "Split",
                    data,
                    0,
                    meta.split(data),
                    re.split(text).map(str::as_bytes),
                );
                for n in [0, 1, 2, 9] {
                    emit(
                        "string",
                        "SplitN",
                        data,
                        n,
                        meta.splitn(data, n),
                        re.splitn(text, n).map(str::as_bytes),
                    );
                }
            } else {
                let meta = meta.unwrap();
                let re = regex::bytes::Regex::new(pattern).unwrap();
                check_counts(|| re.find_iter(data), || meta.find_iter(data));
                check_counts(|| re.captures_iter(data), || meta.captures_iter(data));
                byte_captures(&meta, &re, data);
                emit(
                    "bytes",
                    "Matches",
                    data,
                    0,
                    meta.find_iter(data).map(|m| m.span()),
                    re.find_iter(data).map(|m| m.as_bytes()),
                );
                emit("bytes", "Split", data, 0, meta.split(data), re.split(data));
                for n in [0, 1, 2, 9] {
                    emit(
                        "bytes",
                        "SplitN",
                        data,
                        n,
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
        byte_captures(&meta, &re, text.as_bytes());
    }
}
