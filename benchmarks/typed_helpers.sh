#!/bin/sh
# Run from the repository root with the pinned checkouts and an oracle crate.
set -eu
src=$1
probe=$2
mkdir -p "$probe/src"
cp benchmarks/typed_generics.rs "$probe/src/main.rs"
cp benchmarks/typed_external.rs "$probe/src/"
{
  echo 'pub mod black_white_original {'
  echo 'use image::{Luma, LumaA, Rgb, Rgba};'
  sed -n '45,96p' "$src/imageproc/src/definitions.rs"
  echo '}'
  sed -n '449,487p' "$src/imageproc/src/corners.rs" | sed 's/^fn /pub fn /'
} > "$probe/src/external_imageproc.rs"
{
  echo 'use num_bigint::BigUint;'
  echo 'use std::num::Wrapping as W;'
  echo 'use std::num::ParseIntError;'
  sed -n '9,20p;35,39p' "$src/Rust/src/conversions/ipv4_conversion.rs"
  echo 'pub fn divide_u64(n: u64) -> (std::num::Wrapping<u32>, std::num::Wrapping<u32>) {'
  sed -n '49p' "$src/Rust/src/ciphers/tea.rs"
  echo '}'
  sed -n '26,28p' "$src/Rust/src/math/bell_numbers.rs"
  echo 'impl MemTable {'
  sed -n '31,33p;49,51p' "$src/Rust/src/math/bell_numbers.rs"
  echo '}'
  echo 'use std::rc::Rc;'
  echo '#[derive(Debug)]'
  sed -n '/^struct CustomFiniteField {/,/^fn is_residue(/{ /^fn is_residue(/!p; }' "$src/Rust/src/math/quadratic_residue.rs"
  echo 'pub mod original_merge {'
  sed -n '/^fn merge</,/^}/p' "$src/Rust/src/sorting/merge_sort.rs" | sed 's/^fn /pub fn /'
  echo '}'
  echo 'pub mod original_tim {'
  sed -n '/^fn merge</,/^}/p' "$src/Rust/src/sorting/tim_sort.rs" | sed 's/^fn /pub fn /'
  echo '}'
  echo 'pub mod original_naive {'
  echo 'use std::fmt::Debug;'
  sed -n '/^fn permute_recurse</,/^}/p' "$src/Rust/src/general/permutations/naive.rs" | sed 's/^fn /pub fn /'
  echo '}'
} > "$probe/src/external_rust.rs"
{
  echo 'pub mod resize_original {'
  echo 'use image::imageops::FilterType;'
  echo 'use pic_scale_safe::ResamplingFunction;'
  sed -n '95,103p' "$src/image/src/imageops/resize.rs" | sed 's/^fn/pub fn/'
  echo '}'
  echo 'pub mod avif_original {'
  sed -n '31,48p' "$src/image/src/codecs/avif/encoder.rs" | sed 's/    fn to_ravif/    pub fn to_ravif/'
  echo '}'
  echo 'pub mod gif_original {'
  sed -n '444,460p' "$src/image/src/codecs/gif.rs" | sed 's/    pub(crate) fn to_gif_enum/    pub fn to_gif_enum/'
  echo '}'
  echo 'pub mod jpeg_original {'
  sed -n '12,24p;32,99p' "$src/image/src/codecs/jpeg/encoder.rs" | sed 's/    fn to_encoder_repr/    pub fn to_encoder_repr/'
  echo '}'
  echo 'pub mod moxcms_original {'
  cicp="$src/image/src/metadata/cicp.rs"
  echo '#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]'
  awk '/^pub enum CicpColorPrimaries \{/{emit=1} emit{print} emit&&/^}/{exit}' "$cicp"
  echo 'impl CicpColorPrimaries {'
  sed -n '447,464p' "$src/image/src/metadata/moxcms.rs" | sed 's/    fn to_moxcms/    pub fn to_moxcms/'
  echo '}'
  echo '#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]'
  awk '/^pub enum CicpTransferCharacteristics \{/{emit=1} emit{print} emit&&/^}/{exit}' "$cicp"
  echo 'impl CicpTransferCharacteristics {'
  sed -n '468,490p' "$src/image/src/metadata/moxcms.rs" | sed 's/    fn to_moxcms/    pub fn to_moxcms/'
  echo '}'
  echo '#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]'
  awk '/^pub enum CicpMatrixCoefficients \{/{emit=1} emit{print} emit&&/^}/{exit}' "$cicp"
  echo 'impl CicpMatrixCoefficients {'
  sed -n '494,516p' "$src/image/src/metadata/moxcms.rs" | sed 's/    fn to_moxcms/    pub fn to_moxcms/'
  echo '}'
  echo 'pub struct ColorProfile { pub rgb: moxcms::ColorProfile }'
  sed -n '230,236p' "$src/image/src/traits.rs"
  echo 'impl ColorProfile {'
  sed -n '388,395p' "$src/image/src/metadata/moxcms.rs" | sed 's/    fn map_layout/    pub fn map_layout/'
  echo '}'
  echo '}'
  echo 'pub mod reader_original {'
  echo 'use image::{ImageFormat, Limits, ImageError, ImageResult};'
  echo 'use image::error::{ImageFormatHint, UnsupportedError, UnsupportedErrorKind};'
  echo 'use std::ffi::OsString;'
  sed -n '19,28p' "$src/image/src/io/image_reader_type.rs"
  sed -n '30,34p' "$src/image/src/io/image_reader_type.rs" | sed 's/^enum Format/pub enum Format/'
  echo 'pub struct ImageReaderOptions<R> {'
  echo '    pub inner: R,'
  echo '    pub format: Option<Format>,'
  echo '    pub limits: Limits,'
  echo '    pub spec_compliance: SpecCompliance,'
  echo '}'
  echo 'impl<R> ImageReaderOptions<R> {'
  sed -n '138,169p' "$src/image/src/io/image_reader_type.rs"
  sed -n '344,351p' "$src/image/src/io/image_reader_type.rs" | sed 's/    fn require_format/    pub fn require_format/'
  echo '}'
  echo '}'
  echo 'pub mod dimensions_original {'
  echo 'use image::{ImageFormat, ImageError, ImageResult};'
  echo 'use image::error::{ParameterError, ParameterErrorKind, UnsupportedError, UnsupportedErrorKind};'
  sed -n '742,766p' "$src/image/src/codecs/bmp/decoder.rs" | sed 's/^fn check_for_overflow/pub fn check_for_overflow/'
  echo 'pub struct Encoder;'
  echo 'impl Encoder {'
  sed -n '592,605p' "$src/image/src/codecs/gif.rs" | sed 's/    fn gif_dimensions/    pub fn gif_dimensions/'
  echo '}'
  echo '}'
} > "$probe/src/external_image.rs"
{ sed -n '15p;101,211p' "$src/itertools/src/merge_join.rs"; } | sed 's/size_hint::add/crate::size_hint::add/g' > "$probe/src/external_itertools_merge.rs"
{
  echo 'pub mod multi_product_original {'
  sed -n '72,94p' "$src/itertools/src/adaptors/multi_product.rs" | sed 's/^struct MultiProductIter/pub struct MultiProductIter/; s/^    fn new/    pub fn new/; s/^    iter:/    pub iter:/; s/^    iter_orig:/    pub iter_orig:/'
  echo '}'
  echo 'pub mod intersperse_original {'
  sed -n '4,15p' "$src/itertools/src/intersperse.rs" | sed 's/^trait IntersperseElement/pub trait IntersperseElement/; s/^struct IntersperseElementSimple/pub struct IntersperseElementSimple/; s/pub struct IntersperseElementSimple<Item>(Item)/pub struct IntersperseElementSimple<Item>(pub Item)/'
  echo '}'
  echo 'pub mod tuplebuffer_original {'
  echo 'use itertools::traits::HomogeneousTuple;'
  echo 'use std::iter::Fuse;'
  sed -n '19,39p' "$src/itertools/src/tuple_impl.rs" | sed 's/^pub struct TupleBuffer/pub struct TupleBuffer/; s/^    cur:/    pub cur:/; s/^    buf:/    pub buf:/; s/^    fn new/    pub fn new/'
  sed -n '/^pub struct Tuples<I, T>/,/^}/p' "$src/itertools/src/tuple_impl.rs" | sed 's/^    iter:/    pub iter:/; s/^    buf:/    pub buf:/'
  sed -n '/^impl<I, T> Tuples<I, T>/,/^}/p' "$src/itertools/src/tuple_impl.rs"
  echo '}'
} > "$probe/src/missing_itertools.rs"
{
  echo 'pub mod thumbnail_original {'
  echo 'use image::Primitive;'
  echo 'use num::Zero;'
  echo 'pub trait Enlargeable { type Larger: Copy + Zero; }'
  echo 'impl Enlargeable for u8 { type Larger = u32; }'
  echo 'impl Enlargeable for u16 { type Larger = u32; }'
  echo 'const MAX_CHANNEL: usize = 4;'
  sed -n '565,570p' "$src/image/src/imageops/sample.rs" | sed 's/S::Larger/<S as Enlargeable>::Larger/g; s/^struct ThumbnailSum/pub struct ThumbnailSum/; s/(\[<S as Enlargeable>::Larger;/(pub [<S as Enlargeable>::Larger;/; s/^    fn zeroed/    pub fn zeroed/'
  echo '}'
  echo '}'
} > "$probe/src/missing_image_thumbnail.rs"
{
  echo 'pub mod imageproc_missing_original {'
  echo 'use imageproc::drawing::Canvas;'
  echo 'use imageproc::image::GenericImage;'
  sed -n '77,85p' "$src/imageproc/src/drawing/line.rs" | sed 's/^fn /pub fn /'
  sed -n '487,489p' "$src/imageproc/src/utils.rs" | sed 's/^fn /pub fn /'
  sed -n '47,56p' "$src/imageproc/src/drawing/mod.rs" | sed 's/^fn /pub fn /'
  echo '}'
  echo 'pub mod distance_original {'
  sed -n '257,284p' "$src/imageproc/src/distance_transform.rs" | sed 's/^struct LowerEnvelope/pub struct LowerEnvelope/; s/^    locations:/    pub locations:/; s/^    boundaries:/    pub boundaries:/; s/^    fn new/    pub fn new/; s/^trait Sink/pub trait Sink/; s/^trait Source/pub trait Source/'
  sed -n '320,336p' "$src/imageproc/src/distance_transform.rs"
  echo 'impl Sink for Vec<f64> {'
  sed -n '558,563p' "$src/imageproc/src/distance_transform.rs"
  echo '}'
  sed -n '353,421p' "$src/imageproc/src/distance_transform.rs" | sed 's/^fn distance_transform_1d_mut/pub fn distance_transform_1d_mut/'
  sed -n '424,438p' "$src/imageproc/src/distance_transform.rs" | sed 's/^fn intersection/pub fn intersection/'
  echo '}'
  echo 'pub mod point_distance_original {'
  cat "$src/imageproc/src/point.rs" | sed 's/pub(crate)/pub/g'
  echo '}'
{
  echo 'pub mod invert_original {'
  echo 'use image::{Luma, LumaA, Primitive, Rgb, Rgba};'
  sed -n '949,997p' "$src/image/src/color.rs"
  echo '}'
  echo 'pub mod gif_inner_original {'
  sed -n '/^        fn inner_dimensions(/,/^        }/p' "$src/image/src/codecs/gif.rs" | sed 's/^        fn/    pub fn/; s/^    }/}/'
  echo '}'
  echo 'pub mod cicp_original {'
  echo 'use image::Primitive;'
  echo '#[derive(Clone, Copy, Debug)]'
  echo 'pub enum LayoutWithColor { Rgb, Rgba, Luma, LumaAlpha }'
  echo 'impl LayoutWithColor {'
  sed -n '/^        pub(crate) fn channels(/,/^        }/p' "$src/image/src/traits.rs" | sed 's/^        pub(crate) fn/    pub fn/; s/^    }/}/'
  echo '}'
  echo 'pub struct CicpRgbCopy;'
  echo 'impl CicpRgbCopy {'
  sed -n '/^    fn create_output</,/^    }/p' "$src/image/src/metadata/cicp.rs" | sed 's/^    fn/    pub fn/'
  echo '}'
  echo '}'
} > "$probe/src/missing_image.rs"
} > "$probe/src/missing_imageproc.rs"
{
  echo 'pub mod sparse_original {'
  sed -n '87,117p' "$src/Rust/src/data_structures/range_minimum_query.rs" | sed 's/^fn build_sparse_table/pub fn build_sparse_table/'
  echo '}'
  echo 'pub mod field_original {'
  sed -n '1,225p' "$src/Rust/src/math/field.rs"
  echo '}'
  echo 'pub mod quick_kth_original {'
  echo 'use std::cmp::{Ordering, PartialOrd};'
  sed -n '1,47p' "$src/Rust/src/sorting/quick_sort.rs" | sed 's/^fn _quick_sort/pub fn _quick_sort/'
  sed -n '7,35p' "$src/Rust/src/searching/kth_smallest.rs" | sed 's/^fn _kth_smallest/pub fn _kth_smallest/'
  echo '}'
  echo 'pub mod z_original {'
  sed -n '15,140p' "$src/Rust/src/string/z_algorithm.rs" | sed 's/^fn/pub fn/'
  echo '}'
  echo 'pub mod gc_original {'
  sed '/#\[cfg(test)\]/,$d' "$src/Rust/src/backtracking/graph_coloring.rs" | sed 's/^fn /pub fn /; s/^    fn /    pub fn /; s/^struct GraphColoring/pub struct GraphColoring/; s/^\/\/!/\/\//'
  echo '}'
  echo 'pub mod trifid_original {'
  echo 'use std::collections::HashMap;'
  sed -n '9,23p' "$src/Rust/src/ciphers/trifid.rs" | sed 's/^type /pub type /'
  sed -n '/^fn prepare(/,/^}/p' "$src/Rust/src/ciphers/trifid.rs" | sed 's/^fn /pub fn /'
  echo '}'
  echo 'pub mod ep_original {'
  echo 'use std::collections::LinkedList;'
  sed -n '28,152p' "$src/Rust/src/graph/eulerian_path.rs" | sed 's/^    fn /    pub fn /'
  echo '}'
  echo 'pub mod iqr_original {'
  sed -n '1,44p' "$src/Rust/src/math/interquartile_range.rs"
  echo '}'
  echo 'pub mod point_order_original {'
  echo 'use std::cmp::Ordering;'
  echo 'pub struct Point { pub x: f64, pub y: f64 }'
  sed -n '4,14p' "$src/Rust/src/geometry/closest_points.rs" | sed 's/^fn /pub fn /'
  sed -n '4,11p' "$src/Rust/src/geometry/graham_scan.rs" | sed 's/^fn /pub fn /'
  echo '}'
  echo 'pub mod stable_matching_original {'
  sed '/^#\[cfg(test)\]/,$d; s/^fn /pub fn /' "$src/Rust/src/greedy/stable_matching.rs"
  echo '}'
  echo 'pub mod dfs_original {'
  sed '/^#\[cfg(test)\]/,$d' "$src/Rust/src/graph/depth_first_search.rs"
  echo '}'
  echo 'pub mod lipogram_original {'
  sed '/^#\[cfg(test)\]/,$d; s/^fn compute_missing/pub fn compute_missing/' "$src/Rust/src/string/lipogram.rs"
  echo '}'
  echo 'pub mod hash_table_original {'
  sed '/^#\[cfg(test)\]/,$d; s/^    elements:/    pub elements:/; s/^    count:/    pub count:/; s/^    fn resize(/    pub fn resize(/' "$src/Rust/src/data_structures/hash_table.rs"
  echo '}'
  echo 'pub mod linked_list_original {'
  sed '/^#\[cfg(test)\]/,$d' "$src/Rust/src/data_structures/linked_list.rs"
  echo 'pub fn node_value(value: u32) -> u32 {
      let node = Node::new(value);
      assert!(node.prev.is_none() && node.next.is_none());
      node.val
  }'
  echo '}'
  echo 'pub mod dinic_original {'
  sed '/^#\[cfg(test)\]/,$d; s/^    fn bfs/    pub fn bfs/; s/^    level:/    pub level:/' "$src/Rust/src/graph/dinic_maxflow.rs"
  echo '}'
} > "$probe/src/missing_rust.rs"
cp benchmarks/typed_vectors.rs "$probe/src/"
cp benchmarks/typed_errors.rs "$probe/src/"
cp benchmarks/typed_json_coverage.blood benchmarks/typed_image_coverage.blood "$probe/src/"
cp benchmarks/typed_values.rs "$probe/src/"
cp benchmarks/typed_traits.rs "$probe/src/"
cp benchmarks/typed_missing.rs "$probe/src/"
genetic="$src/Rust/src/general/genetic.rs"
{
  echo 'use std::collections::BTreeSet;'
  sed -n '/^pub trait Chromosome</,/^}/p; /^pub trait SelectionStrategy</,/^}/p; /^pub struct Tournament</,/^}/p; /^impl<const K: usize, Rng: rand::RngExt> SelectionStrategy<Rng> for Tournament</,/^}/p' "$genetic"
} > "$probe/src/tournament.rs"
cp benchmarks/typed_merged.rs benchmarks/typed_witness.rs "$probe/src/"
{
  echo 'use std::io;'
  sed -n '/^pub(crate) struct Rgbe8Pixel {/,/^}/p; /^fn read_byte</,/^}/p; /^fn read_rgbe</,/^}/p' "$src/image/src/codecs/hdr/decoder.rs"
} >> "$probe/src/typed_witness.rs"
cp benchmarks/typed_floats.rs benchmarks/typed_kernels.rs "$probe/src/"
{
  echo 'pub mod pnm_header_original {'
  echo 'use image::codecs::pnm::{BitmapHeader, PixmapHeader, SampleEncoding};'
  echo 'use image::ImageResult;'
  echo 'pub trait CopiedHeaderReader {'
  echo '    fn read_next_u32(&mut self) -> ImageResult<u32>;'
  sed -n '487,495p; 513,523p' "$src/image/src/codecs/pnm/decoder.rs"
  echo '}'
  echo '}'
} > "$probe/src/pnm_header_trait.rs"
{
  echo 'pub mod encoder_original {'
  echo 'use image::DynamicImage;'
  echo '#[derive(Clone, Copy)]'
  echo 'pub struct MethodSealedToImage;'
  echo 'pub trait CopiedImageEncoder {'
  sed -n '109,115p' "$src/image/src/io/encoder.rs"
  echo '}'
  echo '}'
} > "$probe/src/encoder_default_trait.rs"
for f in rem_pio2 rem_pio2_large rem_pio2f; do
  sed '/^#!\[allow(unused_unsafe)\]/d; s/^pub(crate) fn/pub fn/' "$src/libm/libm/src/math/$f.rs" > "$probe/src/$f.rs"
