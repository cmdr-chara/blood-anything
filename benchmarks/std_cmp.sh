#!/bin/sh
# Regenerate and verify the std/core method comparison probes in benchmarks/std_cmp/.
#
# Each probe pairs a VERBATIM extraction from the pinned sources with a
# hand-written numeric wrapper (build inputs from a seed, call the original,
# checksum the result). `ba.py translate --verify --edges` compiles the very
# same probe with rustc as the oracle and compares Blood output bitwise, so a
# probe listed as verified is a runtime Rust/Blood comparison of the original
# body. Wrappers are scaffolding, never part of the compared body.
#
# usage: benchmarks/std_cmp.sh [clones-dir] [work-dir]
#   clones-dir: pinned checkouts (default /home/ubuntu/clones)
#   work-dir:   verification outputs (default /tmp/std-cmp)
#
# Verbatim extraction map (file -> pinned source):
#   chacha_probe.rs     Rust/src/ciphers/chacha.rs        macro quarter_round + pub fn chacha20
#   salsa_probe.rs      Rust/src/ciphers/salsa.rs         macro quarter_round + pub fn salsa20
#   shiftrows_probe.rs  Rust/src/ciphers/aes.rs           type aliases, enum AesMode, fn shift_rows
#   factors_probe.rs    Rust/src/math/factors.rs          pub fn factors
#   permute_probe.rs    Rust/src/backtracking/permutations.rs  pub fn permute + fn generate
#   kosaraju_probe.rs   Rust/src/graph/kosaraju.rs        everything before #[cfg(test)]
#   tarjan_probe.rs     Rust/src/graph/tarjans_ssc.rs     everything before #[cfg(test)]
#   scc_probe.rs        Rust/src/graph/strongly_connected_components.rs  idem
#   dsu_probe.rs        Rust/src/graph/disjoint_set_union.rs             idem
#   lca_probe.rs        Rust/src/graph/disjoint_set_union.rs + lowest_common_ancestor.rs
#                       (verbatim, minus `use super::DisjointSetUnion;`)
#   vigenere_probe.rs   Rust/src/ciphers/vigenere.rs      pub fn vigenere
#   serde_probe.rs      json/src/value/ser.rs             fn serialize_tuple_variant /
#                       serialize_struct_variant verbatim bodies in a minimal faithful
#                       scaffold: the real serde_json types (Map<String, Value>, Value)
#                       cannot compile outside the crate, so Vec<String> fields stand in;
#                       the compared logic (String::from(variant), constructor, len) is exact.
#   bresenham_probe.rs  imageproc/src/drawing/line.rs     struct BresenhamLineIter + impl new
#   subslice_probe.rs   hand-shaped shapes: v[a..b]/v[..b]/v[a..] copy_from_slice,
#                       subslice sort, sort_unstable, sort of &str, fill, slice::swap
#   sha1schedule_probe.rs  Rust/src/hashing/sha1.rs         fn schedule verbatim
#   grundy_probe.rs     Rust/src/math/sprague_grundy_theorem.rs  calculate_grundy_number verbatim
#   dutch_probe.rs      Rust/src/sorting/dutch_national_flag_sort.rs  verbatim incl. Colors
#   sha2_probe.rs       Rust/src/hashing/sha2.rs          SHA-256/224 section verbatim (consts,
#                                                       pad, compress, hash, sha256, sha224)
#   md5_probe.rs        Rust/src/hashing/md5.rs           consts + md5 verbatim (fmt parts dropped)
#   clone_probe.rs      hand-shaped: derived Clone struct, handwritten Clone impl, Vec clone
#   unwrap_or_else_probe.rs  hand-shaped: fallible fn + unwrap_or_else inline closure
#   sha512_probe.rs     Rust/src/hashing/sha2.rs          const K64 + fn sha512_compress verbatim
#   sha1_probe.rs       Rust/src/hashing/sha1.rs          consts + fn pad + fn parse_block verbatim
#   aes_probe.rs        Rust/src/ciphers/aes.rs           type aliases, SBOX/INV_SBOX, enum AesMode,
#                                                       fn sub_word/sub_bytes/bytes_to_word/
#                                                       word_to_bytes/rot_word verbatim
#   bmp_header_probe.rs image/src/codecs/bmp/decoder.rs  ParsedBitfields, ParsedIccProfile and
#                                                       BmpDecoder::get_palette verbatim; the palette owner is a
#                                                       field-identical scaffold because the real decoder has I/O state
#   tga_probe.rs        image/src/codecs/tga/decoder.rs   fn expand_rgb15_to_rgb24 verbatim
#   gif_blend_probe.rs  image/src/codecs/gif.rs           fn blend_and_dispose_pixel verbatim;
#                                                       scaffold Rgba tuple struct and DisposalMethod
#                       enum mirror the crate definitions field-by-field/variant-by-variant
#   bits_probe.rs       imageproc/src/image_hash/bits.rs  struct Bits64 + impl verbatim
#                                                       (pub(super) widened to pub: private visibility
#                                                       is not part of the compared body)
#   minmax_probe.rs     itertools/src/minmax.rs           enum MinMaxResult + impl into_option verbatim
#   intersperse_probe.rs  itertools/src/intersperse.rs    trait + struct + impl generate verbatim
#   text_probe.rs       hand-shaped: slice/Vec/array reverse, contains on scalars,
#                       str::find byte index, str::split_at + is_char_boundary
#   text2_probe.rs      Rust crate verbatim: avl_tree.rs height/balance_factor/
#                       update_height/child, binary_search_tree.rs minimum/maximum,
#                       treap.rs priority/child, longest_common_subsequence.rs trio.
#                       Scaffold: type parameters instantiated at u64, same field layout
#   text3_probe.rs      image verbatim: hdr/decoder.rs split_at_first, bmp/decoder.rs
#                       get_palette (scaffold: palette-holder struct, same field shape);
#                       imageproc verbatim: seam_carving.rs VerticalSeam/VerticalSeams
#                       get_seam/to_vec. Zero-delta walk keeps x in bounds: inputs that
#                       step outside panic identically in both languages and are compared
#                       per-seed instead (see panic_split_probe.rs)
#   asref_probe.rs      hand-shaped: Option::as_ref chains on non-Copy payloads
#   panic_split_probe.rs hand-shaped: str::split_at out-of-boundary cut — compared
#                       per-seed against the rustc oracle: exit 101 on the same inputs,
#                       values bitwise elsewhere (seeds 0-7, run log in the delivery)
#   text_negative.rs    negative probes: handwritten-PartialEq elements, non-scalar and
#                       wide elements for reverse/contains, char-pattern find, slice
#                       split_at — every one must stay TODO
#   hash_probe.rs       Rust crate verbatim bodies unlocked by HashMap/HashSet support:
#                       src/string/boyer_moore_search.rs build_bad_char_table/calc_match_shift/
#                       calc_mismatch_shift/boyer_moore_search; src/string/isomorphism.rs
#                       is_isomorphic/check_mapping; src/general/two_sum.rs two_sum;
#                       src/math/baby_step_giant_step.rs baby_step_giant_step (+ greatest_common_divisor_stein
#                       verbatim from src/math/greatest_common_divisor.rs); src/ciphers/trifid.rs
#                       encrypt_part (type alias inlined); src/dynamic_programming/task_assignment.rs
#                       count_ways_until; src/graph/decremental_connectivity.rs connected over a
#                       scaffold struct with the same field shape; src/data_structures/graph.rs
#                       DirectedGraph/UndirectedGraph trait impl ctors and accessors verbatim.
#                       Numeric wrappers are scaffolding outside the compared bodies.
#   hash_negative.rs    hand-shaped negative probes: custom hasher, map iteration order,
#                       entry API must stay TODO.
#   hash2_probe.rs      hand-shaped: hash indexing with trap on missing key
#                       (panic path compared manually: exit 101 in both languages
#                       on the same inputs, values bitwise on present keys),
#                       Option<&T>::copied/cloned as identity, HashMap ==/clone
#   hash3_probe.rs      Rust/src/greedy/stable_matching.rs woman_prefers_new_man verbatim;
#                       Rust/src/compression/huffman_encoding.rs enum HuffmanNode +
#                       generate_codes verbatim; Rust/src/string/autocomplete_using_trie.rs
#                       Trie/Autocomplete ctors verbatim; imageproc/src/union_find.rs
#                       trees verbatim over scaffold root() with safe indexing
#                       (get_unchecked in-bounds is exact indexing, assert guards the rest)
#   hash_negative.rs    hand-shaped negative probes: custom hasher, map iteration,
#                       entry API, custom key equality, interior-mutability values must stay TODO
#   imagebuffer_probe.rs  image/src/images/buffer.rs      impl Clone verbatim over scaffold
#                       Pixel/CicpRgb/ImageBuffer with identical field names and shapes
#   box_probe.rs        Rust compression/data-structures/general/machine-learning/sorting
#                       owned-Box constructors, accessors, traversals and mutation/writeback
#                       bodies verbatim, including AVL/BST/Treap accessors and VEB
#                       insert/succ/pred/Iterator::next; generic recursive scaffolding is
#                       monomorphized to u32 because Blood 0.0.19 cannot build concrete
#                       instances of generic recursive types, while every compared function
#                       body remains verbatim
#   tuple_shift_probe.rs  itertools/src/tuple_impl.rs left_shift_push macro expansions
#                       verbatim for widths 2..12, instantiated at u64 for numeric verification
#   pixel_views_probe.rs  image/src/color.rs channels_mut/index_mut bodies verbatim over
#                       field-identical Luma/LumaA/Rgb/Rgba scaffolds
#   unit_views_probe.rs   Rust/src/math/matrix_ops.rs Matrix IndexMut verbatim with its
#                       trait/struct context; image bmp get_row_mut verbatim
#   json_borrow_probe.rs  json/src/value/mod.rs Value::take verbatim over a variant-faithful
#                       scaffold; both deserialize_ignored_any bodies verbatim over local
#                       Visitor/Deserializer scaffolds
#   edge_probe.rs       hand-shaped edge checks: clone-on-pass ordering and handwritten
#                       Clone non-invocation, extend_from_slice zero-length and cloned-source,
#                       iter_mut().enumerate() on Vec with break/continue/return,
#                       unwrap_or_else closure mutating an outer variable
#   multiprod_probe.rs  itertools multi_product MultiProductIter::new verbatim: TRANSLATES
#                       but is not runtime-compared, because instantiating it needs iterator
#                       values, which stay out of scope by design
#
# Not compared, with reasons:
#   - MultiProductIter::new: see multiprod_probe.rs above.
#   - Rows::clone (image): clones a ChunksExact iterator field; iterators as values
#     are out of scope, so no probe can exercise the body.
#
# Scaffolding deviations from the crate context, all outside the compared bodies:
#   - salsa probe renames nothing: each cipher probe is a separate file so the
#     macro name quarter_round stays verbatim in both.
#   - lca wrapper builds LowestCommonAncestorOffline field-by-field because the
#     constructor uses vec![vec![]; n] (Clone repeat), and sorts answers with an
#     insertion sort instead of sort_unstable_by_key (closures): the constructor
#     and sorting are not among the compared bodies.
#   - serde probe: see above.
set -eu
clones=${1:-/home/ubuntu/clones}
work=${2:-/tmp/std-cmp}
repo=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$work"
export PATH="/home/ubuntu/blood-tools:$PATH"
export LD_LIBRARY_PATH=/home/ubuntu/jemalloc53lib
export BLOOD_CC=/home/ubuntu/clang-lld
status=0
for probe in "$repo"/benchmarks/std_cmp/*_probe.rs; do
  name=$(basename "$probe" .rs)
  # trans_probe.rs — block B (transcendentals via BaFfi extern service):
  #   verbatim pre-test sections of Rust/src/math/{cross_entropy_loss,kl_divergence_loss,
  #   negative_log_likelihood,peak_signal_to_noise_ratio}.rs, navigation/{haversine,rhumbline}.rs,
  #   machine_learning/naive_bayes.rs (incl. ClassStatistics); function extractions of
  #   get_prime_limit (math/faster_perfect_numbers.rs), calculate_entropy
  #   (machine_learning/decision_tree.rs), index_of_rightmost_set_bit_log
  #   (bit_manipulation/rightmost_set_bit.rs); verbatim imageproc Rotation struct+impl
  #   with visibility widened to pub; verbatim sorting/intro_sort.rs monomorphized at
  #   u64 as documented scaffold. Wrappers exercise each chain end-to-end with numeric
  #   seeds; train_naive_bayes uses iterator patterns outside this block so the
  #   bayes model is hand-built while predict_naive_bayes/gaussian_log_pdf are
  #   compared verbatim. trans_fxprobe.rs probes receivers/arguments with side
  #   effects and unsuffixed literals; trans_negprobe.rs asserts the non-dispatch float methods (hypot/exp_m1/ln_1p/log-with-base) stay TODO.
  #   Bitwise exactness of the BaFfi/libm path was established against the system
  #   libm on 373 inputs x 7 functions incl. +-0.0, subnormals and extremes.
  # case_probe*.rs — block C (Unicode casing): the blood implementation uses
  #   tables generated from the pinned toolchain's own std (every scalar value
  #   mapped with char::to_uppercase/to_lowercase; cased/case-ignorable from the
  #   same unstable char APIs std uses for final sigma). Before driver integration
  #   the implementation was verified byte-identical to Rust std over ALL valid
  #   Unicode scalar values (lengths + polynomial hashes) plus a 15-case final-sigma
  #   context battery; that harness is preserved in benchmarks/case_tables_test/.
  #   case_probe.rs: hand-shaped upper/lower/sigma-context/effect probes.
  #   case_probe2.rs: verbatim pre-test extractions of ciphers/{rot13,vernam}.rs,
  #   conversions/time.rs, conversions/roman_numerals.rs, dynamic_programming/
  #   smith_waterman.rs. case_probe3.rs: verbatim pre-test extractions of
  #   conversions/{pressure,weight,order_of_magnitude_conversion}.rs with duplicate
  #   use-statements merged. char casing stays TODO (case_negprobe.rs).
  # f32_probe.rs — f32 transcendentals via the single-precision libm symbols
  #   (sinf, cosf, ...): verified bitwise against Rust std over 17,410 oracle
  #   comparisons (edge inputs, debug and release) before integration.
  #   Verbatim extractions: sinc/lanczos/lanczos3_kernel from
  #   image/src/imageops/sample.rs (visibility widened; consts path qualified
  #   with std:: — same constant, not part of the compared arithmetic),
  #   gaussian_weight from imageproc/src/filter/bilateral.rs,
  #   Projection::rotate from imageproc/src/geometric_transformations.rs with a
  #   field-identical Projection/TransformationClass scaffold.
  #   f32_shapeprobe.rs: hand-shaped sin/sin_cos/atan2/ln forms.
  #   Effect and literal probes cover receiver/argument side effects and
  #   unsuffixed literals per the standing rule.
  # error_probe.rs — error chains: verbatim extraction of
  #   Rust/src/conversions/order_of_magnitude_conversion.rs before #[cfg(test)]
  #   (MetricLengthUnit, handwritten FromStr impl, convert_metric_length,
  #   metric_length_conversion with map_err+? on String errors); wrappers hash
  #   success bits (to_bits) and error text length+bytes. Hand-shaped io error
  #   chains: same-type and cross-type ? propagation through a handwritten
  #   From impl, map_err with closure, ErrorKind.into(), Result::err+into,
  #   str errors; observers compare kind equality branches and Display text
  #   lengths bitwise. error_fxprobe.rs: effectful kind arguments/receivers
  #   (exactly-once evaluation) and unsuffixed literals. error_negprobe.rs
  #   documents forms that must stay TODO: non-text io error payloads and
  #   nested enum-variant destructuring in error position.
  # multiprod documents a body that translates but cannot be runtime-compared
  # (instantiating it needs iterator values, out of scope by design).
  if [ "$name" = multiprod_probe ]; then
    out="$work/$name-out"
    rm -rf "$out"
    if python3 "$repo/skills/blood-anything/scripts/ba.py" translate "$probe" "$out" --rustc >/dev/null 2>&1       && python3 - "$out" <<'EOF'
import json, sys
d = json.load(open(sys.argv[1] + '/translation.json'))
new = [f for f in d.get('functions', []) if f['name'] == 'MultiProductIter_I__new']
assert new and not new[0].get('todo'), 'MultiProductIter::new must stay translated'
print('multiprod_probe: translates (not runtime-compared, see header)')
EOF
    then
      continue
    else
      echo "multiprod_probe: TRANSLATION CHECK FAILED"
      status=1
      continue
    fi
  fi
  out="$work/$name-out"
  rm -rf "$out"
  if python3 "$repo/skills/blood-anything/scripts/ba.py" translate "$probe" "$out" --rustc --verify --edges --count 40 >/dev/null 2>&1; then
    python3 - "$out" "$name" <<'EOF'
import json, sys
d = json.load(open(sys.argv[1] + '/translation.json'))
verified = d.get('verified_symbols') or []
todos = {f['name']: f.get('todo') for f in d.get('functions', []) if f.get('todo')}
print(f"{sys.argv[2]}: verified={verified}" + (f" TODOS={todos}" if todos else ""))
EOF
  else
    echo "$name: VERIFY FAILED"
    status=1
  fi
done
exit $status
