"""Differential checks for the pinned regex default methods and delegation."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed


ORACLE = r"""
use regex::Replacer as Text;
use regex::bytes::Replacer as Bytes;
use std::borrow::Cow;

struct Counter(Vec<u8>);

impl Bytes for Counter {
    fn no_expansion(&mut self) -> Option<Cow<'_, [u8]>> {
        self.0.push(3);
        None
    }
    fn replace_append(&mut self, caps: &regex::bytes::Captures<'_>, dst: &mut Vec<u8>) {
        self.0.push(4);
        dst.extend_from_slice(&caps[0]);
    }
}
impl Text for Counter {
    fn no_expansion(&mut self) -> Option<Cow<'_, str>> {
        self.0.push(5);
        None
    }
    fn replace_append(&mut self, caps: &regex::Captures<'_>, dst: &mut String) {
        self.0.push(6);
        dst.push_str(&caps[0]);
    }
}
fn main() {
    let bytes = regex::bytes::Regex::new("a").unwrap().captures(b"a").unwrap();
    let text = regex::Regex::new("a").unwrap().captures("a").unwrap();
    let mut owner = Counter(vec![1]);
    let mut raw = vec![0xff];
    let mut s = String::from("é");
    let mut first = Bytes::by_ref(&mut owner);
    assert!(first.no_expansion().is_none());
    first.replace_append(&bytes, &mut raw);
    assert!(first.no_expansion().is_none());
    let mut second = Text::by_ref(&mut owner);
    second.replace_append(&text, &mut s);
    assert!(second.no_expansion().is_none());
    Bytes::by_ref(&mut owner).replace_append(&bytes, &mut raw);
    println!("{:?}", owner.0);
    println!("{raw:?}");
    println!("{s}");

    let mut literal = regex::NoExpand("α$1");
    let mut view = literal.by_ref();
    assert!(matches!(view.no_expansion(), Some(Cow::Borrowed(_))));
    view.replace_append(&text, &mut s);
    println!("{s}");
}
"""

CASES = r"""
namespace baport
struct Counter { history: Vec<u8> }

impl BaTrait_regex_bytes_Replacer for Counter {
    fn no_expansion(mut this: Counter) -> Option<BaCowBytes> {
        this.history.push(3)
        .None
    }
    fn replace_append(mut this: Counter, caps: Captures, mut dst: Vec<u8>) {
        this.history.push(4)
        for b in regex__bytes__Captures__h__index(caps, 0) { dst.push(b) }
    }
}
impl BaTrait_regex_string_Replacer for Counter {
    fn no_expansion(mut this: Counter) -> Option<BaCowStr> {
        this.history.push(5)
        .None
    }
    fn replace_append(mut this: Counter, caps: Captures_2, mut dst: str) {
        this.history.push(6)
        std.text.push(mut dst, regex__string__Captures__h__index(caps, 0))
    }
}

// One match at 0..1 with no subgroups. NonMaxUsize stores offset + 1.
fn matched() -> Ext_regex_automata__util__captures__Captures {
    let zero = Ext_regex_automata__util__primitives__SmallIndex { field0: 0 }
    let end = Ext_regex_automata__util__primitives__SmallIndex { field0: 2 }
    let info = Ext_regex_automata__util__captures__GroupInfoInner {
        slot_ranges: [(end, end)], name_to_index: [Map.new()],
        index_to_name: [[.None]], memory_extra: 0
    }
    Ext_regex_automata__util__captures__Captures {
        group_info: Ext_regex_automata__util__captures__GroupInfo { field0: move info },
        pid: .Some(Ext_regex_automata__PatternID { field0: zero }),
        slots: [.Some(Ext_regex_automata__util__primitives__NonMaxUsize { field0: 1 }),
                .Some(Ext_regex_automata__util__primitives__NonMaxUsize { field0: 2 })]
    }
}


test "reborrow the same affine replacer in both modes" {
    let bytes = Captures { haystack: [97], caps: matched(), static_captures_len: .Some(1) }
    let text = Captures_2 { haystack: "a", caps: matched(), static_captures_len: .Some(1) }
    let owner: [Counter; 1] = [Counter { history: [1] }]
    let raw: Vec<u8> = [255]
    let s = "é"
    let a = by_ref<Counter>(mut owner)
    assert regex__bytes__ReplacerRef__a__R__no_expansion<Counter>(mut a[0]).is_none()
    regex__bytes__ReplacerRef__a__R__replace_append<Counter>(mut a[0], bytes, mut raw)
    assert regex__bytes__ReplacerRef__a__R__no_expansion<Counter>(mut a[0]).is_none()
    let b = by_ref_2<Counter>(mut owner)
    regex__string__ReplacerRef__a__R__replace_append<Counter>(mut b[0], text, mut s)
    assert regex__string__ReplacerRef__a__R__no_expansion<Counter>(mut b[0]).is_none()
    let c = by_ref<Counter>(mut owner)
    regex__bytes__ReplacerRef__a__R__replace_append<Counter>(mut c[0], bytes, mut raw)
    assert owner[0].history == HISTORY
    assert raw == INITIAL_BYTES
    assert s == INITIAL_TEXT

    let word: [NoExpand_2; 1] = [NoExpand_2 { field0: "α\u{24}1" }]
    let y = by_ref_2<NoExpand_2>(mut word)
    let expansion = regex__string__ReplacerRef__a__R__no_expansion<NoExpand_2>(mut y[0])
    assert match expansion { .Some(.Borrowed { field0: v }) => v == "α\u{24}1", _ => false }
    regex__string__ReplacerRef__a__R__replace_append<NoExpand_2>(mut y[0], text, mut s)
    assert s == FINAL_TEXT
}
"""


@unittest.skipUnless(os.getenv("BA_REGEX_SOURCE") and installed(), "requires pinned regex and Blood")
class RegexReborrow(unittest.TestCase):
    def test_by_ref(self):
        source = Path(os.environ["BA_REGEX_SOURCE"]).resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())["rust-lang/regex"]
        sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True)
        self.assertEqual(sha.strip(), pinned)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "Cargo.toml").write_text(
                '[package]\nname="borrow_oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nregex={{path={json.dumps(str(source))}}}\n'
            )
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.check_output(
                ["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=root, text=True,
            )
            history, raw, text, final_text = oracle.splitlines()
            cases = CASES.replace("HISTORY", history).replace("INITIAL_BYTES", raw)
            cases = cases.replace("INITIAL_TEXT", f'"{text}"')
            cases = cases.replace("FINAL_TEXT", f'"{final_text}"').replace("$", r"\u{24}")
            port = root / "port"
            subprocess.run([*CLI, source / "Cargo.toml", port], check=True, stdout=subprocess.PIPE)
            (port / "trace.blood").write_text(cases)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "fresh.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout)
