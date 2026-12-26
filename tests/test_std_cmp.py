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
    "text_probe.rs": (
        ["reverse_vec", "reverse_array", "reverse_slice_of", "contains_probe", "find_probe", "split_at_probe", "split_at_effect_probe", "split_at_literal_probe"],
        "texts and slices",
    ),
    "text3_probe.rs": (
        ["split_first_probe", "palette_probe", "seam_probe"],
        "seam and split chains",
    ),
    "trans_probe.rs": (
        ['haversine', 'rhumb_dist', 'rhumb_bearing', 'entropy_probe', 'cross_probe', 'kld_probe', 'nll_probe', 'psnr_probe', 'nav_probe', 'bayes_probe', 'prime_limit_probe', 'rightmost_probe', 'rotation_probe', 'intro_probe'],
        "transcendental chains",
    ),
    "trans_fxprobe.rs": (
        ["sincos_effect_probe", "literal_probe", "atan2_effect_probe"],
        "transcendental effects and literals",
    ),
    "case_probe.rs": (
        ["upper_probe", "lower_probe", "sigma_probe", "effect_probe"],
        "unicode casing",
    ),
    "case_probe2.rs": (
        ["rot13_probe", "vernam_probe", "time_probe", "roman_probe", "smith_probe"],
        "casing chains",
    ),
    "case_probe3.rs": (
        ["pressure_probe", "weight_probe", "metric_probe"],
        "unit conversion casing",
    ),
    "take_probe.rs": (
        ["list_take_probe", "field_take_probe"],
        "Option::take on owned payloads",
    ),
    "f32_probe.rs": (
        ["sinc_probe", "gaussian_probe", "rotate_probe", "f32_effect_probe", "f32_literal_probe"],
        "f32 transcendentals",
    ),
    "f32_shapeprobe.rs": (
        ["f32_sin_probe", "f32_sincos_probe", "f32_atan2_probe", "f32_ln_probe"],
        "f32 shapes",
    ),
    "f32_bits_probe.rs": (
        ["unary_bits", "atan2_bits", "sin_cos_bits", "sinc_bits", "lanczos_bits", "lanczos3_bits", "gaussian_bits", "rotate_bits"],
        "f32 transcendentals bit for bit",
    ),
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
    "mir_inline_probe.rs": (
        [
            "bearing",
            "bearing_probe",
            "polar_probe",
            "huffman_order_probe",
            "gaussian_probe",
            "gaussian_pdf_probe",
            "gaussian_kernel_probe",
            "pixels_size_hint_probe",
            "limits_probe",
        ],
        "dependency MIR conversions/reversal, Gaussian chains, Pixels size_hint and Limits usize wrappers",
    ),
    "vecrep_probe.rs": (
        ["fenwick_with_capacity_probe", "histset_new_probe", "array3d_new_probe"],
        "structural Clone repetition chains",
    ),
    "qoi_prepare_probe.rs": (["qoi_prepare_probe"], "QoiDecoder::prepare_image"),
    "ziptuple_probe.rs": (
        ["zip2_probe", "zip3_probe", "zip4_probe", "zip5_probe", "zip6_probe", "zip7_probe", "zip8_probe", "zip9_probe", "zip10_probe", "zip11_probe", "zip12_probe"],
        "ziptuple size_hint tuple bindings",
    ),
    "dtree_probe.rs": (
        ["dt_probe", "dt_probe_empty", "dt_probe_single_class", "dt_probe_direct"],
        "decision_tree fit, split search and prediction",
    ),
    "heap_probe.rs": (
        ["heap_probe_min", "heap_probe_max", "heap_probe_pop_order", "heap_probe_from_vec", "heap_probe_indices"],
        "heap with fn-pointer comparators: add, pop order, from_vec",
    ),
    "multiunit_probe.rs": (["multiunzip_unit_probe"], "multiunzip unit tuple bindings"),
    "indexed_new_bodies.rs": (
        [
            "blake_g_probe",
            "route_distance_probe",
            "update_pheromones_probe",
            "point_sub_probe",
        ],
        "blake2b g, ant colony distance/pheromones, Point sub",
    ),
    "indexed_order_probe.rs": (
        [
            "a1", "a2", "a3", "a4", "a6", "a8", "b1", "b2",
            "b4", "b5", "c1", "c2", "c3", "c4", "r1", "r2",
            "r3", "r4", "d1", "d2", "d3", "e1", "t1", "rv1",
            "rv2", "rv3", "rv4", "rv5",
        ],
        "positional iterator adapters, closure order, shared aggregate arguments",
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
    "sha2_probe.rs": (["sha_check"], "sha256/sha224 full chain (pad, compress, hash, digests)"),
    "md5_probe.rs": (["md5_check"], "md5 full chain (pad, compress, iter_mut enumerate)"),
    "clone_probe.rs": (
        ["clone_derived", "clone_handwritten", "clone_vec"],
        "Clone::clone derived/local, handwritten invoked, Vec clone",
    ),
    "unwrap_or_else_probe.rs": (
        ["unwrap_or_else_check"],
        "Result::unwrap_or_else with inline closure on the error",
    ),
    "sha512_probe.rs": (["sha512c_check"], "sha512_compress (K64 verbatim)"),
    "sha1_probe.rs": (["pad_check", "parse_check"], "sha1 pad/parse_block"),
    "aes_probe.rs": (
        ["rot_word_check", "sub_word_check", "word_bytes_check"],
        "aes rot_word/sub_word/word_to_bytes (SBOX verbatim)",
    ),
    "bmp_header_probe.rs": (
        ["bitfields_check", "icc_check", "palette_check"],
        "ParsedBitfields::parse, ParsedIccProfile::parse and BmpDecoder::get_palette",
    ),
    "tga_probe.rs": (["expand_check"], "expand_rgb15_to_rgb24"),
    "gif_blend_probe.rs": (["blend_check"], "blend_and_dispose_pixel (scaffold Rgba/DisposalMethod)"),
    "bits_probe.rs": (["bitarray_check"], "Bits64::to_bitarray"),
    "minmax_probe.rs": (["into_option_check"], "MinMaxResult::into_option"),
    "intersperse_probe.rs": (["generate_check"], "IntersperseElementSimple::generate"),
    "imagebuffer_probe.rs": (
        ["imagebuffer_clone_check"],
        "ImageBuffer clone handwritten (scaffold Pixel/CicpRgb)",
    ),
    "box_probe.rs": (
        ["box_check"],
        "owned Box Huffman/AVL/BST/treap/VEB/decision-forest/tree-sort constructors, accessors and traversals",
    ),
    "hash_probe.rs": (
        [
            "greatest_common_divisor_stein",
            "boyer_probe",
            "iso_probe",
            "twosum_probe",
            "bsgs_probe",
            "encrypt_part_probe",
            "count_ways_probe",
            "connected_probe",
            "graph_probe",
            "hashset_probe",
            "hash_receiver_probe",
            "huffman_codes_probe",
            "trie_probe",
        ],
        "HashMap/HashSet verbatim bodies: boyer_moore chain, is_isomorphic/check_mapping, "
        "two_sum, baby_step_giant_step, encrypt_part, count_ways_until, connected, graph ctors",
    ),
    "hash2_probe.rs": (
        [
            "index_probe",
            "copied_probe",
            "cloned_probe",
            "equality_probe",
        ],
        "hash indexing with trap, Option<&T>::copied/cloned identity, Map equality/clone",
    ),
    "hash3_probe.rs": (
        [
            "woman_probe",
            "huffman_probe",
            "trie_probe",
            "trees_probe",
        ],
        "woman_prefers_new_man nested indexing verbatim, generate_codes verbatim, "
        "Trie/Autocomplete ctors verbatim, DisjointSetForest::trees verbatim",
    ),
    "tuple_shift_probe.rs": (
        [
            "shift2_probe", "shift3_probe", "shift4_probe", "shift5_probe",
            "shift6_probe", "shift7_probe", "shift8_probe", "shift9_probe",
            "shift10_probe", "shift11_probe", "shift12_probe",
            "shift2_noncopy_probe", "shift2_generic_trait_probe",
        ],
        "TupleCollect::left_shift_push widths 2..12",
    ),
    "pixel_views_probe.rs": (
        ["pixel_views_probe"],
        "Pixel::channels_mut and IndexMut::index_mut for Luma/LumaA/Rgb/Rgba",
    ),
    "mutable_windows_probe.rs": (
        [
            "pixel_apply_probe",
            "luma_apply_probe",
            "sift_probe",
            "ellipse_probe",
            "swap16_probe",
            "endian_probe",
            "expand_luma_probe",
            "reverse_encoding_probe",
            "farbfeld_probe",
            "dynamic_setters_probe",
            "metadata_builder_probe",
            "sift_concrete_probe",
        ],
        "FnMut pixel methods, closure trait methods, draw_ellipse, mutable chunks/endian/luma/TGA windows",
    ),
    "loan_probe.rs": (
        ["loan_math_probe", "loan_json_probe", "loan_image_probe", "loan_failure_probe", "loan_break_probe", "loan_return_probe", "loan_graph_probe"],
        "extract/reinsert mutable loans: relu/sigmoid/tanh/wiggle_sort, graph tables, serde_json Value mutable views, DynamicImage as_mut and Frame::buffer_mut",
    ),
    "unit_views_probe.rs": (
        ["unit_views_probe"],
        "Matrix::index_mut and bmp get_row_mut",
    ),
    "json_borrow_probe.rs": (
        ["json_borrow_probe"],
        "Value::take and both deserialize_ignored_any bodies",
    ),
    "borrow_snapshots_probe.rs": (
        [
            "graph_snapshot_probe",
            "bst_snapshot_probe",
            "ternary_snapshot_probe",
            "minopt_snapshot_probe",
            "eitheror_snapshot_probe",
            "image_extensions_probe",
            "image_mime_probe",
            "bwt_probe",
            "json_value_index_probe",
            "json_reference_probe",
            "json_stream_probe",
        ],
        "shared-borrow snapshots: graph/BST/ternary/min_opt/EitherOrBoth/extensions_str/from_mime_type/inv_burrows/serde Value/Read/StreamDeserializer",
    ),
    "edge_probe.rs": (
        [
            "pass_check",
            "extend_edge_check",
            "iter_mut_edge_check",
            "iter_mut_return_check",
            "unwrap_mutate_check",
        ],
        "edge checks: clone-on-pass order/handwritten, extend zero/self, iter_mut break/continue/return, unwrap_or_else outer mutation",
    ),
    "error_probe.rs": (
        ["observe_kind", "observe_conversion", "observe_map_err", "observe_fromkind", "observe_into", "propagate_strerr", "metric_wrapper", "metric_err_wrapper", "radix_hex", "radix_octal_signed", "radix_overflow", "radix_badinput", "radix_u8_wrapper", "radix_maperr_probe", "hex_octal_verbatim", "oct_dec_verbatim"],
        "io error chains",
    ),
    "error_edgeprobe.rs": (
        ["twice_into", "kind_match", "into_ref", "rads", "errm", "unw", "effrad"]
        + [f"w{n}" for n in range(1, 11)]
        + ["shadowed"],
        "error conversions and radix edges",
    ),
    "error_fxprobe.rs": (
        ["effectful_construction", "literal_arms", "effectful_kind_check"],
        "error effects and literals",
    ),
    "vresult_probe.rs": (
        ["observe_transpose", "observe_rl2", "observe_direct", "observe_rl2_fx", "observe_chain", "observe_chain_fx"],
        "Result as value: parameter and associated error types, witness dispatch",
    ),
    "vmethod_probe.rs": (
        ["probe_isok", "probe_iserr", "probe_ok", "probe_err", "probe_unwrap", "stored_concrete"],
        "Result methods is_ok/is_err/ok/err/unwrap on value-world results through instances",
    ),
    "result_positions_probe.rs": (
        ["p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8", "p9", "p10", "p11", "p12", "p13", "p16", "p21", "p22", "p23", "p24", "p25", "p26", "p27", "p28", "p29"],
        "Result stored, reassigned, nested, discarded and propagated outside exits",
    ),
    "cow_text_probe.rs": (
        ["trim", "arg", "len", "bytes"],
        "text methods reached through Cow auto-deref",
    ),
    "cow_probe.rs": (
        ["probe_match", "probe_is_borrowed", "probe_into_owned", "probe_deref", "probe_eq", "probe_clone", "probe_from", "probe_fx"],
        "variant-preserving Cow: match/is_borrowed/into_owned/deref/eq/clone/From",
    ),
    "bytestr_probe.rs": (
        ["probe_direct", "probe_branches", "probe_nonutf8", "probe_empty", "probe_cast", "probe_local", "probe_fx"],
        "byte-string literals: direct/branching lengths/non-UTF8/empty/cast/local/effects",
    ),
    "stored_result_probe.rs": (
        ["probe_store_rewrap", "probe_store_pass", "probe_store_return", "probe_effectful"],
        "concrete Result stored in locals: rewrap/pass/return across the worlds",
    ),
    "bytestr_negprobe.rs": (
        ["probe_user_as_slice", "probe_index_panic"],
        "user inherent as_slice not intercepted; byte-string indexing in range",
    ),
    "chain_probe.rs": (
        ["observe", "observe_mixed", "chained_literal", "observe_fx", "observe_lit", "observe_try", "observe_try_lit"],
        "chained map_err and try_into chains",
    ),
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
        ports = {}
        for probe, (symbols, bodies) in sorted(CASES.items()):
            source = PROBES / probe
            output = Path(tmp.name) / probe.replace(".rs", "")
            ports[probe] = output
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
                continue
            coverage = {
                "loan_probe.rs": (
                    "loan_coverage_test.blood",
                    "namespace baport\n"
                    'test "loan wrappers" {\n'
                    '    assert loan_math_probe(3) >= 0\n'
                    '    assert loan_json_probe(4) >= 0\n'
                    '    assert loan_image_probe(5) >= 0\n    assert loan_failure_probe(6) >= 0\n    assert loan_break_probe(7) >= 0\n    assert loan_return_probe(8) >= 0\n'
                    '    assert loan_graph_probe(9) >= 0\n'
                    '}\n',
                    ROOT / "benchmarks/body_coverage/loan_expected.tsv",
                ),
                "borrow_snapshots_probe.rs": (
                    "borrow_snapshots_coverage_test.blood",
                    "namespace baport\n"
                    'test "borrow snapshots wrappers" {\n'
                    '    assert graph_snapshot_probe(3) >= 0\n'
                    '    assert bst_snapshot_probe(4) >= 0\n'
                    '    assert ternary_snapshot_probe(5) >= 0\n'
                    '    assert minopt_snapshot_probe(6) >= 0\n'
                    '    assert eitheror_snapshot_probe(7) >= 0\n'
                    '    assert image_extensions_probe(8) >= 0\n'
                    '    assert image_mime_probe(80) >= 0\n'
                    '    assert bwt_probe(81) >= 0\n'
                    '    assert json_value_index_probe(9) >= 0\n'
                    '    assert json_reference_probe(10) >= 0\n'
                    '    assert json_stream_probe(11) >= 0\n'
                    '}\n'
                    'test "borrow snapshots generic bodies" {\n'
                    '    let arr: [i32] = [1, 2, 3]\n'
                    '    assert ternary_search<i32>(2, arr).is_some()\n'
                    '    assert match_compare<i32>(3, arr, mut 0, mut 2, true)\n'
                    '    assert min_opt<i32>(Option<i32>.Some(2), Option<i32>.Some(1)).is_some()\n'
                    '    let either: EitherOrBoth<i32, u32> = EitherOrBoth<i32, u32>.Both { field0: 2, field1: 3 }\n'
                    '    assert eitheror__EitherOrBoth_A__B__has_left<i32, u32>(either)\n'
                    '    assert eitheror__EitherOrBoth_A__B__has_right<i32, u32>(either)\n'
                    '    assert eitheror__EitherOrBoth_A__B__is_both<i32, u32>(either)\n'
                    '    let viewed: EitherOrBoth<i32, u32> = eitheror__EitherOrBoth_A__B__as_ref<i32, u32>(either)\n'
                    '    assert match viewed { .Both { field0: a, field1: b } => a == 2 && b == 3, _ => false }\n'
                    '    let reference: Reference<u64> = Reference<u64>.Borrowed { field0: 4 }\n'
                    '    assert jsonsnap__Reference__b___c__T__deref<u64>(reference) == 4\n'
                    '    let value: Value = Value.Array { field0: [Value.Null] }\n'
                    '    assert jsonsnap__Value_get<u64>(value, 0u64).is_some()\n'
                    '    assert _T_index_into<u64>(0, value).is_some()\n'
                    '}\n',
                    ROOT / "benchmarks/body_coverage/borrow_snapshots_expected.tsv",
                ),
                "mir_inline_probe.rs": (
                    "mir_inline_coverage_test.blood",
                    "namespace baport\n"
                    'test "direct generic mir inline bodies" {\n'
                    '    let image = DummyImage {  }\n'
                    '    let pix = Pixels<DummyImage> { image: image, x: 0u32, y: 0u32, width: 2u32, height: 3u32 }\n'
                    '    let hint = Pixels_____I__size_hint<DummyImage>(pix)\n'
                    '    assert hint.0 == 6u64\n'
                    '}\n'
                    'test "mir inline wrappers" {\n'
                    '    assert bearing_probe(3) >= 0\n'
                    '    assert polar_probe(4) >= 0\n'
                    '    assert huffman_order_probe(5) >= 0\n'
                    '    assert gaussian_probe(6) >= 0\n'
                    '    assert gaussian_pdf_probe(7) >= 0\n'
                    '    assert gaussian_kernel_probe(8) >= 0\n'
                    '    assert pixels_size_hint_probe(9) >= 0\n'
                    '    assert limits_probe(10) >= 0\n'
                    '}\n',
                    ROOT / "benchmarks/body_coverage/mir_inline_expected.tsv",
                ),
                "vecrep_probe.rs": (
                    "vecrep_coverage_test.blood",
                    "namespace baport\n"
                    'impl BaTrait_std_default_Default for u64 {\n'
                    '    fn default() -> u64 { 0u64 }\n'
                    '}\n'
                    'test "direct generic vector repetition bodies" {\n'
                    '    let fw = FenwickTree_T__with_capacity<u64>(2u64)\n'
                    '    let a3 = Array3d_T__new<u32>([1u64, 1u64, 1u64])\n'
                    '    assert fw.data.len() == 3u64 && a3.data.len() == 1u64\n'
                    '}\n'
                    'test "vector repetition wrappers" {\n'
                    '    assert fenwick_with_capacity_probe(3) >= 0\n'
                    '    assert histset_new_probe(5) >= 0\n'
                    '    assert array3d_new_probe(6) >= 0\n'
                    '}\n',
                    ROOT / "benchmarks/body_coverage/vecrep_expected.tsv",
                ),
                "qoi_prepare_probe.rs": (
                    "qoi_prepare_coverage_test.blood",
                    "namespace baport\n"
                    'test "direct generic qoi prepare" {\n'
                    '    let dec = QoiDecoder<Empty> { decoder: Decoder<Empty> { header: Header { channels: Channels.Rgb, width: 2u32, height: 3u32 }, marker: () } }\n'
                    '    let result = (try QoiDecoder_R__prepare_image<Empty>(mut dec)).is_ok()\n'
                    '    assert result\n'
                    '}\n'
                    'test "qoi prepare wrapper" { assert qoi_prepare_probe(3) >= 0 }\n',
                    ROOT / "benchmarks/body_coverage/qoi_prepare_expected.tsv",
                ),
                "ziptuple_probe.rs": (
                    "ziptuple_coverage_test.blood",
                    "namespace baport\n"
                    'test "ziptuple wrappers" {\n'
                    '    assert zip2_probe(2) >= 0\n    assert zip3_probe(3) >= 0\n'
                    '    assert zip4_probe(4) >= 0\n    assert zip5_probe(5) >= 0\n'
                    '    assert zip6_probe(6) >= 0\n    assert zip7_probe(7) >= 0\n'
                    '    assert zip8_probe(8) >= 0\n    assert zip9_probe(9) >= 0\n'
                    '    assert zip10_probe(10) >= 0\n    assert zip11_probe(11) >= 0\n'
                    '    assert zip12_probe(12) >= 0\n'
                    '}\n',
                    ROOT / "benchmarks/body_coverage/ziptuple_expected.tsv",
                ),
                "multiunit_probe.rs": (
                    "multiunit_coverage_test.blood",
                    "namespace baport\n"
                    'test "multiunzip wrapper" { assert multiunzip_unit_probe(3) >= 0 }\n',
                    ROOT / "benchmarks/body_coverage/multiunit_expected.tsv",
                ),
                "lca_probe.rs": (
                    "lca_coverage_test.blood",
                    "namespace baport\n"
                    'test "lca wrappers" { assert lca_offline_check(3) >= 0 }\n',
                    ROOT / "benchmarks/body_coverage/lca_offline_new_expected.tsv",
                ),
            }.get(probe)
            if coverage:
                test_name, test_text, expected = coverage
                test_path = output / test_name
                test_path.write_text(test_text)
                result = subprocess.run(
                    [
                        sys.executable,
                        ROOT / "benchmarks/body_test_coverage.py",
                        output / "translation.json",
                        test_path,
                        expected,
                    ],
                    capture_output=True,
                    text=True,
                )
                if result.returncode != 0:
                    failures.append(f"{probe} ({bodies}): {result.stdout.strip()}")

        self.maxDiff = None
        self.assertEqual(failures, [])

        box_port = ports["box_probe.rs"]
        (box_port / "panic_test.blood").write_text("""
namespace baport
test "veb insert out of range" {
    insert_out_of_range()
}
""")
        blood = subprocess.run(
            ["blood", "test"], cwd=box_port, text=True, capture_output=True, timeout=30
        )
        self.assertNotEqual(blood.returncode, 0)
        self.assertIn("assertion_failed", blood.stdout + blood.stderr)
        self.assertIn("failed=1", blood.stdout + blood.stderr)

        oracle = Path(tmp.name) / "veb_panic_oracle.rs"
        probe_path = str(PROBES / "box_probe.rs")
        oracle.write_text(
            'mod oracle {\n'
            f'    include!("{probe_path}");\n'
            '    pub fn run() { veb::insert_out_of_range() }\n'
            '}\n'
            'fn main() { oracle::run() }\n'
        )
        binary = Path(tmp.name) / "veb_panic_oracle"
        subprocess.run(
            ["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle, "-o", binary],
            check=True,
            capture_output=True,
        )
        rust = subprocess.run([binary], text=True, capture_output=True)
        self.assertNotEqual(rust.returncode, 0)
        self.assertIn("assertion failed: value < self.size", rust.stderr)

    def test_hash_negative_probes_stay_todo(self):
        # Forms that must remain TODO: iteration order of hash containers is
        # observable through `for` and Blood cannot reproduce it; custom
        # hashers and the entry API are not modelled.
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        output = Path(tmp.name) / "neg"
        result = subprocess.run(
            [*CLI, PROBES / "hash_negative.rs", output],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0)
        report = json.loads((output / "translation.json").read_text())
        todos = {f["name"]: f["todo"] or "" for f in report["functions"]}
        self.assertIn("with_hasher", todos["custom_hasher"])
        self.assertEqual(todos["custom_key"], "hash container key")
        self.assertTrue(todos["iterate_map"])
        self.assertTrue(todos["entry_api"])
        self.assertTrue(todos["struct_key"])
        self.assertTrue(todos["copied_cell_like"])
        self.assertTrue(todos["index_noncloneable"])
        self.assertTrue(todos["map_equality_custom"])
        self.assertIn("handwritten Clone", todos["cloned_custom"])

    def test_trans_negative_probes_stay_todo(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        output = Path(tmp.name) / "neg"
        result = subprocess.run(
            [*CLI, PROBES / "trans_negprobe.rs", output],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        report = json.loads((output / "translation.json").read_text())
        untranslated = [
            f["name"] for f in report["functions"] if not f.get("todo")
        ]
        self.assertEqual(untranslated, [], "non-dispatch float methods must stay TODO")

    def test_case_negative_probes_stay_todo(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        output = Path(tmp.name) / "neg"
        result = subprocess.run(
            [*CLI, PROBES / "case_negprobe.rs", output],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        report = json.loads((output / "translation.json").read_text())
        untranslated = [
            f["name"] for f in report["functions"] if not f.get("todo")
        ]
        self.assertEqual(untranslated, [], "char casing must stay TODO")

    def test_vresult_trait_type_parameter_error(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        output = Path(tmp.name) / "neg"
        result = subprocess.run(
            [*CLI, PROBES / "vresult_negprobe.rs", output],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        report = json.loads((output / "translation.json").read_text())
        by_name = {f["name"]: f for f in report["functions"]}
        self.assertIn("chain_param", by_name)
        self.assertIsNone(by_name["chain_param"].get("todo"))
        (output / "witness_test.blood").write_text("""namespace baport
impl BaTrait_SrcE<BaError0> for S {
    fn go_E(mut arg0: Self, move arg1: u32) -> std.Result<u32, BaError0> {
        arg0.count += 1
        if (arg1 % 2) == 0 { std.Result<u32, BaError0>.Err(BaError0 { value: "even" }) } else { std.Result<u32, BaError0>.Ok(arg1) }
    }
}
test "trait parameter result error" {
    let s0 = S { count: 0 }
    assert match chain_param<S, BaError0>(move s0, 3) { .Ok(v) => v == 3, .Err(_) => false }
    let s1 = S { count: 0 }
    assert match chain_param<S, BaError0>(move s1, 2) { .Ok(_) => false, .Err(e) => e.value == "even" }
}
""")
        test = subprocess.run(
            ["blood", "test", "witness_test.blood"], cwd=output, capture_output=True, text=True
        )
        self.assertEqual(test.returncode, 0, test.stdout + test.stderr)

    def test_error_negative_probes_stay_todo(self):
        # io::Error::new with a non-text payload cannot capture the Display
        # chain exactly; nested enum-variant destructuring in error position
        # is unsupported. Both must stay TODO.
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        output = Path(tmp.name) / "neg"
        result = subprocess.run(
            [*CLI, PROBES / "error_negprobe.rs", output],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        report = json.loads((output / "translation.json").read_text())
        by_name = {f["name"]: f for f in report["functions"]}
        for name in ("payload_error", "nested_destructure", "parse_payload_read", "parse_fnpath"):
            self.assertIn(name, by_name)
            self.assertTrue(by_name[name].get("todo"), f"{name} must stay TODO")

    def test_chain_negative_probes_stay_todo(self):
        # A try_into chain conversion reading the unobservable TryFromIntError
        # payload, or a function path as the first conversion, must stay TODO.
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        output = Path(tmp.name) / "neg"
        result = subprocess.run(
            [*CLI, PROBES / "chain_negprobe.rs", output],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        report = json.loads((output / "translation.json").read_text())
        by_name = {f["name"]: f for f in report["functions"]}
        for name in ("conv_reads", "conv_fnpath_first"):
            self.assertIn(name, by_name)
            self.assertTrue(by_name[name].get("todo"), f"{name} must stay TODO")

    def test_text_negative_probes_stay_todo(self):
        # Forms that must remain TODO: native Blood equality ignores
        # user impls, so handwritten PartialEq elements cannot use contains; non-scalar and
        # wide elements are outside the reverse/contains copy gates; char
        # patterns and slice split_at are different machinery.
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        output = Path(tmp.name) / "neg"
        result = subprocess.run(
            [*CLI, PROBES / "text_negative.rs", output],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0)
        report = json.loads((output / "translation.json").read_text())
        todos = {f["name"]: f["todo"] or "" for f in report["functions"]}
        self.assertTrue(todos["contains_handwritten"])
        self.assertTrue(todos["reverse_struct"])
        self.assertTrue(todos["reverse_wide"])
        # find_char translates now: a char pattern is exactly its UTF-8 substring search.
        self.assertFalse(todos["find_char"])
        self.assertFalse(todos["split_at_slice"])

    def test_missing_map_index_traps(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        output = Path(tmp.name) / "index"
        subprocess.run(
            [*CLI, PROBES / "panicidx_probe.rs", output],
            check=True,
            capture_output=True,
        )
        (output / "index_test.blood").write_text(
            "namespace baport\n"
            'test "present" { assert index_trap_probe(2) == 21 }\n'
            'test "missing" { assert index_trap_probe(1) >= 0 }\n'
        )
        result = subprocess.run(
            ["blood", "test"], cwd=output, capture_output=True, text=True
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=1 failed=1", result.stdout + result.stderr)


    def test_bwt_invalid_index_panics_like_rust(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        output = Path(tmp.name) / "bwt"
        subprocess.run(
            [*CLI, PROBES / "borrow_snapshots_probe.rs", output],
            check=True,
            capture_output=True,
        )
        (output / "bwt_test.blood").write_text(
            "namespace baport\n"
            'test "invalid inverse index" { bwt_invalid_index_probe() }\n'
        )
        blood = subprocess.run(
            ["blood", "test"], cwd=output, capture_output=True, text=True, timeout=30
        )
        self.assertNotEqual(blood.returncode, 0)
        self.assertIn("failed=1", blood.stdout + blood.stderr)

        oracle = Path(tmp.name) / "bwt_panic_oracle.rs"
        probe = (PROBES / "borrow_snapshots_probe.rs").read_text()
        probe = "\n".join(
            line for line in probe.splitlines() if not line.startswith("//!")
        )
        oracle.write_text(probe + "\nfn main() { bwt_invalid_index_probe() }\n")
        binary = Path(tmp.name) / "bwt_panic_oracle"
        subprocess.run(
            ["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle, "-o", binary],
            check=True,
            capture_output=True,
        )
        rust = subprocess.run([binary], text=True, capture_output=True)
        self.assertNotEqual(rust.returncode, 0)
        self.assertIn("index out of bounds", rust.stderr)


if __name__ == "__main__":
    unittest.main()
