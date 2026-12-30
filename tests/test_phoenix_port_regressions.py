"""Small independent Rust witnesses for issues found translating a real client."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r"""
pub fn cursor(input: &[u8], width: usize, limit: usize) -> (u64, usize, u64) {
    let mut chunks = input.chunks_exact(width);
    let mut sum = 0u64;
    let mut count = 0usize;
    for chunk in &mut chunks {
        count += 1;
        if chunk[0] == 0 { continue; }
        sum += chunk[0] as u64;
        if count >= limit { break; }
    }
    let remaining = chunks.len();
    for chunk in &mut chunks { sum += chunk[0] as u64 * 2; }
    let mut tail = 0u64;
    for b in chunks.remainder() { tail += *b as u64; }
    (sum, remaining, tail)
}
pub fn text(input: &str) -> String {
    let mut first = String::new();
    let mut out = String::new();
    let flush = |word: &mut String, output: &mut String, separator: bool| {
        output.push_str(word);
        if separator { output.push('|'); }
        word.clear();
    };
    for ch in input.chars() {
        if ch == ' ' { flush(&mut first, &mut out, true); } else { first.push(ch); }
    }
    flush(&mut first, &mut out, false);
    out
}
pub fn valid_version(v: &str) -> bool {
    !v.is_empty() && v.len() < 32 && v.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}
pub fn pairs(query: &str) -> Vec<(String, String)> {
    query.split('&').filter(|p| !p.is_empty()).map(|p| match p.split_once('=') {
        Some((k, v)) => (k.to_owned(), v.to_owned()),
        None => (p.to_owned(), String::new()),
    }).collect()
}
pub fn clear_string(input: &str) -> String {
    let mut out = input.to_owned();
    out.clear();
    out.push('x');
    out
}
pub struct Record { pub label: String, pub bytes: Vec<u8> }
pub fn clear_record(record: &mut Record) {
    record.label.clear();
    record.bytes.clear();
}
"""
ORACLE = r"""
fn main() {
    for n in 0..18 {
        let data: Vec<u8> = (0..n).map(|i| (i * 3 % 7) as u8).collect();
        for width in 1..=6 {
            for limit in 0..=4 {
                let (s, r, t) = cursor(&data, width, limit);
                println!("C\t{n}\t{width}\t{limit}\t{s}\t{r}\t{t}");
            }
        }
    }
    let values = ["", "1.2.3", "1..2", ".1", "1.", "12", "é.2", "1.2a", "12345678901234567890123456789012"];
    for (i, input) in values.iter().enumerate() {
        println!("V\t{i}\t{}", valid_version(input));
    }
    for (i, input) in ["", "a=1&b=2", "&&x&", "==&=a", "è=🌸&世界", "x=a=b"].iter().enumerate() {
        let v = pairs(input);
        let hex = |s: &str| s.as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>();
        print!("P\t{i}");
        for (k, value) in v { print!("\t{}:{}", hex(&k), hex(&value)); }
        println!();
    }
    for (i, input) in ["", "one two", "   a  b c ", "è 🌸 世界", "🌸 ", "a"].iter().enumerate() {
        let encoded = |s: String| s.as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>();
        println!("T\t{i}\t{}\t{}", encoded(text(input)), encoded(clear_string(input)));
        let mut r = Record { label: input.to_string(), bytes: vec![1, 2] };
        clear_record(&mut r);
        assert!(r.label.is_empty() && r.bytes.is_empty());
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class PhoenixPortRegressions(unittest.TestCase):
    def test_exact_cursor_and_mutable_string_closure(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "probe.rs"
            source.write_text(SOURCE, encoding="utf-8")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0, report["functions"])

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE, encoding="utf-8")
            binary = root / ("oracle.exe" if os.name == "nt" else "oracle")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle,
                            "-o", binary], check=True)
            result = subprocess.check_output([binary], text=True, encoding="utf-8")
            texts = ["", "one two", "   a  b c ", "è 🌸 世界", "🌸 ", "a"]
            rows = ["namespace baport"]
            case_count = 0
            for row in result.splitlines():
                parts = row.split("\t")
                if parts[0] == "C":
                    n, width, limit, value, remaining, tail = map(int, parts[1:])
                    if case_count % 30 == 0:
                        if case_count:
                            rows.append("}")
                        rows.append(f'test "cursor Rust oracle {case_count // 30}" {{')
                    case_count += 1
                    data = ", ".join(f"{i * 3 % 7}u8" for i in range(n))
                    rows += [
                        f"    let data_{n}_{width}_{limit}: Vec<u8> = [{data}]",
                        f"    assert cursor(data_{n}_{width}_{limit}, {width}u64, {limit}u64) "
                        f"== ({value}u64, {remaining}u64, {tail}u64)",
                    ]
            rows += ["}", 'test "text Rust oracle" {']
            for row in result.splitlines():
                parts = row.split("\t")
                if parts[0] == "T":
                    index = int(parts[1])
                    quoted = lambda s: json.dumps(s, ensure_ascii=False)
                    value, cleared = (bytes.fromhex(v).decode("utf-8") for v in parts[2:])
                    input = quoted(texts[index])
                    rows += [
                        f"    assert text({input}) == {quoted(value)}",
                        f"    assert clear_string({input}) == {quoted(cleared)}",
                        f"    let r{index} = Record {{ label: {input}, bytes: [1u8, 2u8] }}",
                        f"    clear_record(mut r{index})",
                        f'    assert r{index}.label == "" && r{index}.bytes.len() == 0',
                    ]
            rows += ["}", 'test "split view Rust oracle" {']
            versions = ["", "1.2.3", "1..2", ".1", "1.", "12", "é.2", "1.2a", "12345678901234567890123456789012"]
            queries = ["", "a=1&b=2", "&&x&", "==&=a", "è=🌸&世界", "x=a=b"]
            for row in result.splitlines():
                parts = row.split("\t")
                if parts[0] == "V":
                    rows.append(f"    assert valid_version({quoted(versions[int(parts[1])])}) == {parts[2]}")
                if parts[0] == "P":
                    i = int(parts[1])
                    args = []
                    for entry in parts[2:]:
                        key, val = (bytes.fromhex(v).decode("utf-8") for v in entry.split(":"))
                        args.append(f"({quoted(key)}, {quoted(val)})")
                    rows += [
                        f"    let expected{i}: Vec<(str, str)> = [{', '.join(args)}]",
                        f"    assert pairs({quoted(queries[i])}) == expected{i}",
                    ]
            rows += ["}"]
            self.assertEqual(sum(r.startswith("    assert valid_version") for r in rows), len(versions))
            self.assertEqual(sum(r.startswith("    assert pairs") for r in rows), len(queries))
            self.assertEqual(sum(r.startswith("    assert cursor") for r in rows), 540)
            self.assertEqual(sum(r.startswith("    assert text") for r in rows), len(texts))
            (port / "oracle.blood").write_text("\n".join(rows) + "\n", encoding="utf-8")
            subprocess.run(["blood", "check", "--all-errors"], cwd=port, check=True)
            native = subprocess.run(["blood", "test", "--engine", "native"], cwd=port,
                                    check=True, capture_output=True, text=True)
            self.assertIn("executed=20 passed=20 failed=0 skipped=0 refused=0",
                          native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
