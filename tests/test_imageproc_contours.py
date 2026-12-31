"""Direct Rust/Blood comparison for imageproc contour tracing."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, I32_NUM_CAST, IMAGEPROC, ROOT, installed


COLOR = "Ext_image__metadata__cicp__CicpRgb { primaries: Ext_image__metadata__CicpColorPrimaries.SRgb, transfer: Ext_image__metadata__CicpTransferCharacteristics.Bt709, luminance: Ext_image__metadata__cicp__DerivedLuminance.Constant }"


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocContours(unittest.TestCase):
    def test_find_contours_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])

        ring_rows = [
            "0000000",
            "0111110",
            "0100010",
            "0100010",
            "0100010",
            "0111110",
            "0000000",
        ]
        ring = (7, 7, [255 * int(value) for row in ring_rows for value in row])
        levels = (5, 5, [
            0, 0, 0, 0, 0,
            0, 50, 150, 150, 0,
            0, 50, 150, 150, 0,
            0, 0, 0, 0, 0,
            0, 0, 0, 0, 0,
        ])
        cases = {"ring": ring, "levels": levels}

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["contours::find_contours"]["todo"])
            self.assertIsNone(items["contours::find_contours_with_threshold"]["todo"])

            oracle_src = root / "src"
            oracle_src.mkdir()
            (oracle_src / "main.rs").write_text(r"""
use imageproc::contours::{find_contours, find_contours_with_threshold, Contour};

fn image(width: u32, height: u32, data: &[u8]) -> image::GrayImage {
    image::GrayImage::from_raw(width, height, data.to_vec()).unwrap()
}

fn dump<T: std::fmt::Display>(label: &str, contours: &[Contour<T>]) {
    println!("{label} {}", contours.len());
    for contour in contours {
        let kind = if contour.border_type == imageproc::contours::BorderType::Outer { "outer" } else { "hole" };
        let parent = contour.parent.map(|value| value.to_string()).unwrap_or_else(|| "none".into());
        println!("c {kind} {parent} {}", contour.points.len());
        for point in &contour.points {
            println!("p {} {}", point.x, point.y);
        }
    }
}

fn main() {
    let ring_rows = [
        "0000000",
        "0111110",
        "0100010",
        "0100010",
        "0100010",
        "0111110",
        "0000000",
    ];
    let ring_data: Vec<u8> = ring_rows.iter().flat_map(|row| row.bytes()).map(|b| if b == b'1' { 255 } else { 0 }).collect();
    let ring = image(7, 7, &ring_data);
    dump("ring_i32", &find_contours::<i32>(&ring));
    dump("ring_usize", &find_contours::<usize>(&ring));

    let levels_data = vec![
        0, 0, 0, 0, 0,
        0, 50, 150, 150, 0,
        0, 50, 150, 150, 0,
        0, 0, 0, 0, 0,
        0, 0, 0, 0, 0,
    ];
    let levels = image(5, 5, &levels_data);
    dump("levels_all_i32", &find_contours::<i32>(&levels));
    dump("levels_threshold_i32", &find_contours_with_threshold::<i32>(&levels, 100));
    dump("levels_threshold_usize", &find_contours_with_threshold::<usize>(&levels, 100));
}
""")
            (root / "Cargo.toml").write_text(f"""
[package]
name = "imageproc-contours-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = {{ version = "0.25", default-features = false }}
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
""")
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            lines = oracle.stdout.splitlines()
            self.assertTrue(lines)
            parsed = {}
            index = 0
            while index < len(lines):
                label, count = lines[index].split()
                index += 1
                contours = []
                for _ in range(int(count)):
                    header = lines[index].split()
                    index += 1
                    self.assertEqual(header[0], "c")
                    points = []
                    for _ in range(int(header[3])):
                        point = lines[index].split()
                        index += 1
                        self.assertEqual(point[0], "p")
                        points.append((int(point[1]), int(point[2])))
                    contours.append({
                        "kind": header[1],
                        "parent": header[2],
                        "points": points,
                    })
                parsed[label] = contours
            self.assertEqual(
                set(parsed),
                {"ring_i32", "ring_usize", "levels_all_i32", "levels_threshold_i32", "levels_threshold_usize"},
            )
            self.assertGreaterEqual(len(parsed["ring_i32"]), 2)
            self.assertEqual(parsed["ring_i32"], [
                {**contour, "points": contour["points"]} for contour in parsed["ring_usize"]
            ])

            def data_literal(values):
                return "[" + ", ".join(f"{value}u8" for value in values) + "]"

            test_lines = [
                "namespace baport",
                I32_NUM_CAST,
                "impl BaTrait_num_NumCast for u64 {",
                "    fn baNumCastSelf(arg0: u64) -> Option<u64> { Option<u64>.Some(arg0) }",
                "    fn baNumCastFromF64(arg0: f64) -> Option<u64> {",
                "        if arg0 > -1.0f64 && arg0 < 18446744073709551616.0f64 {",
                "            Option<u64>.Some(arg0.to_u64())",
                "        } else { Option<u64>.None }",
                "    }",
                "    fn baNumCastFromUsize(arg0: u64) -> Option<u64> { Option<u64>.Some(arg0) }",
                "}",
            ]
            for name, (width, height, data) in cases.items():
                test_lines.extend([
                    f"priv fn {name}_image() -> Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{",
                    "    Ext_image__ImageBuffer {",
                    f"        width: {width}u32, height: {height}u32, _phantom: (), color: {COLOR},",
                    f"        data: {data_literal(data)}",
                    "    }",
                    "}",
                ])

            def assert_contours(call, result, label, blood_ty):
                contours = parsed[label]
                test_lines.append(f"    let {result}: Vec<Contour<{blood_ty}>> = {call}")
                test_lines.append(f"    assert {result}.len() == {len(contours)}u64")
                for contour_index, contour in enumerate(contours):
                    value = f"{result}[{contour_index}]"
                    kind = "Outer" if contour["kind"] == "outer" else "Hole"
                    test_lines.append(
                        f"    assert match {value}.border_type {{ .{kind} => true, _ => false }}"
                    )
                    if contour["parent"] == "none":
                        test_lines.append(f"    assert {value}.parent.is_none()")
                    else:
                        test_lines.append(
                            f"    assert match {value}.parent {{ .Some(v) => v == {contour['parent']}u64, .None => false }}"
                        )
                    test_lines.append(f"    assert {value}.points.len() == {len(contour['points'])}u64")
                    for point_index, (x, y) in enumerate(contour["points"]):
                        point = f"{value}.points[{point_index}]"
                        test_lines.append(f"    assert {point}.x == {x}{blood_ty}")
                        test_lines.append(f"    assert {point}.y == {y}{blood_ty}")

            test_lines.extend([
                'test "contour tracing matches Rust" {',
                "    let ring = ring_image()",
            ])
            assert_contours("find_contours<i32>(ring)", "ringI32", "ring_i32", "i32")
            assert_contours("find_contours<u64>(ring)", "ringUsize", "ring_usize", "u64")
            test_lines.append("    let levels = levels_image()")
            assert_contours("find_contours<i32>(levels)", "levelsAll", "levels_all_i32", "i32")
            assert_contours(
                "find_contours_with_threshold<i32>(levels, 100u8)",
                "levelsThreshold",
                "levels_threshold_i32",
                "i32",
            )
            assert_contours(
                "find_contours_with_threshold<u64>(levels, 100u8)",
                "levelsThresholdUsize",
                "levels_threshold_usize",
                "u64",
            )
            test_lines.append("}")
            (port / "contours_test.blood").write_text("\n".join(test_lines) + "\n")

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "contours_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-3000:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