done
{
  echo 'use libm::support::{DInt, HInt};'
  echo 'pub trait SqrtHelper {}'
  echo 'impl SqrtHelper for f32 {}'
  sed -n '236,286p' "$src/libm/libm/src/math/generic/sqrt.rs" | sed 's/^fn /pub fn /'
} > "$probe/src/libm_goldschmidt.rs"
for f in ceil floor trunc; do
  {
    echo "pub mod ${f}_original {"
    echo 'use libm::support::{FpResult, Float, Int, IntTy, MinInt, Status};'
    sed '/^#\[cfg(test)\]/,$d; /^use /d; /^\/\/!/d' "$src/libm/libm/src/math/generic/$f.rs"
    echo '}'
  } > "$probe/src/libm_generic_$f.rs"
done
for kind in "" f; do
  for order in 0 1; do
    echo "pub mod order$order {"
    if [ "$kind" = f ]; then
      sed 's/use super::{cosf, fabsf, logf, sinf, sqrtf};/use libm::{cosf, fabsf, logf, sinf, sqrtf};/' "$src/libm/libm/src/math/j$order$kind.rs"
    else
      sed -n "/^const [PQ][RS][8532]:/,/^];/p; /^fn [pq][a-z]*(/,/^}/p" "$src/libm/libm/src/math/j$order$kind.rs"
    fi
    echo '}'
  done | sed 's/^fn/pub fn/; s/get_high_word(x)/((x.to_bits() >> 32) as u32)/' > "$probe/src/libm_j0$kind.rs"
