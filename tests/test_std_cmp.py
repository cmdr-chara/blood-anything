import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
PROBES = ROOT / "benchmarks/std_cmp"

# probe file -> (verified wrapper symbols, compared original bodies)
CASES = {
    "chacha_probe.rs": (["chacha20_check"], "chacha20"),
    "salsa_probe.rs": (["salsa20_check"], "salsa20"),
    "shiftrows_probe.rs": (["shift_rows_check"], "shift_rows"),
    "factors_probe.rs": (["factors_check"], "factors"),
    "permute_probe.rs": (["permute_check"], "permute/generate"),
    "kosaraju_probe.rs": (["kosaraju_check"], "kosaraju"),
    "tarjan_probe.rs": (["tarjan_check"], "tarjan_scc/strong_connect"),
    "scc_probe.rs": (["scc_check"], "StronglyConnectedComponents dfs/find_components"),
    "dsu_probe.rs": (["dsu_check"], "DisjointSetUnion::merge"),
    "lca_probe.rs": (
        ["lca_online_check", "lca_offline_check"],
        "LowestCommonAncestor get_ancestor/calculate_answers/answer_queries",
    ),
    "text_sort_probe.rs": (
        ["cycle_sort_check", "infix_check", "mex_check", "zellers_check", "transpose_check"],
        "cycle_sort/infix_to_postfix/mex_using_sort/zellers/number_to_day/transpose_block",
    ),
    "vigenere_probe.rs": (["vigenere_check", "vigenere_empty_key_check"], "vigenere"),
    "serde_probe.rs": (
        ["tuple_variant_check", "struct_variant_check"],
        "serialize_tuple_variant/serialize_struct_variant",
    ),
    "bresenham_probe.rs": (["bresenham_new_check"], "BresenhamLineIter::new"),
    "subslice_probe.rs": (
        [
            "copy_sub",
            "copy_sub_to",
            "copy_sub_from",
            "sort_sub",
            "sort_unstable_check",
            "sort_strs",
            "fill_check",
            "swap_check",
        ],
        "subslice copy/sort/fill/swap shapes",
    ),
    "sha1schedule_probe.rs": (["schedule_check"], "sha1 schedule (w[..16].copy_from_slice)"),
    "grundy_probe.rs": (["grundy_check"], "calculate_grundy_number (sort_unstable)"),
    "dutch_probe.rs": (["dutch_check"], "dutch_national_flag_sort (slice::swap)"),
}


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StdCmp(unittest.TestCase):
    """Runtime Rust/Blood comparison of original bodies extracted verbatim from
    the pinned sources (see benchmarks/std_cmp.sh for the extraction map). The
    verify harness compiles each probe with rustc as the oracle and compares
    Blood output bitwise on edge inputs, so a regression in any compared body
    fails this test."""

    def test_probes_verify_bitwise(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        failures = []
        for probe, (symbols, bodies) in sorted(CASES.items()):
            source = PROBES / probe
            output = Path(tmp.name) / probe.replace(".rs", "")
            result = subprocess.run(
                [*CLI, source, output, "--verify", "--edges", "--count", "40"],
                capture_output=True,
                text=True,
            )
            if result.returncode != 0:
                failures.append(f"{probe} ({bodies}): translate failed")
                continue
            report = json.loads((output / "translation.json").read_text())
            if report.get("verified_symbols") != symbols:
                failures.append(
                    f"{probe} ({bodies}): verified {report.get('verified_symbols')}"
                )
        self.assertEqual(failures, [])


if __name__ == "__main__":
    unittest.main()
