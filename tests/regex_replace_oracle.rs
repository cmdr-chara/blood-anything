use std::borrow::Cow;

struct Counter(u8);

impl regex::Replacer for Counter {
    fn no_expansion(&mut self) -> Option<Cow<'_, str>> {
        self.0 += 1;
        None
    }

    fn replace_append(&mut self, caps: &regex::Captures<'_>, dst: &mut String) {
        dst.push(if self.0 == 1 { '!' } else { '?' });
        dst.push_str(&caps[1]);
        self.0 += 1;
    }
}

impl regex::bytes::Replacer for Counter {
    fn no_expansion(&mut self) -> Option<Cow<'_, [u8]>> {
        self.0 += 1;
        None
    }

    fn replace_append(&mut self, caps: &regex::bytes::Captures<'_>, dst: &mut Vec<u8>) {
        dst.push(self.0);
        dst.extend_from_slice(&caps[1]);
        self.0 += 1;
    }
}

// Supply the dependency cursors with Rust's actual match and subgroup offsets.
// The public methods independently compute the expected bytes and Cow variant.
macro_rules! cases {
    ($mode:literal, $re:expr, $input:expr, $literal:expr) => {{
        let re = $re.unwrap();
        let input = $input;
        let data: &[u8] = input.as_ref();
        let rows: Vec<_> = re.captures_iter(input).map(|caps| {
            let m = caps.get(0).unwrap();
            let g = caps.get(1).unwrap();
            [m.start() + 1, m.end() + 1, g.start() + 1, g.end() + 1]
        }).collect();
        for (method, limit) in [("replace", 1), ("replace_all", 0), ("replacen", 0),
                                ("replacen", 2), ("replacen", 8)] {
            for literal in [true, false] {
                let result = match (method, literal) {
                    ("replace", true) => re.replace(input, $literal),
                    ("replace", false) => re.replace(input, Counter(0)),
                    ("replace_all", true) => re.replace_all(input, $literal),
                    ("replace_all", false) => re.replace_all(input, Counter(0)),
                    (_, true) => re.replacen(input, limit, $literal),
                    (_, false) => re.replacen(input, limit, Counter(0)),
                };
                let owned = matches!(result, Cow::Owned(_));
                let out: &[u8] = (*result).as_ref();
                println!(
                    r#"["{}", "{method}", {limit}, {literal}, {data:?}, {rows:?}, {owned}, {out:?}]"#,
                    $mode
                );
            }
        }
    }};
}

fn main() {
    for (pattern, text) in [("=(é|x)", "Δ=é=x/=é!"), ("(z)", "λ"), ("()", "aé")] {
        cases!(
            "string",
            regex::Regex::new(pattern),
            text,
            regex::NoExpand("$1α")
        );
    }
    let samples: &[(&str, &[u8])] = &[
        (r"=(?-u:(\xFF|x))", b"\x80=\xff=x/=\xff!"),
        ("(z)", b"\xff"),
        ("()", b"a\xff"),
    ];
    for &(pattern, raw) in samples {
        cases!(
            "bytes",
            regex::bytes::Regex::new(pattern),
            raw,
            regex::bytes::NoExpand(b"$1\xfe")
        );
    }
}