done
{
  sed -n '/^pub(crate) trait NearestFrom</,/^impl_nearest_from/p' "$src"/image/src/primitive_sealed.rs
  echo 'pub trait FromPrimitive<T> { fn from_primitive(value: T) -> Self; }'
  sed -n '/^fn handle_nan_before_conversion(/,/^}/p; /^impl FromPrimitive<f32> for/,/^}/p' "$src"/image/src/color.rs
  filter="$src"/image/src/imageops/filter_1d.rs
  sed -n '/^const Q0_15:/p; /^trait ToStorage</,/^}/p; /^impl ToStorage<u16> for f32/,/^}/p; /^trait KernelTransformer</,/^}/p; /^impl KernelTransformer<f32, u32>/,/^}/p' "$filter" | sed 's/^trait/pub trait/'
  sample="$src"/image/src/imageops/sample.rs
  sed -n '/^pub struct GaussianBlurParameters {/,/^}/p; /^impl GaussianBlurParameters {/,/^}/p' "$sample" | sed 's/^    fn/    pub fn/; s/^    [xy]_axis/    pub &/; s/pub     /pub /'
  sed -n '/^fn mul3x3(/,/^}/p' "$src"/imageproc/src/geometric_transformations.rs
  echo 'use std::ops::Mul;'
  sed -n '/^enum TransformationClass {/,/^}/p; /^pub struct Projection {/,/^}/p; /^impl Mul<Projection> for Projection/,/^}/p' "$src"/imageproc/src/geometric_transformations.rs | sed 's/^enum/pub enum/; s/^    \([a-z]*: .*,\)$/    pub \1/'
  echo 'use std::ops::Range;'
  sed -n '/^fn start_positions(/,/^}/p' "$src"/imageproc/src/haar.rs
  echo 'use std::collections::VecDeque;'
  sed -n '/^fn rotate_to_value</,/^}/p' "$src"/imageproc/src/contours.rs
  sed -n '/^fn index(/,/^}/p' "$src"/Rust/src/big_integer/fast_factorial.rs
  sed -n '/^fn floor(/,/^}/p; /^fn double_to_int(/,/^}/p' "$src"/Rust/src/math/trial_division.rs
  sed -n '/^fn bc_cubic_spline(/,/^}/p; /^pub(crate) fn catmullrom_kernel(/,/^}/p' "$src"/image/src/imageops/sample.rs
  sed -n '/^const fn gcd(/,/^}/p' "$src"/image/src/animation.rs | sed 's/^const fn/pub const fn/'
  sed -n '/^fn center_data(/,/^}/p' "$src"/Rust/src/machine_learning/principal_component_analysis.rs
  sed -n '/^fn extract_remaining_primes(/,/^}/p' "$src"/Rust/src/math/sieve_of_eratosthenes.rs
  sed -n '/^fn find_full_matches(/,/^}/p' "$src"/Rust/src/string/z_algorithm.rs
  sed -n '/^fn dp_fits_u64(/,/^}/p' "$src"/imageproc/src/seam_carving.rs
  echo 'impl Projection {'
  sed -n '/^    fn map_projective(/,/^    }/p; /^    fn map_affine(/,/^    }/p; /^    fn map_translation(/,/^    }/p' "$src"/imageproc/src/geometric_transformations.rs
  echo '}'
  sed -n '/^impl Mul<(f32, f32)> for Projection/,/^}/p' "$src"/imageproc/src/geometric_transformations.rs
  echo '#[derive(Debug, Copy, Clone, PartialEq, Eq)]'
  sed -n '/^pub struct HogSpec {/,/^}/p' "$src"/imageproc/src/hog.rs | sed 's/^    \([a-z_]*: .*,\)$/    pub \1/'
  echo '#[derive(Debug, Copy, Clone, PartialEq, Eq)]'
  sed -n '/^pub struct HogOptions {/,/^}/p' "$src"/imageproc/src/hog.rs
  echo 'impl HogSpec {'
  sed -n '/^    pub fn descriptor_length(/,/^    }/p; /^    fn block_descriptor_length(/,/^    }/p; /^    fn block_grid_lengths(/,/^    }/p; /^    pub fn from_options(/,/^    }/p; /^    fn invalid_options_message(/,/^    }/p; /^    fn checked_cell_dimensions(/,/^    }/p; /^    fn checked_block_dimensions(/,/^    }/p' "$src"/imageproc/src/hog.rs | sed 's/^    fn/    pub fn/'
  echo '}'
  sed -n '/^fn num_blocks(/,/^}/p' "$src"/imageproc/src/hog.rs | sed 's/^fn/pub fn/'
  sed -n '/^pub fn checked_binomial(/,/^}/p' "$src"/itertools/src/adaptors/mod.rs
  sed -n '/^impl PartialEq for N {/,/^}/p' "$src"/json/src/number.rs
  alg="$src"/Rust/src
  sed -n '/^fn round_to_two_decimals(/,/^}/p' "$alg"/conversions/rectangular_to_polar.rs
  sed -n '/^fn round(/,/^}/p' "$alg"/financial/present_value.rs
  sed -n '/^fn are_all_values_in_range(/,/^}/p' "$alg"/machine_learning/loss_function/negative_log_likelihood.rs
  echo 'pub enum N { PosInt(u64), NegInt(i64), Float(f64) } pub struct JsonNumber { pub n: N } impl JsonNumber {'
  sed -n '/^    pub(crate) fn as_f32(/,/^    }$/p' "$src"/json/src/number.rs | sed 's/pub(crate)/pub/'
  echo '}'
} | sed 's/^fn/pub fn/' > "$probe/src/float_helpers.rs"
{
  sed -n '/^pub(crate) enum ParserNumber {/,/^}/p' "$src"/json/src/de.rs
  echo 'impl ParserNumber {'
  sed -n '/^    fn visit<.*V>(self, visitor: V)/,/^    }$/p' "$src"/json/src/de.rs | sed 's/^    fn/    pub fn/'
  echo '}'
} > "$probe/src/parser_number.rs"
cp "$src"/regex/src/find_byte.rs "$probe/src/"
cp "$src"/itertools/src/size_hint.rs "$probe/src/"
{
  echo 'use std::marker::PhantomData;'
  sed -n '/^pub struct MapSpecialCaseFnInto</p; /^impl<U> Clone for MapSpecialCaseFnInto<U>/,/^}/p' "$src/itertools/src/adaptors/map.rs"
} > "$probe/src/marker.rs"
{
  echo 'use std::marker::PhantomData;'
  haar="$src/imageproc/src/haar.rs"
  sed -n '/^#\[derive/,$p' "$haar" | sed '/^impl HaarFeature {$/,$d'
  echo 'impl HaarFeature {'
  sed -n '/^    fn block_boundary(/,/^}$/p; /^fn feature_size(/,/^}$/p' "$haar"
  sed -n '/^#\[derive(.*PartialOrd, Ord)/,$p' "$haar" | sed '/^fn block_sizes(/,$d'
} > "$probe/src/haar.rs"
awk '
  /^    fn size_hint\(left: SizeHint, right: SizeHint\) -> SizeHint \{/ {
    sub(/fn size_hint/, "fn merge_hint_" ++count)
    emit = 1
  }
  emit { print }
  /^    }$/ { emit = 0 }
  END { if (count != 4) exit 1 }
