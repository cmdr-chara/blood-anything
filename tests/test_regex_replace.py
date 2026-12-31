"""Compare all replacement methods with the pinned Rust regex crate."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_regex_cursor import SUPPORT, literal, provider
from test_typed import CLI, ROOT, TOOLCHAIN, installed


REPLACERS = r"""
// Blood cannot mutate a generic replacer containing a borrowed byte
// slice. Keep the literal in owned storage for the duration of the call.
struct LiteralBytes { data: Vec<u8> }
impl BaTrait_regex_bytes_Replacer for LiteralBytes {
    fn no_expansion(mut this: LiteralBytes) -> Option<BaCowBytes> {
        .Some(BaCowBytes.Borrowed { field0: this.data.clone() })
    }

    fn replace_append(mut this: LiteralBytes, caps: Captures, mut dst: Vec<u8>) {
        assert false
    }
}

struct Counter { calls: u8 }

impl BaTrait_regex_bytes_Replacer for Counter {
    fn no_expansion(mut this: Counter) -> Option<BaCowBytes> {
        assert this.calls == 0
        this.calls += 1
        .None
    }

    fn replace_append(mut this: Counter, caps: Captures, mut dst: Vec<u8>) {
        dst.push(this.calls)
        for b in regex__bytes__Captures__h__index(caps, 1) { dst.push(b) }
        this.calls += 1
    }
}

impl BaTrait_regex_string_Replacer for Counter {
    fn no_expansion(mut this: Counter) -> Option<BaCowStr> {
        assert this.calls == 0
        this.calls += 1
        .None
    }

    fn replace_append(mut this: Counter, caps: Captures_2, mut dst: str) {
        std.text.push(mut dst, if this.calls == 1 { "!" } else { "?" })
        std.text.push(mut dst, regex__string__Captures__h__index(caps, 1))
        this.calls += 1
    }
}
"""


def engine(mode):
    label, view, ty = ("Text", "str", "str") if mode == "string" else ("Bytes", "[u8]", "Vec<u8>")
    return f"""
struct {label}Engine {{
    data: {ty}, find: RowsMatches, groups: CaptureRows, literal: bool
}}

impl BaStart_{label}_Ext_regex_automata__meta__Regex__find_iter<RowsMatches> for {label}Engine {{
    fn start(this: {label}Engine, data: {view}) -> RowsMatches {{
        assert this.literal && data == this.data
        this.find.clone()
    }}
}}

impl BaStart_{label}_Ext_regex_automata__meta__Regex__captures_iter<CaptureRows> for {label}Engine {{
    fn start(this: {label}Engine, data: {view}) -> CaptureRows {{
        assert !this.literal && data == this.data
        this.groups.clone()
    }}
}}
"""


def case(number, mode, method, limit, fast, data, rows, owned, expected):
    text = mode == "string"
    label, ty, view = ("Text", "str", "data") if text else ("Bytes", "Vec<u8>", "data[..]")
    # Peeking consumes the first match only once. Exhaustion takes one more
    # poll unless a positive limit stops the loop before that point.
    polls = min(limit, len(rows) + 1) if limit else len(rows) + 1
    spans = ", ".join(f"row({a - 1}, {b - 1})" for a, b, *_ in rows)
    budget = f", {limit}" if method == "replacen" else ""
    variant = "Owned" if owned else "Borrowed"
    rep, value = "Counter", "Counter { calls: 0 }"
    if fast:
        if text:
            rep, value = "NoExpand_2", r'NoExpand_2 { field0: "\u{24}1α" }'
        else:
            rep, value = "LiteralBytes", "LiteralBytes { data: [36, 49, 254] }"
    want = literal(mode, expected).replace("$", r"\u{24}")
    return f"""
test "{mode} {method} {number}" {{
    let data: {ty} = {literal(mode, data)}
    let wanted: {ty} = {want}
    let engine = [{label}Engine {{
        data: data.clone(), literal: {str(fast).lower()},
        find: RowsMatches {{ rows: [{spans}], position: 0, calls: 0, budget: {polls} }},
        groups: CaptureRows {{ rows: {rows}, count: .Some(2), calls: 0, budget: {polls} }}
    }}]
    let rep = {value}
    let result = regex__{mode}__Regex_{method}<{label}Engine, RowsMatches, CaptureRows, {rep}>(
        engine, {view}{budget}, move rep
    )
    assert match result {{ .{variant} {{ field0: v }} => v == wanted, _ => false }}
}}
"""


def render(code, records):
    witness = re.search(r"pub trait (BaCursorNext_\w+CapturesMatches\w+)", code).group(1)
    capture = Path(__file__).with_name("regex_capture_cursor.blood").read_text()
    cursors = provider("Matches") + capture.replace("CAPTURE_WITNESS", witness)
    cursors = cursors.replace("calls: u64", "calls: u64, budget: u64").replace(
        "cursor.calls += 1", "assert cursor.calls < cursor.budget\n        cursor.calls += 1"
    )
    assert cursors.count("assert cursor.calls < cursor.budget") == 2
    return SUPPORT + cursors + REPLACERS + engine("string") + engine("bytes") + "".join(
        case(i, *record) for i, record in enumerate(records)
    )


def oracle(root, source):
    (root / "Cargo.toml").write_text(
        '[package]\nname="replace_oracle"\nversion="0.1.0"\nedition="2021"\n'
        f'[dependencies]\nregex={{path={json.dumps(str(source))}}}\n'
    )
    (root / "src").mkdir()
    shutil.copy(Path(__file__).with_name("regex_replace_oracle.rs"), root / "src/main.rs")
    result = subprocess.check_output(["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=root, text=True)
    return list(map(json.loads, result.splitlines()))


@unittest.skipUnless(os.getenv("BA_REGEX_SOURCE") and installed(), "requires pinned regex and Blood")
class RegexReplace(unittest.TestCase):
    def test_replace(self):
        source = Path(os.environ["BA_REGEX_SOURCE"]).resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())["rust-lang/regex"]
        sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True)
        self.assertEqual(sha.strip(), pinned)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            records = oracle(root, source)
            self.assertEqual(len(records), 60)
            port = root / "port"
            subprocess.run([*CLI, source / "Cargo.toml", port], check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            items = {f["rust"]: f["todo"] for f in report["functions"]}
            for mode in ("bytes", "string"):
                for method in ("replace", "replace_all", "replacen"):
                    self.assertIsNone(items[f"regex::{mode}::Regex::{method}"])
            (port / "replace.blood").write_text(render((port / "port.blood").read_text(), records))
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "fresh.db"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=60 passed=60 failed=0 skipped=0 refused=0", result.stdout)

            # An extra advance consumes a match. Reusing the original loop
            # translation would silently replace a different set of spans.
            changed = root / "changed"
            shutil.copytree(source, changed, ignore=shutil.ignore_patterns(".git", "target"))
            for mode, method in (("bytes", "find_iter"), ("string", "captures_iter")):
                path = changed / f"src/regex/{mode}.rs"
                code = path.read_text()
                start = f"let mut it = self.{method}(haystack).enumerate().peekable();"
                self.assertEqual(code.count(start), 1)
                path.write_text(code.replace(start, start + " let _ = it.next();"))
            blocked = root / "blocked"
            subprocess.run([*CLI, changed / "Cargo.toml", blocked], check=True, stdout=subprocess.PIPE)
            report = json.loads((blocked / "translation.json").read_text())
            items = {f["rust"]: f["todo"] for f in report["functions"]}
            for mode in ("bytes", "string"):
                self.assertTrue(items[f"regex::{mode}::Regex::replacen"])
