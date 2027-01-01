# Native checks for the MIR fallback

The four fixtures exercise all 154 MIR entries on the [pinned crates](../sources.json)
without declaring a host layer. The 6,538 ordinary translations have a
separate ABI and are outside this count. Of the 154 entries, 23 use
hand-written, source-checked Blood implementations for the concrete
interfaces listed below. The general implementations remain available.

After [generating the packages](../../docs/status.md#typed-library-inventory),
run the following from the repository root. The audit uses fresh temporary
copies containing only the generated code and the named MIR fixture.

```sh
for name in Rust imageproc itertools image; do
    python3 benchmarks/mir/audit.py "port-$name" "$name" > "$name.mir.json" || exit 1
done
```

The audit traverses `calls` through `mir_helpers` and checks the union of
imported services against each entry's `needs`. It runs the native tests,
then uses `ba.py body-coverage` to insert a temporary assertion at each
independent entry, one assertion per run. Pass `--jobs 4` to run four
isolated compiler processes. Each `reached_by` list names the tests
that trapped at that exact site. This also covers indirect calls such as
`AhoCorasick::new` calling `build_suffix`. The original files stay unchanged.

When a root has a hosted alternative,
the audit checks its Rust name, parameter and result types, tag, reachable
imports and declared services. Each alternative appears under `mir_helpers`
and is excluded from the count of original bodies.

To confirm independence at compile time, run the fixtures again with
[without_host.py](without_host.py). It removes the MIR service declarations
and unreachable helpers from a temporary copy, checks that all MIR source
entries are still present and compiles the copy with a fresh database.
All 67 native tests passed with those declarations and 682 helpers removed.

```sh
for name in Rust imageproc itertools image; do
    python3 benchmarks/mir/without_host.py "port-$name" "$name" || exit 1
done
```

| Fixture | Independent / MIR | Native tests | Behavior exercised |
| --- | ---: | ---: | --- |
| [Rust](Rust.blood) | 19 / 19 | 11 | Constructor arguments, shared UTF-8 trie, suffix links, recursive formatting, skip list updates and drops, list insertion, least squares, clock replay, genetic search, small-field operations and timers |
| [imageproc](imageproc.blood) | 10 / 10 | 6 | Line iteration, pixel writes, projective transforms, gradient histograms, DCT and perceptual hashes |
| [itertools](itertools.blood) | 8 / 8 | 4 | Initialized array prefixes, range indexing, lazy lookahead, compact debug output |
| [image](image.blood) | 117 / 117 | 46 | BiLevel dithering, layout and component dispatch, readers, hook registration, buffers, EXR metadata, enumeration, rectangular views, owned crops, QOI, EXIF, ICC, color transforms, filters, in-memory files, TIFF and OpenEXR I/O, AVIF encoding, GIF, ICO, APNG and color tables |

## Supported inputs

Read the [arena ABI](../../skills/blood-anything/references/automation.md#mir-fallback)
and each entry's `mir.layout`. Of the 154 independent entries, 150 use
specific representations. These cases do not establish support for arbitrary
types, side effects or alternate trait implementations.

- The skip list uses `u64` keys and values. Supply a seed in `cx` for each
  insertion. The generated code draws the level from a seeded generator.
  Formatting writes to a byte vector. List elements use `cx` values 0, 1
  and 2 for unsigned integers, signed integers and borrowed strings respectively.
- Linked-list insertion accepts `u64` elements. The slot indexed by `cx` holds
  the byte vector for the debug line on interior insertion. It displays the
  previous successor as an aligned arena address. The fixture walks both
  links and compares that address with the actual successor.
- Least squares accepts a borrowed slice of finite `(f64, f64)` records and
  a nonnegative degree. It builds the normal equations with the Rust MIR
  closures, then uses Givens rotations and back substitution. The test
  checks descending coefficients and a zero column. Use the hosted path
  for other input types or ill-conditioned problems where factorization
  and rounding order matter.
- The educational Diffie-Hellman constructor replays a nonzero UNIX
  timestamp in nanoseconds supplied in `cx`. The pinned Rust example uses
  the subsecond nanoseconds as the scalar. Never use this for actual key
  generation. Group constants are read from the verified Rust source.
  Big integers are vectors of little-endian u32 limbs.
- The small-field examples use a record `[P, A, B]` at slot `cx`. Supply a
  prime from 5 through 65,521 and a nonsingular curve. Signed coefficients
  are stored in their low 64 bits. `baMirPointNext` advances the iterator.
  The recording hasher appends a flag and two little-endian i64 values.
  The modular square-root example accepts a nonzero signed input of
  magnitude less than the odd prime (3 through 65,521). It uses `cx` as a
  seed. Either valid root can be returned.
- The genetic solver uses u32 chromosomes, population size zero or at least
  two, Hamming weight as fitness and ascending order (comparator tag zero).
  Two distinct indices form a tournament. Mutation flips a single bit.
  Crossover combines the parents at one cut. The two independent StdRng
  slots start as u64 seeds. The test compares two successive runs of three
  generations with Rust, including the final odd-sized populations.
- Sleep sort schedules real 20 ms per unit delays in one cooperative
  executor. A timed receive parks the executor between deadlines. The
  implementation visits equal deadlines in input order. Use the general
  implementation to observe thread creation or OS scheduling races.
- Iterators use finite input sequences in logical order. The slice index
  context selects `usize`, `Range`, `RangeFrom`, `RangeTo`, `RangeFull`,
  `RangeInclusive` or `RangeToInclusive` in order from 0 to 6. The compact
  debug fixture uses `Range<usize>` with integer keys and items.
- Packed buffers store width, height, a phantom field, color metadata and
  channel storage in that order. Each channel occupies one slot. Pass the
  channel count in `cx` for generic views. Dynamic crop infers it from the
  concrete pixel type. Dithering uses the local BiLevel color map over
  `Luma<u8>` with `cx = 1`. For CICP dispatch, `baMirColorContext` encodes source
  and destination layouts and a component type. The dispatch fixture checks
  the selected reference in all 48 combinations. Separate fixtures exercise
  the selected transforms on sample buffers.
- The pixel consumers collect, count or split and collect a complete sequence
  in serial order. No worker pool or arbitrary Rayon callback is provided.
  Reader tests use a byte cursor. The EXR test reads existing metadata.
- Decoder registration and lookup share the slot returned by
  `baMirHookRegistry` in one arena. Keys are byte strings and hooks are
  opaque handles without custom destructors. The registry does not invoke
  the hook or share state between processes.

## Image inputs

- QOI uses the pinned 0.4.1 codec conventions, with RGB8 and RGBA8 pixels.
  Pass a borrowed byte slice to `load_from_memory`. A writer is an address
  of an initially empty byte sequence. Writes append to that sequence.
  `baMirQoiOpen` returns the concrete decoder. For generic pixel buffers
  set `cx` to 3 or 4. `baMirNextFrame` advances the boxed Rust iterator
  returned by `into_frames`. There is no extension hook in this mode.
- `baMirVolume` creates a private in-memory directory. Use `baMirPath` with
  that volume and a byte string to open the same file across calls.
  Names are compared byte for byte. The inferred QOI suffix ignores ASCII
  case. Use the hosted alternative for disk I/O or other file formats.
- The metadata tests attach separate header blocks to a decoder. QOI files
  themselves contain neither EXIF nor ICC. The reader accepts TIFF EXIF
  orientation entries in either byte order and RGB monitor ICC v2/v4
  profiles with XYZ connection space and a CICP tag. The ICC reader is
  limited to extracting that tag. It does not perform color transforms.
- `as_mut_bytes` requires packed little-endian bytes in buffer field 4.
  A mutable view aliases those bytes and excludes trailing storage. The
  TIFF and AVIF cast helpers take `baMirPodContext(width, offset)`, with
  widths 1, 2, 4 or 8 bytes and the input offset relative to alignment.
  Borrowed lengths count samples. Owned storage counts bytes.
- TIFF writing uses an empty seekable byte vector and one uncompressed
  little-endian strip. The encoder record contains the writer pointer,
  optional ICC bytes and optional XMP bytes. For `write_tiff`, use the
  `ExtendedColorType` tag in `cx`. Supported layouts are gray, RGB and
  RGBA at 8 bits, 16 bits and 32-bit float. Width and height must be
  positive and the file must fit in classic TIFF offsets.
- TIFF reading uses `baMirStreamDecoder` on a borrowed slice. It accepts
  classic little-endian TIFF with contiguous uncompressed strips, matching
  sample depths and no predictor. The test reads the nine encoder layouts
  and rejects a truncated strip. Reading advances the IFD cursor.
- The AVIF input adapter borrows RGB8/RGBA8 or converts supported gray and
  16-bit formats to RGBA8. `convert_into` takes the source DynamicImage
  tag in `cx`. The separate AVIF writer accepts a record containing an
  empty writer pointer and `baMirWords(10, 100)` for speed and quality.
  It encodes one RGB8 sRGB image with both dimensions in 1..=8. It uses
  an 8x8 DCT with edge replication, AV1 adaptive range coding and an
  identity color matrix. The translator imports the initial probabilities
  from verified rav1e 0.8.1. No Rust encoder is needed at runtime.
- GIF uses in-bounds frames, default RGBA options, global or local palettes
  and a borrowed stream. The decoder shares its reader and repeat count
  across metadata and frame calls. It expands LZW codes and processes
  transparency, disposal, interlacing and delays.
- ICO reads a borrowed slice. It prefers the largest area and then the
  highest bit depth. Supported entries contain noninterlaced RGBA8 PNG
  or a 40-byte DIB header with uncompressed 24- or 32-bit bottom-up rows.
  A 24-bit bitmap uses the optional AND mask. Strict mode checks dimensions.
- APNG uses `baMirStreamDecoder` and noninterlaced RGBA8 input. It inflates
  filtered frames and handles offsets, blending, disposal and delays. The
  pinned Rust implementation takes complete canvas-width chunks starting
  at the rectangle origin. For a nonzero x it skips an incomplete final
  row, even when the frame rectangle itself fits. The test checks this
  behavior against Rust. The separate row blend helper also accepts gray
  and RGB, with optional alpha at 8 or 16 bits.
- OpenEXR uses a single uncompressed scanline part, f32 RGB or RGBA,
  unit sampling and identical zero-origin display and data windows.
  The decoder honors the optional alpha preference. The encoder takes a
  one-field record holding the empty writer pointer. `write_buffer` uses
  that pointer directly.
- The Moxcms adapter builds immutable transfer descriptors for the same
  profiles as the color fixtures. `build_transforms` accepts four optional
  RGB/RGBA descriptors, four f32 fallback descriptors, standard sRGB
  luminance coefficients and a component group in `cx` (0, 1 or 2).
  An incomplete set returns `None`.
- The color fixtures support full-range RGB with sRGB primaries, identity
  matrix and either sRGB or linear transfer. Keep float channels in [0, 1].
  Use `baMirColorContext(src, dst, component)` for the generic buffer API,
  with RGB, RGBA, Luma and LumaA numbered 0 through 3 and u8, u16 and f32
  numbered 0 through 2. In-place conversion requires equal layouts.
  Use the hosted path for other profiles. `DynamicImage::to` instead takes
  a destination image tag in `cx`. Transfer and resampling calculations
  can differ from external libraries near rounding thresholds. A separate
  comparison of both transfer directions over all 48 layout and component
  combinations used four pixels per case. The 320 u8 channels matched Rust
  exactly. The largest observed absolute differences were 5 out of 65,535
  for u16 and 0.000132 for f32. These observations apply to those samples.
- Hue rotation, unsharp masking and the five resize filters use u8 channels
  with `cx` from 1 to 4. Dynamic hue rotation derives the layout from the
  image. Dynamic resize-to-fill supports nonempty nearest-neighbor inputs.
  The pure `from_par_fn` fixture gives one triple of u8 coefficients per
  channel and evaluates `bias + x * dx + y * dy` modulo 256 in serial order.
- The mask helper takes the two matching `as_luma*` and `to_luma*` selectors
  as scalar tags 0, 4 or 8 for u8, u16 or f32. It borrows when the input
  depth matches and allocates converted samples otherwise.

## Image processing inputs

The histogram fixture uses a contiguous array of f32 bins and checks every
output byte in signed and unsigned mode. Projections use four finite point
pairs. An 8 by 8 one-sided Jacobi SVD solves the system in f64. The fixture
checks the normalized f32 matrices within a relative and absolute tolerance
of 1e-5 and verifies singular cases.

The image comparison fixtures use one f32 slot per grayscale sample and
`cx = 1`. The row DCT uses a reference to its width as the plan, with one
row of scratch storage in addition to the input row. This direct DCT-II
takes quadratic time per row. The two-dimensional version handles both
owned and borrowed images. The tests compare coefficients to rustdct
within 2e-6 and require the exact 64-bit hashes from Rust on six sizes
and three uniform images. Floating-point reduction order can affect bits
near the threshold on other inputs.

A successful native probe proves the test entered a function. Neither the
number of probes nor the number of tests measures branch coverage or full
Rust equivalence.

## Independent AVIF check

With FFmpeg built with libdav1d and the generated image package on Linux,
run the following command from the repository root.

```sh
python3 benchmarks/mir/avif_roundtrip.py port-image
```

The check compiles a fresh Blood program and decodes each output file in
a separate process. The 64 patterned images cover all supported dimensions.
They allow two levels of error per channel. Eight constant images must be
exact. These 72 comparisons are separate from the native test count.