' "$src/itertools/src/merge_join.rs" >> "$probe/src/main.rs"
sed '/^#\[cfg(test)\]/,$d; /^\/\/!/d' "$src/Rust/src/backtracking/sudoku.rs" > "$probe/src/sudoku.rs"
sed -n '/^pub enum ArbitraryTuplType {/,/^}/p; /^impl ArbitraryTuplType {/,/^}/p' "$src/image/src/codecs/pnm/header.rs" >> "$probe/src/main.rs"
sed -n '/^pub fn binary_count_trailing_zeros_bitwise(/,/^}/p' "$src"/Rust/src/bit_manipulation/binary_count_trailing_zeros.rs >> "$probe/src/main.rs"
sed -n '/^fn initialize_z_array_from_previous_match(/,/^}/p' "$src"/Rust/src/string/z_algorithm.rs >> "$probe/src/main.rs"
sed -n '/^const MOD:/p; /^const RADIX:/p; /^fn compute_hash(/,/^}/p; /^fn update_hash(/,/^}/p' "$src"/Rust/src/string/rabin_karp.rs >> "$probe/src/main.rs"
sed -n '129,148p;165,197p' "$src/itertools/src/duplicates_impl.rs" >> "$probe/src/main.rs"
{
  echo 'use std::marker::PhantomData;'
  sed -n '15p;101,149p;171,211p' "$src/itertools/src/merge_join.rs"
  echo 'enum Either<L, R> { Left(L), Right(R) }'
} >> "$probe/src/main.rs"
sed -n '5,52p' "$src/itertools/src/groupbylazy.rs" >> "$probe/src/main.rs"
{
  echo 'mod cons_extract {'
  sed -n '10,14p' "$src/itertools/src/adaptors/map.rs"
  sed -n '3,21p' "$src/itertools/src/cons_tuples_impl.rs"
  echo '}'
  echo 'use cons_extract::{ConsTuplesFn, MapSpecialCaseFn};'
} >> "$probe/src/main.rs"
{
  echo 'use image::math::Rect;'
  echo 'use std::ops::Deref;'
  sed -n '30,46p;54,80p' "$src/image/src/images/sub_image.rs"
  echo '}'
  sed -n '174,183p' "$src/image/src/images/sub_image.rs"
  echo '#[derive(Copy, Clone)]'
  echo 'struct ViewPayload(u32);'
  echo 'impl Deref for ViewPayload { type Target = ViewPayload; fn deref(&self) -> &Self { self } }'
} >> "$probe/src/main.rs"
alg="$src/Rust/src"
{
  echo '#[derive(Copy, Clone, PartialEq, Eq, Debug)]'
  sed -n '/^pub enum Players {/,/^}/p; /^fn win_check(/,/^}/p' "$alg/graph/depth_first_search_tic_tac_toe.rs"
} >> "$probe/src/main.rs"
sed -n '/^const [BWL]:/p; /^macro_rules! iterate {/,/^}/p; /^type State =/p; /^fn state_new(/,/^}/p; /^fn state_fill(/,/^}/p; /^fn state_copy(/,/^}/p; /^fn state_dump(/,/^}/p; /^fn theta(/,/^}/p; /^fn rho(/,/^}/p; /^fn pi(/,/^}/p; /^fn chi(/,/^}/p; /^fn rc(/,/^}/p; /^fn iota(/,/^}/p; /^fn rnd(/,/^}/p; /^fn keccak_f(/,/^}/p; /^fn pad101(/,/^}/p' "$alg/hashing/sha3.rs" >> "$probe/src/main.rs"
{
  sed -n '6,14p;162,194p' "$alg/general/huffman_encoding.rs"
  echo '}'
} >> "$probe/src/main.rs"
sed -n '/^type Word =/p; /^const BB:/p; /^const U64BYTES:/p; /^type Block =/p; /^const fn blank_block(/,/^}/p' "$alg/hashing/blake2b.rs" >> "$probe/src/main.rs"
sed -n '/^fn histogram_lut(/,/^}/p' "$src/imageproc/src/contrast.rs" >> "$probe/src/main.rs"
sed -n '/^const fn build_hex_table(/,/^}/p' "$src/json/src/read.rs" >> "$probe/src/main.rs"
sed -n '/^fn starts_with_digit(/,/^}/p' "$src/json/src/error.rs" >> "$probe/src/main.rs"
{
  echo 'mod log_kvs_extract {'
  sed -n '9,12p;16,18p;23,35p' "$src"/log/src/__private_api.rs | sed 's/super:://g'
  echo '}'
  echo 'use log_kvs_extract::KVs;'
} >> "$probe/src/main.rs"
sed -n '/^fn mod_inverse(/,/^}/p' "$alg/math/field.rs" >> "$probe/src/main.rs"
sed 's/^    fn make_decrypt_key/    pub fn make_decrypt_key/; s/^    fn process_text/    pub fn process_text/; s/^    encrypt_key: Vec/    pub encrypt_key: Vec/; s/^    break_key: usize,/    pub break_key: usize,/' "$alg/ciphers/hill_cipher.rs" > "$probe/src/hill_cipher.rs"
{
  sed -n '/^pub struct Item {/,/^}/p; /^pub struct KnapsackSolution {/,/^}/p; /^pub fn knapsack(/,/^}/p; /^fn generate_knapsack_matrix(/,/^}/p' "$alg/dynamic_programming/knapsack.rs"
  sed -n '/^pub struct YinResult {/,/^}/p; /^impl YinResult {/,/^}/p; /^fn parabolic_interpolation(/,/^}/p' "$alg/signal_analysis/yin.rs"
} >> "$probe/src/main.rs"
sed -n '/^fn _recursive_fibonacci(/,/^}/p; /^fn _logarithmic_fibonacci(/,/^}/p; /^fn get_pisano_sequence_and_period(/,/^}/p' "$alg/dynamic_programming/fibonacci.rs" >> "$probe/src/main.rs"
sed -n '/^pub fn compute_suffix(/,/^}/p; /^pub fn compute_prefix_match(/,/^}/p' "$alg/string/shortest_palindrome.rs" >> "$probe/src/typed_vectors.rs"
cat "$src/Rust/src/backtracking/n_queens.rs" | sed 's|^//!|//|' | sed 's/^    fn /    pub fn /; s/^struct NQueensSolver/pub struct NQueensSolver/; s/^    board:/    pub board:/; s/^    solutions:/    pub solutions:/; s/^    size:/    pub size:/' > "$probe/src/batch86_nq.rs"
{ cat "$src/Rust/src/string/jaro_winkler_distance.rs" | sed 's|^//!|//|; s/^fn /pub fn /'
  sed -n '/^    fn get_matched_characters/,/^    }$/p' "$src/Rust/src/string/jaro_winkler_distance.rs" | sed 's/^    //' | sed 's/^fn /pub fn /'
} > "$probe/src/batch86_jaro.rs"
cat "$src/Rust/src/string/duval_algorithm.rs" | sed 's|^//!|//|; s/^fn /pub fn /' > "$probe/src/batch86_duval.rs"
{ echo 'use std::collections::HashMap;'
  echo 'pub type CharToNum = HashMap<char, String>;'
  sed -n '/^fn encrypt_part(/,/^}/p' "$src/Rust/src/ciphers/trifid.rs" | sed 's/^fn /pub fn /'
  sed -n '/^fn decrypt_part(/,/^}/p' "$src/Rust/src/ciphers/trifid.rs" | sed 's/^fn /pub fn /'
} > "$probe/src/batch86_trifid.rs"
sed -n '/^const fn eq_s(/,/^}/p; /^pub const fn moore_voting_2pass_c/,/^}/p' "$alg/searching/moore_voting.rs" >> "$probe/src/main.rs"
img="$src/image/src"
# Extract private helpers into the modules that exercise them. Only the fields
# read or written by the pinned codec methods are needed in their receivers.
json="$src/json/src"
{
  echo 'use std::io::ErrorKind;'
  sed -n '/^pub struct Error {/,/^}/p; /^struct ErrorImpl {/,/^}/p; /^pub(crate) enum ErrorCode {/,/^}/p' "$json/error.rs"
  echo 'impl Error {'
  sed -nE '/^    pub fn is_(io|syntax|data|eof)\(/,/^    }/p' "$json/error.rs"
  sed -n '/^    pub fn line(/,/^    }/p; /^    pub fn column(/,/^    }/p; /^    pub fn classify(/,/^    }/p; /^    pub(crate) fn syntax(/,/^    }/p; /^    pub(crate) fn fix_position/,/^    }/p; /^    pub fn io(/,/^    }/p; /^    pub fn io_error_kind(/,/^    }/p' "$json/error.rs"
  echo '}'
  sed -n '/^impl From<io::Error> for Error {/,/^}/p' "$json/error.rs"
  sed -n '/^fn key_must_be_a_string(/,/^}/p; /^fn float_key_must_be_finite(/,/^}/p' "$json/ser.rs"
  echo 'mod value { use super::*;'
  sed -n '/^fn key_must_be_a_string(/,/^}/p; /^fn float_key_must_be_finite(/,/^}/p' "$json/value/ser.rs" | sed 's/^fn /pub(super) fn /'
  echo '}'
  echo 'struct UnitOnly; impl UnitOnly {'
  sed -n '/^struct UnitOnly;/,/^}/p' "$json/value/de.rs" | sed -n '/^    fn unit_variant(/,/^    }/p'
  echo '}'
  echo 'struct MapKeySerializer; impl MapKeySerializer {'
  sed -n '/^impl serde::Serializer for MapKeySerializer {/,/^}/p' "$json/value/ser.rs" |
    sed -nE '/^    fn serialize_(unit_variant|bool|char|str|bytes|unit|unit_struct|newtype_variant|none|some)[(<]/,/^    }/p' |
    sed 's/T: ?Sized + Serialize,/T: ?Sized,/; s/Result<String>/Result<String, Error>/'
  echo '}'
} > "$probe/src/json_private.rs"
{
  sed -n '/^pub(crate) trait SafeMul</,/^}/p; /^pub(crate) trait SafeAdd</,/^}/p; /^impl SafeMul<usize>/,/^}/p; /^impl SafeAdd<usize>/,/^}/p' "$img/imageops/filter_1d.rs"
  sed -n '/^fn test_radius_size(/,/^}/p' "$img/imageops/fast_blur.rs"
  echo '#[derive(Default)]'
  sed -n '/^enum MetadataBlock {/,/^}/p' "$img/io/image_reader_type.rs"
  echo 'impl MetadataBlock {'
  sed -n '/^    fn is_not_none(/,/^    }/p' "$img/io/image_reader_type.rs"
  echo '} impl Bmp {'
  sed -n '/^    fn prepare_image(/,/^    }/p' "$img/codecs/bmp/decoder.rs"
  echo '} impl Png {'
  sed -n '/^    fn set_icc_profile(/,/^    }/p; /^    fn set_exif_metadata(/,/^    }/p' "$img/codecs/png.rs"
  echo '} impl Tiff {'
  sed -n '/^    fn set_icc_profile(/,/^    }/p; /^    fn set_xmp_metadata(/,/^    }/p' "$img/codecs/tiff.rs"
  echo '} impl LayoutLimits {'
  sed -n '/^    pub(crate) fn check_layout_dimensions(/,/^    }/p' "$img/io/limits.rs" | sed 's/crate::io::/image::io::/'
  echo '}'
  echo '#[derive(Debug)]'
  sed -n '/^enum TupleType {/,/^}/p; /^impl DecodableImageHeader for BitmapHeader {/,/^}/p' "$img/codecs/pnm/decoder.rs" | sed 's/impl DecodableImageHeader for/impl/'
} > "$probe/src/image_private.rs"
{
  echo 'use image::{ColorType, ExtendedColorType, Rgb};'
  echo 'struct ViewLayout { inner: image::FlatSamples<[u8; 6]> } impl ViewLayout {'
  sed -n '/^    pub(crate) fn strides_wh(/,/^    }/p' "$img/images/flat.rs"
  echo '}'
  echo 'use image::metadata::{CicpColorPrimaries, CicpTransferCharacteristics};'
  sed -n '/^pub(crate) struct CicpRgb {/,/^}/p; /^pub(crate) enum DerivedLuminance {/,/^}/p' "$img/metadata/cicp.rs"
  echo 'struct ColorBuffer { color: CicpRgb } impl ColorBuffer {'
  sed -n '/^    pub(crate) fn set_rgb_color_space(/,/^    }/p' "$img/images/buffer.rs"
  echo '}'
  sed -n '/^fn overlay_bounds_ext(/,/^}/p' "$img/imageops/mod.rs"
  echo 'use std::cmp::Ordering;'
  sed -n '/^        fn compare_fraction(/,/^        }/p' "$img/animation.rs"
  sed -n '/^trait ToStorage</,/^}/p; /^const Q0_15:/p; /^impl ToStorage<.*> for u32 {/,/^}/p' "$img/imageops/filter_1d.rs"
  sed -n '/^pub trait FromPrimitive</,/^}/p; /^impl FromPrimitive<u8> for u16 {/,/^}/p; /^impl FromPrimitive<u16> for u8 {/,/^}/p' "$img/color.rs"
  sed -n '/^pub(crate) fn expand_bits(/,/^}/p' "$img/utils/mod.rs"
  sed -n '/^pub(crate) struct Rgbe8Pixel {/,/^}/p; /^impl Rgbe8Pixel {/,/^}/p' "$img/codecs/hdr/decoder.rs"
  sed -n '/^struct DirEntry {/,/^}/p' "$img/codecs/ico/decoder.rs"
  echo 'impl DirEntry {'
  sed -n '/^    fn matches_dimensions(/,/^    }/p' "$img/codecs/ico/decoder.rs"
  sed -n '/^    fn real_width(/,/^    }/p; /^    fn real_height(/,/^    }/p' "$img/codecs/ico/decoder.rs"
  echo '}'
  sed -n '/^struct ImageInfo {/,/^}/p' "$img/codecs/tiff.rs"
  echo 'impl ImageInfo {'
  sed -n '/^    fn total_bytes_buffer(/,/^    }/p' "$img/codecs/tiff.rs"
  echo '}'
{
  sed -n '123,127p; 134,143p; 169,181p' "$src/image/src/codecs/hdr/encoder.rs"
  sed -n '26,30p; 628,641p' "$src/image/src/codecs/pnm/encoder.rs"
  echo '}'
  sed -n '682,692p' "$src/image/src/codecs/pnm/encoder.rs"
} >> "$probe/src/main.rs"
  sed -n '/^pub struct Rect {/,/^}/p' "$img/math/rect.rs"
  echo 'impl Rect {'
  sed -n '/^    fn is_in_bounds(/,/^    }/p' "$img/math/rect.rs"
  sed -n '/^    pub(crate) fn test_in_bounds_of(/,/^    }/p' "$img/math/rect.rs"
  echo '}'
  echo 'use image::{error, GenericImageView};'
  echo 'use image::error::{ImageError, ImageResult, ParameterError, ParameterErrorKind};'
  echo 'use std::borrow::Cow;'
  sed -n '/^pub struct IcoFrame</,/^}/p' "$img/codecs/ico/encoder.rs"
  echo "impl<'a> IcoFrame<'a> {"
  sed -n '/^    pub fn with_encoded(/,/^    }/p' "$img/codecs/ico/encoder.rs"
  echo '}'
} > "$probe/src/image_helpers.rs"
{
  echo 'use std::cmp::Ordering;'
  sed -n '/^fn match_compare</,/^}/p' "$alg/searching/binary_search.rs"
  sed -n '/^fn retrieve_knapsack_items(/,/^}/p' "$alg/dynamic_programming/knapsack.rs"
  sed -n '/^fn initialize_lcs_lengths(/,/^}/p' "$alg/dynamic_programming/longest_common_subsequence.rs"
  sed -n '/^#\[derive(Clone, Debug, Eq, PartialEq)\]/,/^pub fn astar</{ /^pub fn astar</!p; }' "$alg/graph/astar.rs"
  sed -n '/^struct Suffix {/,/^}/p; /^impl Suffix {/,/^}/p' "$alg/string/suffix_array.rs"
  echo '#[derive(Debug)]'
  sed -n '/^enum Orientation {/,/^}/p; /^fn orientation(/,/^}/p' "$src/imageproc/src/geometry.rs"
  sed -n '/^fn fast_exp_negative(/,/^}/p' "$src/imageproc/src/filter/bilateral.rs"
} >> "$probe/src/main.rs"
{
  sed -n '/^fn echelon(/,/^}/p; /^fn eliminate(/,/^}/p' "$alg/math/gaussian_elimination.rs"
  sed -n '/^fn update_sieve(/,/^}/p' "$alg/math/sieve_of_eratosthenes.rs"
  sed -n '/^fn base10_to_85(/,/^}/p' "$alg/ciphers/base85.rs"
  sed -n '/^fn normalize(/,/^}/p' "$alg/math/karatsuba_multiplication.rs"
  sed -n '/^const KEY_STRING:/p; /^pub struct HillCipher {/,/^}/p' "$alg/ciphers/hill_cipher.rs"
  echo 'impl HillCipher {'
  sed -n '/^    fn replace_letter(/,/^    }$/p; /^    fn replace_digit(/,/^    }$/p' "$alg/ciphers/hill_cipher.rs"
  echo '}'
  sed -n '/^fn build_partial_match_table(/,/^}/p; /^fn find_pattern(/,/^}/p' "$alg/string/knuth_morris_pratt.rs"
  sed '/^#\[cfg(test)\]/,$d; /^\/\/!/d' "$alg/backtracking/hamiltonian_cycle.rs"
  sed -n '/^fn max_min(/,/^}/p' "$alg/sorting/bingo_sort.rs"
  sed -n '/^fn _min3</,/^}/p' "$alg/string/levenshtein_distance.rs"
  sed -n '/^fn deflate_matrix(/,/^}/p' "$alg/machine_learning/principal_component_analysis.rs"
  sed -n '/^pub struct Node {/,/^}/p; /^impl Node {/,/^}/p' "$alg/string/suffix_tree.rs"
  sed -n '/^pub struct Point {/,/^}/p; /^pub fn area_of_polygon(/,/^}/p' "$alg/math/area_of_polygon.rs"
  sed -n '/^pub struct LZ77Compressor {/,/^}/p; /^impl Default for LZ77Compressor {/,/^}/p' "$alg/compression/lz77.rs"
  echo 'impl LZ77Compressor {'
  sed -n '/^    pub fn new(window_size:/,/^    }$/p; /^    fn match_length_from_index(/,/^    }$/p' "$alg/compression/lz77.rs"
  echo '}'
} >> "$probe/src/typed_vectors.rs"
{
  echo 'use the_algorithms_rust::math::fast_power;'
  sed -n '/^fn is_residue(/,/^}/p; /^pub fn legendre_symbol(/,/^}/p' "$alg/math/quadratic_residue.rs"
  sed -n '/^fn is_asc_arr</,/^}/p' "$alg/searching/binary_search.rs"
  sed -n '/^fn is_asc_arr</,/^}/p' "$alg/searching/ternary_search.rs" | sed 's/fn is_asc_arr/fn ternary_asc/'
  sed -n '/^fn partition(/,/^}/p' "$alg/searching/quick_select.rs"
  sed -n '/^fn _binary_search</,/^}/p' "$alg/sorting/binary_insertion_sort.rs"
  echo 'use the_algorithms_rust::math::PCG32;'
  sed -n '/^fn is_sorted</,/^}/p; /^#\[cfg(target_pointer_width = "64")\]/,/^}/p; /^fn permute_randomly</,/^}/p' "$alg/sorting/bogo_sort.rs"
  sed -n '/^fn heap_sort</,/^}/p' "$alg/sorting/intro_sort.rs"
  sed -n '/^    fn intro_sort_recursive</,/^    }$/p' "$alg/sorting/intro_sort.rs" | sed 's/insertion_sort(arr)/intro_insertion_sort(arr)/; s/partition(arr)/intro_partition(arr)/'
  sed -n '/^    fn insertion</,/^    }$/p' "$alg/sorting/shell_sort.rs"
  sed -n '/^fn _stooge_sort</,/^}/p' "$alg/sorting/stooge_sort.rs"
  sed -n '/^fn _comp_and_swap</,/^}/p; /^fn _bitonic_merge</,/^}/p' "$alg/sorting/bitonic_sort.rs"
  sed -n '/^fn insertion_sort</,/^}/p; /^fn heapify</,/^}/p; /^    fn partition</,/^    }$/p' "$alg/sorting/intro_sort.rs" | sed 's/fn insertion_sort/fn intro_insertion_sort/; s/fn partition/fn intro_partition/'
} >> "$probe/src/main.rs"
sed -n '/^const fn dec_digit(/,/^}/p; /^const fn hex_digit(/,/^}/p' "$src"/libm/libm/src/math/support/hex_float.rs >> "$probe/src/main.rs"
math="$src/libm/libm/src/math"
sed -n '/^const fn u128_ilog2(/,/^}/p; /^const fn shr_odd_rounding(/,/^}/p; /^const fn shr2_round(/,/^}/p' "$math/support/hex_float.rs" >> "$probe/src/main.rs"
{
  echo '#[derive(Clone, Copy, Debug, PartialEq)]'
  sed -n '/^pub enum Round {/,/^}/p' "$math/support/env.rs"
  echo '#[derive(Clone, Copy, Debug, PartialEq, Eq)]'
  echo 'pub struct Status(pub u8);'
  sed -n '/^impl Status {/,/^}/p' "$math/support/env.rs"
  echo '#[derive(Copy, Clone, Debug)]'
  echo 'pub struct HexFloatParseError(pub &'\''static str);'
  sed -n '/^pub const fn parse_hex_exact(/,/^}/p; /^pub const fn parse_any(/,/^}/p; /^const fn parse_finite(/,/^}/p; /^const fn shr_odd_rounding(/,/^}/p; /^const fn shr2_round(/,/^}/p; /^struct Parsed {/,/^}/p; /^const fn parse_hex(/,/^}/p; /^const fn dec_digit(/,/^}/p; /^const fn hex_digit(/,/^}/p; /^const fn u128_ilog2(/,/^}/p' "$math/support/hex_float.rs"
  cat <<'EOF'

pub fn status_bits(status: Status) -> u8 {
    (if status.overflow() { 8 } else { 0 })
        + (if status.underflow() { 16 } else { 0 })
        + (if status.inexact() { 32 } else { 0 })
}

pub fn error_text(error: &HexFloatParseError) -> &'static str {
    error.0
}
EOF
} | sed 's/^const fn/pub const fn/; s/^struct Parsed/pub struct Parsed/; s/^    sig:/    pub sig:/; s/^    exp:/    pub exp:/' > "$probe/src/hexparse.rs"
{
  echo 'use libm::support::{Float, FpResult, Int, IntTy, MinInt, Status};'
  for op in ceil floor trunc; do
    sed -n '/^pub fn .*_status</,/^}/p' "$math/generic/$op.rs"
  done
  echo 'use libm::{floor, floorf};'
  # Use the debug definitions of div! and i! used by the reference build.
  sed -n '/^macro_rules! div {/,/^}/ { p; /^}/q; }' "$math/mod.rs"
  sed -n '/^#\[cfg(debug_assertions)\]/,/^}/p' "$math/mod.rs" |
    sed -n '/^macro_rules! i {/,/^}/p'
  for kernel in k_cos k_cosf k_sin k_sinf; do
    cp "$math/$kernel.rs" "$probe/src/"
    echo "mod $kernel; use $kernel::$kernel;"
  done
  sed -n '/^const PI:/p; /^fn sin_pi(/,/^}/p' "$math/lgamma_r.rs"
  sed -n '/^fn sin_pi(/,/^}/p' "$math/lgammaf_r.rs" | sed 's/fn sin_pi/fn sin_pi_2/'
  sed -n '/^fn sinpi(/,/^}/p' "$math/tgamma.rs"
  sed -n '/^const N:/p; /^const SNUM:/,/^];/p; /^const SDEN:/,/^];/p; /^fn s(/,/^}/p' "$math/tgamma.rs"
  echo 'use core::mem;'
  sed -n '/^pub const fn f32_from_bits(/,/^}/p; /^pub const fn f32_to_bits(/,/^}/p; /^pub const fn f64_from_bits(/,/^}/p; /^pub const fn f64_to_bits(/,/^}/p' \
    "$math/support/float_traits.rs"
} >> "$probe/src/main.rs"
sed -n '/^const fn decode_hex_val_slow(/,/^}/p' "$src"/json/src/read.rs >> "$probe/src/main.rs"
{
  sed -n '166,181p' "$src/json/src/read.rs"
  echo "impl<'a> SliceRead<'a> {"
  sed -n '438,446p; 510,516p; 595,598p; 610,612p; 572,582p; 585,593p' "$src/json/src/read.rs" | sed 's/Result<Option<u8>>/serde_json::Result<Option<u8>>/'
  echo '}'
  echo "impl<'a> StrRead<'a> {"
  sed -n '704,711p; 757,760p; 770,772p; 748,750p; 753,755p' "$src/json/src/read.rs" | sed 's/Result<Option<u8>>/serde_json::Result<Option<u8>>/'
  echo '}'
  sed -n '901,903p' "$src/json/src/read.rs"
} >> "$probe/src/main.rs"
{
  sed -n '/^const ALPHABET_LENGTH:/p; /^fn shift_char(/,/^}/p' "$alg/ciphers/caesar.rs"
  sed -n '/^const ALPHABET_LEN:/p; /^fn shift_char(/,/^}/p' "$alg/ciphers/gronsfeld.rs" | sed 's/fn shift_char/fn shift_char_2/'
  sed -n '/^fn _check_part(/,/^}/p' "$alg/ciphers/morse_code.rs"
  sed -n '/^pub fn xor_bytes(/,/^}/p' "$alg/ciphers/xor.rs"
  sed -n '/^fn blank_char_table(/,/^}/p' "$alg/compression/move_to_front.rs"
} >> "$probe/src/main.rs"

# Include the original modules inside the probe to inspect private fields.
sed '/^\/\/!/d' "$alg/graph/disjoint_set_union.rs" > "$probe/src/disjoint_set_union.rs"
sed '/^\/\/!/d' "$src/imageproc/src/union_find.rs" > "$probe/src/union_find.rs"

# Exact originals behind private enums, headers and decoder states.
cp benchmarks/typed_patterns.rs "$probe/src/"
{
  image="$src/image/src"
  bmp="$image/codecs/bmp/decoder.rs"
  sed -n '/^pub enum RowsDecoded {/,/^}/p; /^impl RowsDecoded {/,/^}/p' "$bmp"
  for name in RleProgress DecoderState; do
    echo '#[derive(Clone, Copy)]'
    sed -n "/^enum $name {/,/^}/p" "$bmp" | sed 's/^enum/pub enum/; /#\[default\]/d'
  done
  echo '#[derive(Clone, Copy)] pub enum MetadataProgress { Complete }'
  echo 'pub struct BmpDecoder { pub state: DecoderState, pub height: i32, pub top_down: bool }'
  echo 'impl BmpDecoder {'
  sed -n '/^    pub fn rows_decoded(/,/^    }/p' "$bmp"
  echo '}'
  sed -n '/^pub(crate) enum HeaderRecord {/,/^}/p' "$image/codecs/pnm/header.rs"
  echo '#[derive(Clone, Copy)]'
  sed -n "/^pub enum FlatSamples</,/^}/p; /^enum FlatSamples</,/^}/p; /^enum TupleEncoding</,/^}/p" "$image/codecs/pnm/encoder.rs" | sed 's/^enum/pub enum/'
  echo "impl<'a> FlatSamples<'a> {"
  sed -n '/^    fn encoding_for(/,/^    }/p' "$image/codecs/pnm/encoder.rs" | sed 's/^    fn/    pub(crate) fn/'
  echo '}'
  sed -n '/^fn unsupported_color(/,/^}/p' "$image/codecs/png.rs" | sed 's/^fn/pub fn/'
  echo 'pub mod tga {'
  echo 'use super::*; use image::ImageResult;'
  sed -n '/ALPHA_BIT_MASK: u8 =/p; /SCREEN_ORIGIN_BIT_MASK: u8 =/p; /^pub(crate) enum ImageType {/,/^}/p; /^#\[derive(Debug, Default)\]/,/^}/p' "$image/codecs/tga/header.rs"
  echo 'impl Header {'
  sed -n '/^    pub(crate) fn from_pixel_info(/,/^    }/p' "$image/codecs/tga/header.rs"
  echo '} }'
  echo 'pub struct ImageLayout { pub color: ColorType, pub width: u32, pub height: u32 }'
  echo 'impl ImageLayout {'
  sed -n '/^    pub(crate) fn total_bytes_overflows_u64(/,/^    }/p' "$image/io.rs"
  echo '}'
  aes="$src/Rust/src/ciphers/aes.rs"
  echo 'type Byte = u8;'
  sed -n '/^const SBOX:/,/^];/p; /^const INV_SBOX:/,/^];/p' "$aes"
  echo '#[derive(Clone, Copy, Debug)]'
  sed -n '/^enum AesMode {/,/^}/p; /^fn sub_bytes(/,/^}/p' "$aes" | sed 's/^enum/pub enum/; s/^fn/pub fn/'
  bfs="$src/Rust/src/graph/breadth_first_search.rs"
  sed '/^#\[cfg(test)\]/,$d' "$bfs" |
    sed 's/Node(u32)/Node(pub u32)/; s/Edge(u32, u32)/Edge(pub u32, pub u32)/; s/^    nodes:/    pub nodes:/; s/^    edges:/    pub edges:/'
} > "$probe/src/pattern_helpers.rs"

# Private matrix, window and clustering originals.
cp benchmarks/typed_texts.rs "$probe/src/"
{
  rust="$src/Rust/src"
  echo 'pub struct HillCipher;'
  echo 'impl HillCipher {'
  for name in determinant get_minor cofactor_matrix; do
    sed -n "/^    fn $name(/,/^    }/p" "$rust/ciphers/hill_cipher.rs" | sed 's/^    fn/    pub fn/'
  done
  echo '}'
  sed -n '/^pub struct Token {/,/^}/p; /^impl Token {/,/^}/p; /^pub struct LZ77Compressor {/,/^}/p; /^impl LZ77Compressor {/,/^}/p' "$rust/compression/lz77.rs" | sed 's/^    fn/    pub fn/'
  sed -n '/^fn derivative(/,/^}/p' "$rust/machine_learning/logistic_regression.rs" | sed 's/^fn/pub fn/'
  echo '#[derive(Copy, Clone, PartialEq, Eq, Debug)]'
  sed -n '/^pub enum Players {/,/^}/p' "$rust/graph/depth_first_search_tic_tac_toe.rs"
  sed -n '/^struct Position {/,/^}/p; /^fn available_positions(/,/^}/p' "$rust/graph/depth_first_search_tic_tac_toe.rs" | sed 's/^struct/pub struct/; s/^fn/pub fn/; s/^    \([xy]\): u8/    pub \1: u8/'
  echo 'pub mod kmeans {'
  sed -n '/^macro_rules! impl_kmeans/,/^}/p; /^impl_kmeans!/p' "$rust/general/kmeans.rs" | sed 's/^            fn recompute/            pub fn recompute/'
  echo '}'
} > "$probe/src/text_helpers.rs"

# Private bodies guarded by assertion macros.
cp benchmarks/typed_fmt.rs benchmarks/typed_libm.rs "$probe/src/"
{
  echo 'use libm::{exp, expf};'
  sed -n '/^fn combine_words(/,/^}/p' "$src/libm/libm/src/math/mod.rs"
  for f in expo2 k_expo2 k_expo2f; do
    echo "pub mod $f {"
    echo 'use super::*;'
    sed '/^use /d; /^#\[cfg_attr/d; s/^pub(crate) fn/pub fn/' "$src/libm/libm/src/math/$f.rs"
    echo '}'
  done
  for f in ceil floor trunc; do
    cat "$probe/src/libm_generic_$f.rs"
  done
  echo 'pub mod fma_original {'
  echo 'use libm::support::*;'
  awk '/^pub fn fma_round</ { emit=1 } /^#\[cfg\(test\)\]/ { exit } emit' "$math/fma.rs" |
    sed 's/super::generic::scalbn/libm::generic::scalbn/'
  echo '}'
  echo 'pub mod cbrt_original {'
  echo 'use libm::support::{cold_path, Float, FpResult, Round};'
  echo 'macro_rules! hf64 { ($s:literal) => {{ const X: f64 = libm::support::hf64($s); X }} }'
  sed '/^use super::Float;/d; /^use super::support::{FpResult, Round, cold_path};/d; /^#\[cfg_attr/d' "$src/libm/libm/src/math/cbrt.rs"
  echo '}'
} > "$probe/src/libm_private.rs"
# Verbatim Display/fmt originals: conversion enums in full (self-contained),
# error enums plus their Display impls, the serde expecting shims.
alg="$src/Rust/src"
img="$src/image/src"
json="$src/json/src"
rx="$src/regex"
{
  echo '#![allow(dead_code)]'
  echo 'pub mod pressure {'; sed 's|^//!|//|' "$alg/conversions/pressure.rs"; echo '}'
  echo 'pub mod speed {'; sed 's|^//!|//|' "$alg/conversions/speed.rs"; echo '}'
  echo 'pub mod weight {'; sed 's|^//!|//|' "$alg/conversions/weight.rs"; echo '}'
  echo 'pub mod order {'; sed 's|^//!|//|' "$alg/conversions/order_of_magnitude_conversion.rs"; echo '}'
  echo 'pub mod lz77 {'
  echo 'use std::fmt;'
  sed -n '/^pub struct Token {/,/^}/p; /^impl fmt::Display for Token {/,/^}/p' "$alg/compression/lz77.rs"
  echo '}'
  echo 'pub mod ipv4 {'
  sed -n '/^pub enum Ipv4Error {/,/^}/p; /^impl std::fmt::Display for Ipv4Error {/,/^}/p' "$alg/conversions/ipv4_conversion.rs"
  echo '}'
  echo 'pub mod svc {'
  echo '#[derive(Debug)]'
  sed -n '/^pub enum SVCError {/,/^}/p; /^impl std::fmt::Display for SVCError {/,/^}/p' "$alg/machine_learning/support_vector_classifier.rs"
  echo '}'
  echo 'pub mod graph {'
  echo 'use std::fmt;'
  sed -n '/^pub struct NodeNotInGraph;/p; /^impl fmt::Display for NodeNotInGraph {/,/^}/p' "$alg/data_structures/graph.rs"
  echo '}'
  sed -n '/^pub fn all_rotations(/,/^}/p' "$alg/compression/burrows_wheeler_transform.rs"
  echo 'pub mod image_types {'
  echo 'use std::fmt::{self, Display};'
  bmp="$img/codecs/bmp/decoder.rs"
  echo '#[derive(Clone, Copy, Debug)]'; sed -n '/^enum ChannelWidthError {/,/^}/p; /^impl fmt::Display for ChannelWidthError {/,/^}/p' "$bmp" | sed 's/^enum/pub enum/'
  sed -n '/^enum DecoderError {/,/^}/p; /^impl fmt::Display for DecoderError {/,/^}/p' "$bmp" | sed 's/^enum/pub enum/'
  hdr="$img/codecs/hdr/decoder.rs"
  sed -n '/^enum LineType {/,/^}/p; /^impl fmt::Display for LineType {/,/^}/p' "$hdr" | sed 's/^enum/pub enum/'
  ico="$img/codecs/ico/decoder.rs"
  sed -n '/^enum IcoEntryImageFormat {/,/^}/p; /^impl fmt::Display for IcoEntryImageFormat {/,/^}/p' "$ico" | sed 's/^enum/pub enum/'
  jpg="$img/codecs/jpeg/encoder.rs"
  sed -n '/^enum EncoderError {/,/^}/p; /^impl fmt::Display for EncoderError {/,/^}/p' "$jpg" | sed 's/^enum EncoderError/pub enum JpegEncoderError/; s/^impl fmt::Display for EncoderError/impl fmt::Display for JpegEncoderError/; s/EncoderError::/JpegEncoderError::/g'
  tga="$img/codecs/tga/encoder.rs"
  sed -n '/^enum EncoderError {/,/^}/p; /^impl fmt::Display for EncoderError {/,/^}/p' "$tga" | sed 's/^enum EncoderError/pub enum TgaEncoderError/; s/^impl fmt::Display for EncoderError/impl fmt::Display for TgaEncoderError/; s/EncoderError::/TgaEncoderError::/g'
  pnm="$img/codecs/pnm/decoder.rs"
  sed -n '/^enum PnmHeaderLine {/,/^}/p; /^impl Display for PnmHeaderLine {/,/^}/p' "$pnm" | sed 's/^enum/pub enum/'
  sed -n '/^enum ErrorDataSource {/,/^}/p; /^impl Display for ErrorDataSource {/,/^}/p' "$pnm" | sed 's/^enum/pub enum/'
  err="$img/error.rs"
  echo '#[derive(Debug)]'
  sed -n '/^pub enum LimitErrorKind {/,/^}/p' "$err" | sed 's/crate:://g'
  echo '#[derive(Debug)] pub struct LimitError { pub kind: LimitErrorKind }'
  sed -n '/^impl fmt::Display for LimitError {/,/^}/p' "$err"
  echo '#[derive(Debug)] pub struct LimitSupport {}'
  echo '#[derive(Debug)]'; sed -n '/^pub struct Limits {/,/^}/p' "$src/image/src/io/limits.rs"
  echo 'const MAX_WIDTH_HEIGHT: i32 = 0xFFFF;'
  echo '}'
  echo 'pub mod imageproc_types {'
  sed -n '/^enum Color {/,/^}/p' "$src/imageproc/src/utils.rs" | sed 's/^enum/pub enum/'
  sed -n '/^fn colored(/,/^}/p' "$src/imageproc/src/utils.rs" | sed 's/^fn/pub fn/'
  echo '}'
  echo 'pub mod debug_types {'
  echo 'use std::fmt;'
  echo '#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]'
  sed -n '/^pub enum Level {/,/^}/p' "$src/log/src/lib.rs"
  echo '#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]'
  sed -n '/^pub enum LevelFilter {/,/^}/p' "$src/log/src/lib.rs"
  echo '#[derive(Copy, Clone, PartialEq, Eq, Debug)]'
  sed -n '/^pub enum Category {/,/^}/p' "$json/error.rs"
  echo '#[derive(Clone, Copy, Debug, PartialEq)]'
  sed -n '/^pub enum Round {/,/^}/p' "$src/libm/libm/src/math/support/env.rs"
  echo '#[derive(Clone, Copy, Debug, PartialEq, Eq)]'
  sed -n '/^pub struct Status(u8)/p' "$src/libm/libm/src/math/support/env.rs" | sed 's/Status(u8)/Status(pub u8)/'
  echo '#[derive(Copy, Clone, Debug, PartialEq, Eq)]'
  sed -n '/^pub enum Norm {/,/^}/p' "$src/imageproc/src/distance_transform.rs"
  echo '#[derive(Copy, Clone, Debug, Eq, PartialEq)]'
  sed -n '/^pub enum BorderType {/,/^}/p' "$src/imageproc/src/contours.rs"
  echo '#[derive(Copy, Clone, Debug, PartialEq, Eq)]'
  sed -n '/^pub enum Interpolation {/,/^}/p' "$src/imageproc/src/geometric_transformations.rs"
  echo '#[derive(Copy, Clone, Debug, PartialEq, Eq)]'
  sed -n '/^enum Orientation {/,/^}/p' "$src/imageproc/src/geometry.rs" | sed 's/^enum/pub enum/'
  echo '#[derive(Clone, Copy, Debug, Eq, PartialEq)]'
  echo '#[non_exhaustive]'
  sed -n '/^pub enum ChromaSubsampling {/,/^}/p' "$img/codecs/jpeg/encoder.rs"
  echo '#[derive(Clone, Copy, Debug)]'
  sed -n '/^pub struct TestPair {/,/^}/p' "$src/imageproc/src/binary_descriptors/brief.rs"
  echo '#[derive(Clone, Copy, Debug)]'
  sed -n '/^pub struct Point<T> {/,/^}/p' "$src/imageproc/src/point.rs"
  echo '}'
  {
    echo 'pub mod fmt_forward_types {'
    echo 'use std::fmt;'
    echo '#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]'
    sed -n '/^pub enum Level {/,/^}/p' "$src/log/src/lib.rs"
    echo '#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]'
    sed -n '/^pub enum LevelFilter {/,/^}/p' "$src/log/src/lib.rs"
    sed -n '/^static LOG_LEVEL_NAMES/p' "$src/log/src/lib.rs"
    echo 'impl Level { pub fn as_str(&self) -> &'"'"'static str { LOG_LEVEL_NAMES[*self as usize] } }'
    echo 'impl LevelFilter { pub fn as_str(&self) -> &'"'"'static str { LOG_LEVEL_NAMES[*self as usize] } }'
    sed -n '/^impl fmt::Display for Level {/,/^}/p' "$src/log/src/lib.rs"
    sed -n '/^impl fmt::Display for LevelFilter {/,/^}/p' "$src/log/src/lib.rs"
    echo 'pub enum RegexError { Syntax(String), CompiledTooBig(usize) }'
    sed -n '/^impl core::fmt::Display for Error {/,/^}/p' "$rx/src/error.rs" | sed 's/impl core::fmt::Display for Error/impl core::fmt::Display for RegexError/; s/Error::Syntax/RegexError::Syntax/g; s/Error::CompiledTooBig/RegexError::CompiledTooBig/g'
    sed -n '/^enum DecoderError {/,/^}/p' "$img/codecs/ico/decoder.rs" | grep -v '^    ///' | sed 's/^enum DecoderError/pub enum IcoDecoderError/; s/format: IcoEntryImageFormat/format: super::image_types::IcoEntryImageFormat/'
    sed -n '/^impl fmt::Display for DecoderError {/,/^}/p' "$img/codecs/ico/decoder.rs" | sed 's/impl fmt::Display for DecoderError/impl fmt::Display for IcoDecoderError/; s/DecoderError::/IcoDecoderError::/g'
    echo '}'
  }
  echo 'pub mod itertools_debug {'
  echo 'use std::fmt;'
  sed -n '/^macro_rules! debug_fmt_fields/,/^}/p' "$src/itertools/src/impl_macros.rs"
  echo '#[derive(Clone, Debug)]'
  sed -n '/^pub struct DedupEq;/p' "$src/itertools/src/adaptors/coalesce.rs"
  echo '#[derive(Debug)]'
  sed -n '/^pub struct NoCount;/p' "$src/itertools/src/adaptors/coalesce.rs"
  echo '#[derive(Debug)]'
  sed -n '/^pub struct WithCount;/p' "$src/itertools/src/adaptors/coalesce.rs"
  echo '#[derive(Clone)]'
  sed -n '/^pub struct DedupKey<F>(F);/p' "$src/itertools/src/adaptors/coalesce.rs" | sed 's/DedupKey<F>(F)/DedupKey<F>(pub F)/'
  echo '#[derive(Clone)]'
  sed -n '/^pub struct DedupPred2CoalescePred<DP>(DP);/p' "$src/itertools/src/adaptors/coalesce.rs" | sed 's/DedupPred2CoalescePred<DP>(DP)/DedupPred2CoalescePred<DP>(pub DP)/'
  sed -n '/^impl<DP> fmt::Debug for DedupPred2CoalescePred<DP> {/,/^}/p' "$src/itertools/src/adaptors/coalesce.rs"
  sed -n '/^impl<F> fmt::Debug for DedupKey<F> {/,/^}/p' "$src/itertools/src/adaptors/coalesce.rs"
  echo '#[derive(Clone)]'
  sed -n '/^pub struct MapSpecialCaseFnOk<F>(F);/p' "$src/itertools/src/adaptors/map.rs" | sed 's/MapSpecialCaseFnOk<F>(F)/MapSpecialCaseFnOk<F>(pub F)/'
  sed -n '/^impl<F> std::fmt::Debug for MapSpecialCaseFnOk<F> {/,/^}/p' "$src/itertools/src/adaptors/map.rs"
  echo '#[derive(Clone)]'
  sed -n '/^pub struct MapSpecialCaseFnUpdate<F>(F);/p' "$src/itertools/src/adaptors/map.rs" | sed 's/MapSpecialCaseFnUpdate<F>(F)/MapSpecialCaseFnUpdate<F>(pub F)/'
  sed -n '/^impl<U> std::fmt::Debug for MapSpecialCaseFnUpdate<U> {/,/^}/p' "$src/itertools/src/adaptors/map.rs"
  echo '#[derive(Clone)]'
  sed -n '/^    pub struct ByFn<F>(pub(crate) F);/p' "$src/itertools/src/duplicates_impl.rs" | sed 's/^    //; s/ByFn<F>(pub(crate) F)/ByFn<F>(pub F)/'
  sed -n '/^    impl<F> fmt::Debug for ByFn<F> {/,/^    }/p' "$src/itertools/src/duplicates_impl.rs"
  echo '#[derive(Clone)]'
  sed -n '/^pub struct GroupingMapFn<F>(F);/p' "$src/itertools/src/grouping_map.rs" | sed 's/GroupingMapFn<F>(F)/GroupingMapFn<F>(pub F)/'
  sed -n '/^impl<F> std::fmt::Debug for GroupingMapFn<F> {/,/^}/p' "$src/itertools/src/grouping_map.rs"
  echo '}'
  echo 'pub mod image_errors_debug {'
  echo 'use std::fmt;'
  echo '#[derive(Copy, PartialEq, Eq, Debug, Clone, Hash)]'
  sed -n '/^pub enum ExtendedColorType {/,/^}/p' "$img/color.rs"
  echo 'pub struct TryFromExtendedColorError { pub was: ExtendedColorType }'
  sed -n '/^impl fmt::Debug for TryFromExtendedColorError {/,/^}/p' "$err"
  sed -n '/^impl fmt::Display for TryFromExtendedColorError {/,/^}/p' "$err"
  echo '#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]'
  sed -n '/^pub enum NormalForm {/,/^}/p' "$img/images/flat.rs"
  echo '#[derive(Copy, PartialEq, Eq, Debug, Clone, Hash)]'
  sed -n '/^pub enum ColorType {/,/^}/p' "$img/color.rs"
  echo '#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]'
  sed -n '/^pub enum Error {/,/^}/p' "$img/images/flat.rs"
  sed -n '/^impl fmt::Display for Error {/,/^}/p' "$img/images/flat.rs"
  echo '#[derive(Debug)]'
  echo 'pub struct NormalFormRequiredError(pub NormalForm);'
  echo 'impl fmt::Display for NormalFormRequiredError {'
  echo '    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {'
  echo '        write!(f, "Required sample buffer in normal form {:?}", self.0)'
  echo '    }'
  echo '}'
  echo '}'
  echo 'pub mod serde_shims {'

  echo 'use std::fmt;'
  echo 'pub struct KeyClassifier; pub struct ValueVisitor; pub struct NumberVisitor; pub struct MapVisitor;'
  echo 'pub trait ExpectingShim { fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result; }'
  echo 'impl ExpectingShim for KeyClassifier {'
  sed -n '1353,1355p' "$json/value/de.rs" | sed 's/^    //'
  echo '}'
  echo 'impl ExpectingShim for ValueVisitor {'
  sed -n '33,35p' "$json/value/de.rs" | sed 's/^            //'
  echo '}'
  echo 'impl ExpectingShim for NumberVisitor {'
  sed -n '415,417p' "$json/number.rs" | sed 's/^            //'
  echo '}'
  echo 'impl ExpectingShim for MapVisitor {'
  sed -n '525,527p' "$json/map.rs" | sed 's/^            //'
  echo '}'
  echo '}'
  echo 'pub fn serde_expecting_texts() -> Vec<(&'\''static str, String)> {'
  echo '    use serde_shims::*;'
  echo '    vec!['
  echo '        ("value__de__KeyClassifier_expecting(KeyClassifier { })", format!("{}", ShimDisplay(KeyClassifier))),'
  echo '        ("value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor_expecting(ValueVisitor { })", format!("{}", ShimDisplay(ValueVisitor))),'
  echo '        ("_number__Number_as_serde__Deserialize__de____deserialize__NumberVisitor_expecting(NumberVisitor { })", format!("{}", ShimDisplay(NumberVisitor))),'
  echo '        ("_map__Map_alloc__string__String__value__Value__as_serde__Deserialize__de____deserialize__Visitor_expecting(Visitor { })", format!("{}", ShimDisplay(MapVisitor))),'
  echo '    ]'
  echo '}'
  echo 'use serde_shims::ExpectingShim;'
  echo 'struct ShimDisplay<T: ExpectingShim>(T);'
  echo 'impl<T: ExpectingShim> std::fmt::Display for ShimDisplay<T> {'
  echo '    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { self.0.expecting(f) }'
  echo '}'
} > "$probe/src/fmt_sources.rs"
{
  sed -n '786,827p' "$src/log/src/lib.rs" | sed 's/^enum/pub enum/; s/^    fn get/    pub fn get/'
} > "$probe/src/log_sources.rs"
{
  sed -n '144,157p' "$src/json/src/value/index.rs" | sed "s/^struct Type/pub struct Type/; s/(&'a Value)/(pub \&'a Value)/"
} > "$probe/src/json_type_original.rs"
{
  echo 'use std::borrow::Cow;'
  sed -n '1406,1414p' "$src/json/src/value/de.rs"
  echo '}'
  echo 'pub fn content_after_new<'"'"'a>(value: Cow<'"'"'a, str>) -> String {'
  echo '    let deserializer = BorrowedCowStrDeserializer::new(value);'
  echo '    deserializer.value.into_owned()'
  echo '}'
} > "$probe/src/cow_json_sources.rs"
{
  echo 'use image::ExtendedColorType;'
  echo 'pub struct AvifColorFixture { pub inner: u8 }'
  echo 'impl AvifColorFixture {'
  sed -n '144,146p' "$src/image/src/codecs/avif/encoder.rs" | sed 's/^    fn set_color/    pub fn set_color/'
  echo '}'
  echo 'pub fn set_color_probe(color: ExtendedColorType) -> u8 {'
  echo '    let mut fixture = AvifColorFixture { inner: 7 };'
  echo '    fixture.set_color(color);'
  echo '    fixture.inner'
  echo '}'
} > "$probe/src/avif_color_sources.rs"
{
  echo 'use gif::{DisposalMethod, Frame};'
  echo 'mod animation { pub use image::Delay; }'
  sed -n '421,441p' "$src/image/src/codecs/gif.rs" | sed 's/^struct FrameInfo/pub struct FrameInfo/; s/^    \([a-z_]*\):/    pub \1:/; s/^    fn new_from_frame/    pub fn new_from_frame/'
  echo '}'
  echo 'pub fn parts_from_frame(frame: &Frame) -> (u32, u32, u32, u32, DisposalMethod, u32) {'
  echo '    let info = FrameInfo::new_from_frame(frame);'
  echo '    (info.left, info.top, info.width, info.height, info.disposal_method, info.delay.as_millis())'
  echo '}'
} > "$probe/src/gif_frame_sources.rs"
{
  echo 'use image::codecs::pnm::PnmHeader;'
  echo 'use image::ExtendedColorType;'
  sed -n '26,30p' "$src/image/src/codecs/pnm/encoder.rs"
  sed -n '40,80p' "$src/image/src/codecs/pnm/encoder.rs" | sed 's/^struct/pub struct/; s/^enum/pub enum/; s/^    \([A-Za-z_][A-Za-z0-9_]*\):/    pub \1:/'
  echo 'use std::fmt;'
  echo 'use crate::ArbitraryTuplType;'
  sed -n '308,316p' "$src/image/src/codecs/pnm/header.rs" | sed 's/^                //; s/^struct/pub struct/; s/(&'"'"'a Option/(pub \&'"'"'a Option/'
  echo "impl<'a> CheckedHeader<'a> {"
  echo '    pub fn header(&self) -> &PnmHeader {'
  sed -n '573p' "$src/image/src/codecs/pnm/encoder.rs"
  echo '    }'
  echo '}'
} > "$probe/src/pnm_snapshot_sources.rs"
{
  echo 'use std::cmp::Ordering;'
  echo 'use std::num::NonZeroU32;'
  sed -n '228,309p' "$src/image/src/animation.rs" | sed 's/^    fn closest_bounded_fraction/pub fn closest_bounded_fraction/'
  sed -n '331,392p' "$src/image/src/animation.rs" | sed 's/^struct Ratio/pub struct Ratio/; s/^    fn new/    pub fn new/; s/^    const fn from_whole/    pub const fn from_whole/'
  echo 'impl Ratio {'
  echo '    pub fn parts(&self) -> (u32, u32) { (self.numer, self.denom.get()) }'
  echo '}'
} > "$probe/src/animation_sources.rs"
{
  echo 'use image::ColorType;'
  echo 'use zune_core::colorspace::ColorSpace as ZuneColorSpace;'
  echo 'pub fn color_type_from_jpeg(colorspace: ZuneColorSpace) -> ColorType {'
  sed -n '184,195p' "$src/image/src/codecs/jpeg/decoder.rs"
  echo '}'
  sed -n '199,206p' "$src/image/src/codecs/jpeg/decoder.rs" | sed 's/^fn to_supported_color_space/pub fn to_supported_color_space/'
} > "$probe/src/jpeg_color_sources.rs"
cp benchmarks/typed_asserts.rs "$probe/src/"
{
  sed -n '/^const AES_WORD_SIZE:/p; /^fn bytes_to_word(/,/^}/p' "$src/Rust/src/ciphers/aes.rs" | sed 's/^fn/pub fn/'
  sed -n '/^const U8BITS:/p; /^fn h2b(/,/^}/p' "$src/Rust/src/hashing/sha3.rs" | sed 's/^fn/pub fn/'
  sed -n '/^fn add_then_div(/,/^}/p' "$src/itertools/src/tuple_impl.rs" | sed 's/^fn/pub fn/'
} > "$probe/src/assert_helpers.rs"
{
  echo 'use the_algorithms_rust::geometry::Point;'
  sed -n '/^const B:/p; /^const W:/p; /^macro_rules! iterate {/,/^}/p; /^type State =/p; /^fn state_new(/,/^}/p; /^fn state_copy(/,/^}/p; /^fn rho(/,/^}/p' "$alg/hashing/sha3.rs" | sed 's/^type/pub type/'
  sed -n '/^fn base85_to_10(/,/^}/p' "$alg/ciphers/base85.rs"
  sed -n '/^fn char_to_value(/,/^}/p' "$alg/conversions/roman_numerals.rs"
  echo 'pub struct HillCipher; impl HillCipher {'
  sed -n '/^    fn mod_inverse(/,/^    }/p' "$alg/ciphers/hill_cipher.rs" | sed 's/^    fn/    pub fn/'
  echo '} use std::f64::consts::E;'
  sed -n '/^fn tanh(/,/^}/p' "$alg/math/gaussian_error_linear_unit.rs"
  sed -n '/^ *fn round_to_decimals(/,/^ *}/p' "$alg/math/least_square_approx.rs" | sed 's/^ *fn/fn/'
  sed -n '/^ *fn round_up_to_decimal(/,/^ *}/p' "$alg/math/trig_functions.rs" | sed 's/^ *fn/fn/'
  sed -n '/^    fn factorial(/,/^    }/p' "$alg/math/trig_functions.rs" | sed 's/^    fn/fn/'
  sed -n '/^fn perpendicular_distance(/,/^}/p' "$alg/geometry/ramer_douglas_peucker.rs"
  sed -n '/^fn gradient_magnitude(/,/^}/p' "$src/imageproc/src/gradients.rs"
  sed -n '/^fn limit_string_len(/,/^}/p' "$src/image/src/codecs/hdr/decoder.rs"
} | sed 's/^fn/pub fn/' > "$probe/src/search_helpers.rs"
cp benchmarks/typed_searches.rs "$probe/src/"
