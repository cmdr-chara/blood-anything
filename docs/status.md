# Test status

| Area | Evidence | Limits |
| --- | --- | --- |
| [Native CLI conversion](../tests/test_conversion.py) | 14 input cases across Python and JS/TS commands, including UTF-16 lengths, nonzero exits and stderr. A mismatching numeric input rejects the conversion. | Linux x86-64, Blood 0.0.23 and Node.js 24.13.1, UTF-8 and bounded integer operations |
| [Function workers](../skills/blood-anything/references/conversion.md) | Two C functions, one Bash predicate, 2,002 calls on one exported worker, a separate 64-bit boundary batch and rejection of a changed executable | Signed 64-bit inputs, Boolean or signed 64-bit result, manual Bash port |
| [Ruby and Go conversion](../tests/test_conversion.py) | Differential runs on Ruby 3.0.2 and Go 1.18.1, native Blood length assertions, signed division and a rejected wrong port | Blood 0.0.23, Linux x86-64, bounded arithmetic, scalar UTF-8 subset |
| [Function protocol](../tests/test_function_protocol.py) | Python, Node.js 24 JS/TS, Ruby, PHP 8.1, Perl, Lua 5.4, Bash and argv wrapper. [Caller tests](../tests/test_caller_link.py) cover drift, edits, digest failure and rollback | Linux, single function per process. [Runtime limits](../skills/blood-anything/references/conversion.md#compare-named-functions-over-json) |
| [Verification](../tests/test_verification.py) | Native mutation runs, calibration, contracts, frozen cases, direct Rust comparisons and per-body probes | Blood 0.0.22 and 0.0.23 on Linux |
| [Build targets](../tests/test_cli.py) | Native Linux and WASI execution, 32 Windows x64 LLVM modules compiled to AMD64 COFF objects on Linux with Blood 0.0.25 and Clang 19 | Windows native execution remains untested |
| CLI | 65 tests across CLI, bridges, MCP and Blood examples | Small trusted programs on Linux |
| Rust → Blood | Two compiled programs, seven matching inputs | Newline counting only |
| Language notes | Written guidance | Guidance alone does not provide an adapter |
| [Blood patterns](../skills/blood-anything/references/idioms.md) | Three executable examples for list clipping, validation and parsing | Isolated tests with Blood 0.0.23 on Linux |
| Benchmarking | Wall, CPU and peak RSS with a 32 MiB allocation regression test | See also [per-export timings](../benchmarks/README.md) |
| Native FFI | Rust scaffold and Blood exports compiled for Rust, C, Python, Go and Node.js. [Binding tests](../tests/test_bridge.py) exercise Java 11, Kotlin 2.1.21 and C# with Mono 6.8 | Linux x86-64, scalar results and byte buffers |
| MCP | SDK client, access modes, resource discovery, generation, compilation, replay and mismatch detection | stdio with Python MCP 1.29.0 |
| Translation | Four functions, 128 generated comparisons and a separate MCP translation test | Numeric subset only |
| Typed Rust translation | 16 generated functions, 192 comparisons across six numeric exports, native Blood tests for mutation and error handling | macOS arm64, Python 3.12, Blood 0.0.19, rustc 1.101.0-nightly (2026-10-01 toolchain) |
| Live HTTP | Local GET and HEAD, mismatch, sampling, overload, candidate downtime, request rejection | Explicit loopback paths only |
| Flat Rust modules | Parallel builds, incremental reuse, changed dependency, edited cache and cycles | Separate packages |
| UI | React component compared across nine states at each of two viewport sizes, desktop build and pixel thresholds | One JSX fixture, no general UI equivalence |

CI targets Linux and macOS with Blood and Windows with Python-only tests. Check individual job results before claiming support. Use the example script to exercise the real compiler. A passing gate covers recorded cases and sampled challenges.

Blood 0.0.25 passed 52 tooling tests and matched 0.0.23 on 32 recorded inputs and six boundary cases, including shuffled calls. On the generated libraries, 2,311 native tests passed across TheAlgorithms, imageproc, itoa, ryu, regex, log, json and libm. All 1,358 pz-rs tests passed. The checker rejected two mutable borrows in itertools and reported nine immutable borrows and four escaping views in image. The current ten-library inventory uses Blood 0.0.28.

## Rust CLI comparisons

On Linux x86-64 with Blood 0.0.28, the driver translated all 11 application functions in as-tree 0.12.0, including `main`. The test workspace included sources for lscolors, ansi_term and atty. A hand-written Blood host supplied stdin, files and terminal services and called the exported entry point. Rust and Blood agreed in 3,948 comparisons of stdout, stderr and exit status after normalizing the executable path in errors. Inputs included invalid UTF-8, CRLF, missing files, symlinks, permission bits, colors and invalid arguments.

The hexyl 0.16.0 workspace translated 45 of 52 functions. The printer matched Rust in 20,000 cases including partial reads and failing writes. The ripgrep 14.1.1 workspace translated 1,289 of 2,064 functions. These counts exclude external dependencies. Both applications still need work before they can run end to end.

## Cargo workspace translation

Use `translate --rustc --workspace` with a Cargo manifest and a fresh destination. On Linux x86-64, nightly-2026-10-01 and Blood 0.0.23, the public [pz-rs revision](https://github.com/H4ZM47/pz-rs/tree/1049195dbbef05fd72a2dead13ce44478d17441f) produced 14,780 checked bodies out of 29,796 (49.60%) across 49 libraries and one binary. The remaining 15,016 bodies have TODOs. The checked subset includes 1,172 of 1,560 bodies in `pz-core` (75.13%) and 844 distinct cross-target caller/callee pairs across the workspace. These counts cover default features and exclude generated specializations and derives.

The first workspace run on this revision generated 6,083 checked bodies, including 312 in `pz-core`. The current port passed 4,573 native Blood tests with test providers. The [workspace oracle](../benchmarks/pz_workspace_oracle.rs) generated 1,248 of these tests with 23,800 assertions, including direct calls to generic `GameCharacter<I>` getters, chat settings, table operations, radial menu angles and serialization. In a separate run, all 22 infallible getters tested with conflicting borrows trapped as expected.

~~~sh
git clone https://github.com/H4ZM47/pz-rs.git ../pz-rs
git -C ../pz-rs checkout 1049195dbbef05fd72a2dead13ce44478d17441f
python3 skills/blood-anything/scripts/ba.py translate --rustc --workspace ../pz-rs/Cargo.toml pz-port
(cd pz-port && blood check --json --all-errors)
python3 -m unittest discover -s tests -p test_typed_workspace.py
~~~

The differential test uses a small Cargo workspace with a renamed dependency, a generic identity function, mutation and error propagation. It compares Rust and Blood after updating a nested boxed field through an imported view. Hidden fields stay in Rust. Shared ownership, interior mutability and calls requiring trait witnesses still account for many TODOs in the public workspace.

For a scalar getter such as `self.st().x` where `st` only calls `self.state.borrow()`, the host can supply an `Option<StateView>` snapshot. Use `Some` with the projected fields when `try_borrow()` succeeds and `None` when it fails. The generated getter traps on `None`. This support is limited to owners with no ordinary visible fields and a local, nongeneric partial state. Guard returns, mutating accessors and accessors with other effects stay blocked.

For optional fields with a projected payload, the host supplies `Option<ChildView>`. A read through `as_ref().unwrap()` traps on `None`. For `Option<Rc<T>>` fields the view can expose presence alone as `Option<()>`. Supply `Some(())` when the handle exists. Reads of the handle and mutations of the field remain blocked.

### Shared allocations and serialization in pz-rs

For a fresh text split followed by `filter` and `collect`, the driver evaluates the receiver and separator before capturing the inline predicate. It visits each field once, including empty fields. The [path tests](../benchmarks/pz_path_filters.rs) compare parent directories, mod metadata and save names with Rust. The [constructor tests](../benchmarks/pz_constructors.rs) read private fields in copies of the pinned modules and compare cell order after repeated insertions, spawn points, item IDs and template maps.

String range lookups evaluate the receiver and bounds once in Rust order. The driver checks both UTF-8 boundaries and guards inclusive endpoints against overflow before slicing. The [audio tests](../benchmarks/pz_audio_guid.rs) compare all 16 GUID bytes and malformed inputs, including a 32-byte string with a split Unicode scalar. The [fall tests](../benchmarks/pz_fall_proof.rs) compare two resets with Rust, including speed bits, damage flags, severity, character ID and kind. Unrelated fields of the character view use inert values derived from the translated declarations.

Stored mutable split iterators evaluate the text and separator once and advance each cursor independently. The [spawn parser](../benchmarks/pz_client_spawn.rs) compares nine inputs with Rust, including Unicode whitespace, missing coordinates and signed integer limits. The [map tests](../benchmarks/pz_metadata.rs) track bounding coordinates after each of nine filenames and compare path bytes for every accepted header. A match on UTF-8 decoding can discard an unused error payload. The driver checks guards and closure captures before discarding it.

The translator tracks independent character iterators in mutable tuple bindings. It evaluates both inputs from left to right, stores separate positions and advances each cursor on demand. The [text tests](../benchmarks/pz_text_case.rs) check Unicode case comparisons and the partial font map when parsing fails. The [constructor tests](../benchmarks/pz_constructors.rs) compile the original sprite module to inspect private cache state. Additional parser tests check nested JSON values and cursor positions, along with language file reads and UTF-8 errors.

The translator now encodes a Unicode scalar with `String::from(char)`. The [placeholder tests](../benchmarks/pz_text_placeholders.rs) compare sets with Rust on five inputs including repeated markers and multibyte characters. The [decoder tests](../benchmarks/pz_workspace_oracle.rs) check all 47 truncated lengths and nine complete packets, including NaNs, negative zero and trailing bytes. They compile the pinned private decoder with stand-in types for the elements of two empty vectors. Other tests cover translator credits, filesystem call order, debug configuration, map ownership, zones and sprites.

The [RakNet tests](../benchmarks/pz_raknet_control.rs) compare decoded control messages and the reader position after each of 114 truncations of a mixed IPv4 and IPv6 address list. The [lighting tests](../benchmarks/pz_lighting_proof.rs) compare buffer swaps, visibility and session errors. The [action tests](../benchmarks/pz_action_context_proof.rs) check event order, duplicate filtering and stable transition sorting. The [caller tests](../benchmarks/pz_action_callers_proof.rs) compare event order on characters and avatars and the effect of attack direction on knockdown state. The [ordered set tests](../benchmarks/pz_btree_debug.rs) compare log profile commands and getters on sets prepared by the Rust script loader.

The [controller tests](../benchmarks/pz_controller_input.rs) exercise 29 input snapshots. The [path tests](../benchmarks/pz_file_names.rs) compare 23 Unix paths byte for byte and check an invalid cell index separately. The [camera tests](../benchmarks/pz_camera_frame.rs) compare exact float bits for HUD camera selectors. The [digit escape tests](../benchmarks/pz_digit_escapes.rs) compare 17 inputs with the original Rust helper.

The [world key tests](../benchmarks/pz_lua_world_keys.rs) compare 18 keys across four pairs of thread-local generation counters. The [font tests](../benchmarks/pz_text_manager.rs) compare selection, line height and SDF flags for empty and populated managers. They supply only the font fields used by those operations. The [font metrics tests](../benchmarks/pz_font_metrics.rs) compare glyph lookup, kerning and measurements in GUI and headless modes. The [overlap tests](../benchmarks/pz_basements.rs) include a separate malformed input that triggers the same bounds check in both languages.

The [XML tests](../benchmarks/pz_char_patterns.rs) check entity recovery, element trees and cursor positions. The [Option tests](../benchmarks/pz_option_callbacks.rs) compare text parsing, moodle levels and packed bone transforms bit for bit. Private methods come from the pinned checkout. Some fixtures use just the fields those methods read. Three cases check the 64 cells of a new chunk level. The [private state tests](../benchmarks/pz_private_state.rs) compare default animation variables and pending saves after each request, including duplicates and blocked requests.

Default [float display](../tests/test_fmt_float_display.py) uses the shortest digits from the exponential formatter and places the decimal point without an exponent. The [library fixtures](../benchmarks/typed_generics.rs) compare color and depreciation errors, annual depreciation amounts and YIN frequencies with Rust. The [controller fixtures](../benchmarks/pz_input_callers.rs) check float strings and XML output.

The default `e` and `E` formatters now use the shortest decimal representation for each float width. The [numeric tests](../tests/test_numeric_text.py) cover rounding ties, subnormal values, signed zeros, special values and single evaluation of the input. Explicit precision remains blocked. The [workspace tests](../benchmarks/pz_float_text.rs) compare ten formatting functions on 22 inputs each. The [Bullet tests](../benchmarks/pz_bullet_transforms.rs) compare all four quaternion components and the full transformation matrices and origins by bit pattern.

The [character cursor tests](../tests/test_char_peekable.py) exercise repeated lookahead and consumption of Unicode scalars in `chars().peekable()`. This enables `is_subsequence` in TheAlgorithms and `split_lines` in PZ. The workspace oracle compares 13 strings with mixed line endings and checks Bullet velocities, impulse pools, suspension, hinge constraints, skeleton poses and ballistics against Rust. The helpers for private methods extract source from the pinned revision.

The workspace tests compare formatted values from `pz-core`, Lua colors and attributes, 16 tooltip updates and 14 custom air-time inputs with Rust. The [vehicle tests](../benchmarks/pz_bullet_vehicle.rs) pass a test world to the generic `RaycastVehicle::ray_cast_in` and compare the ray endpoints, returned depth and wheel state on hits and misses.

The [cone-twist tests](../benchmarks/pz_bullet_cone.rs) compare rotation, twist angle, axes, limits and constraint row counts with Rust. They cover all six configurations with both `calc_angle_info2` and `get_info1`, plus the early return for the obsolete solver. The [animation tests](../benchmarks/pz_anim_float_calls.rs) check the four variable types, safety descriptions and the state after writes to character and zombie variables, including read-only slots.

Local closures accept the standard shared coercions from `String` to `str` and from `Vec<T>` to `[T]` for elements that can be copied without observable clone effects. The [closure tests](../tests/test_closure_snapshot_args.py) check argument order, repeated borrows and mutations between calls. The [byte tests](../tests/test_string_into_bytes.py) compare the UTF-8 bytes returned by `String::into_bytes` and subsequent edits with Rust. These changes enable the erosion formatter, four crafting input methods and `synch_with_outfit`.

The [geometry tests](../benchmarks/pz_clipper_proof.rs) compare the order of equal keys in both generic sort implementations, seven triangle scans and all eight vertices of a polygon intersection. The fixture calls the translated sweep steps and `build_path64` directly because `execute_internal` is still blocked.

The shared `Option` iterator fixtures compare 35 cases with Rust. The [hearing tests](../benchmarks/pz_hearing.rs) exercise both simulation wrappers and the distance check. The [lighting tests](../benchmarks/pz_lighting_levels.rs) check all 64 cells per level, the order of released IDs and eight player configurations. The [zone and contact tests](../benchmarks/pz_zone_contacts.rs) check traversal order with prefilled outputs. The [vehicle tests](../benchmarks/pz_vehicle_chunks.rs) cover server and player maps, missing chunks and negative coordinates.

Three [animation event tests](../benchmarks/pz_anim_events.rs) compare four named events, all five local event variants and the order of a prepopulated queue after two global events. The [lookup tests](../benchmarks/pz_lookup_tables.rs) compare character variables, radio decomposition, sprite faces and registry keys. The [six world map tests](../benchmarks/pz_worldmap.rs) check renderer defaults, option lookups, zoom bounds, resets and transitions. For private transition fields, the fixture derives expectations from the public zoom bounds and the input arguments. Another 36 tests compare JSON values, errors and the parser state after reading strings and simple values. The [41 formatting tests](../benchmarks/pz_display.rs) compare I/O error messages in six libraries and base paths with mixed separators, Unicode and incomplete or invalid UTF-8. The [13 file operation tests](../benchmarks/pz_operations.rs) record 58 Rust calls during save folder migration, map backups and SQLite journal removal. The Blood providers verify the method, argument bytes and call order, then return each recorded result. The [24 file output tests](../benchmarks/pz_writes.rs) check paths, payload bytes, I/O errors and skipped writes in game saves, configuration files and recipe logs. Eight tests check the order of directory creation, including failures at the first, middle and last subdirectory. The [25 file tests](../benchmarks/pz_reads.rs) replay Rust reads and check save versions, streams, configuration options, active mods, texture assignments and radio translations, including partial state after parsing errors. The [21 metadata tests](../benchmarks/pz_metadata.rs) create files and directories in Rust and check the paths, count and order of Blood service calls for audio banks, tile definitions, depth maps, save files and URIs. Fifteen directory tests distinguish absent and empty paths and check each byte, including non-UTF-8 Unix names. The [27 byte parsing tests](../benchmarks/pz_bytes.rs) compare time zone transitions, nested RIFF chunks, Vorbis headers, material strings and the region buffer after truncated reads. The [14 slice tests](../benchmarks/pz_slice_ends.rs) compare datagram ranges, XML root and child updates, and draw batches across render passes with Rust. The [28 geometry tests](../benchmarks/pz_geometry.rs) compare plane fitting, pivot selection, noise and texture samples, the field of view, projected map edges, in-place vertex updates and triangulation order with Rust. Two tests compare the first and subsequent reads of the Git SHA and revision in both orders, including the contents of both cache fields. Four tests compare recipe skills, item requirements after a load error and spawn region paths. Fifteen XML tests compare cursor positions, prefix matches and error messages on complete and truncated prologs, including a UTF-8 BOM and Unicode comments. Three tests compare writes through optional vector elements in the renderer, body damage and world map. Six more cover numeric suffixes, Java division (including MIN / -1) and bounded pseudorandom sequences. The oracle checks normalized paths and file names, Steam IDs at the limits of u64, formatted Vector2 values and Java format strings including error variants and payloads. Three tests compare debug definitions, zone outfits and the order of distinct object names across regions. Two UTF-16 comparisons each cover 100 pairs of strings, including surrogate pairs and the endpoints of the Unicode range. Other tests check absent handles and a save request consumed exactly once. Tests interleave two thread-local random number generators across crate boundaries and compare the raw bits of colors and degradation values with Rust. Java reader cases check the cursor position after truncated input and compare floating-point results by bits. Cases include parser searches, bitwise float packet round trips, inventory item methods and the state returned by `SpriteModel::set`. Four network tests compare each returned writer and its receiver byte for byte after chained writes and check the final access-denied packet. Eight exercise `TableRef` length and emptiness, including the fallible getters during a write. Another 30 cover chat, Java maps, global objects and retired table values. It checks 48 pairs of table handles against `TableRef::ptr_eq` with no borrow, a reader or a writer. Rust owns the tables and assigns one token per allocation. Two more getters use snapshots after changes through aliases (seven preset limits and four frame indices). The three serialization tests compare 15 byte buffers, including supplementary Unicode characters. The table map and garbage collector remain in Rust.

Run from the repository root after translating the workspace above. The Rust oracle builds `pz-engine` and needs the native build dependencies of pz-rs.

~~~sh
oracle_dir=$(mktemp -d)
mkdir "$oracle_dir/src"
cp benchmarks/pz_workspace_oracle.rs "$oracle_dir/src/main.rs"
cp benchmarks/pz_geometry.rs "$oracle_dir/src/"
cp benchmarks/pz_slice_ends.rs "$oracle_dir/src/"
cp benchmarks/pz_worldmap.rs "$oracle_dir/src/"
cp benchmarks/pz_bytes.rs "$oracle_dir/src/"
cp benchmarks/pz_metadata.rs "$oracle_dir/src/"
cp benchmarks/pz_reads.rs "$oracle_dir/src/"
cp benchmarks/pz_writes.rs "$oracle_dir/src/"
cp benchmarks/pz_operations.rs "$oracle_dir/src/"
cp benchmarks/pz_display.rs "$oracle_dir/src/"
cp benchmarks/pz_lookup_tables.rs "$oracle_dir/src/"
cp benchmarks/pz_anim_events.rs "$oracle_dir/src/"
cp benchmarks/pz_clipper_proof.rs "$oracle_dir/src/"
cp benchmarks/pz_fall_proof.rs "$oracle_dir/src/"
cp benchmarks/pz_lighting_proof.rs "$oracle_dir/src/"
cp benchmarks/pz_action_context_proof.rs benchmarks/pz_action_callers_proof.rs "$oracle_dir/src/"
cp benchmarks/pz_btree_debug.rs benchmarks/pz_private_state.rs benchmarks/pz_raknet_control.rs "$oracle_dir/src/"
cp benchmarks/pz_core_defaults.rs "$oracle_dir/src/"
cp benchmarks/pz_translator_credits.rs "$oracle_dir/src/"
cp benchmarks/pz_text_placeholders.rs "$oracle_dir/src/"
cp benchmarks/pz_zones.rs "$oracle_dir/src/"
cp benchmarks/pz_constructors.rs benchmarks/pz_vehicle_render.rs benchmarks/pz_basements.rs benchmarks/pz_pass_target.rs "$oracle_dir/src/"
cp benchmarks/pz_text_case.rs "$oracle_dir/src/"
cp benchmarks/pz_client_spawn.rs "$oracle_dir/src/"
cp benchmarks/pz_audio_guid.rs "$oracle_dir/src/"
cp benchmarks/pz_path_filters.rs benchmarks/pz_option_callbacks.rs "$oracle_dir/src/"
pz_crates=$(realpath ../pz-rs/crates)
sed '/^\/\/!/d; s/^use crate::java;/use pz_fs::java;/' "$pz_crates/pz-fs/src/mods.rs" > "$oracle_dir/src/fs_mods.rs"
cp "$pz_crates/pz-clipper/src/cxxsort.rs" "$oracle_dir/src/clipper64_cxxsort.rs"
cp "$pz_crates/pz-clipper6/src/cxxsort.rs" "$oracle_dir/src/clipper6_cxxsort.rs"
sh benchmarks/pz_slice_ends.sh "$pz_crates" "$oracle_dir/src"
sh benchmarks/pz_lookup_tables.sh "$pz_crates" "$oracle_dir/src"
sh benchmarks/pz_core_defaults.sh "$pz_crates" "$oracle_dir/src"
sh benchmarks/pz_text_placeholders.sh "$pz_crates" "$oracle_dir/src"
sh benchmarks/pz_text_case.sh "$pz_crates" "$oracle_dir/src"
sh benchmarks/pz_client_spawn.sh "$pz_crates" "$oracle_dir/src"
sh benchmarks/pz_audio_guid.sh "$pz_crates" "$oracle_dir/src"
sh benchmarks/pz_gamepads_lines.sh "$pz_crates" "$oracle_dir/src"
sh benchmarks/pz_lighting.sh "$pz_crates" "$oracle_dir/src"
sed -n '/^pub struct ActionContextEvents {/,/^}/p; /^impl ActionContextEvents {/,/^}/p' "$pz_crates/pz-characters/src/character/state/action.rs" > "$oracle_dir/src/action_events.rs"
sed -i '1i#[derive(Clone, Debug, Default)]' "$oracle_dir/src/action_events.rs"
sed -n '/^fn read_internal(/,/^}/p' "$pz_crates/pz-network/src/raknet/connected.rs" > "$oracle_dir/src/read_internal.rs"
sh benchmarks/extract_pz_private_probes.sh "$pz_crates" "$oracle_dir/src"
cp benchmarks/pz_camera_frame.rs "$oracle_dir/src/"
cp benchmarks/pz_class_names.rs "$oracle_dir/src/"
sh benchmarks/pz_class_names.sh "$pz_crates" "$oracle_dir/src"
cp benchmarks/pz_lua_world_keys.rs benchmarks/pz_text_manager.rs "$oracle_dir/src/"
sh benchmarks/pz_lua_world_keys.sh "$pz_crates" "$oracle_dir/src"
cp benchmarks/pz_font_metrics.rs "$oracle_dir/src/"
sh benchmarks/pz_font_metrics.sh "$pz_crates" "$oracle_dir/src"
cp benchmarks/pz_digit_escapes.rs "$oracle_dir/src/"
sh benchmarks/pz_digit_escapes.sh "$pz_crates" "$oracle_dir/src"
cp benchmarks/pz_controller_input.rs benchmarks/pz_file_names.rs "$oracle_dir/src/"
sh benchmarks/pz_bullet_cone.sh "$pz_crates" "$oracle_dir/src"
cp benchmarks/pz_bullet_cone.rs benchmarks/pz_bullet_pose.rs benchmarks/pz_bullet_impulses.rs benchmarks/pz_bullet_vehicle.rs benchmarks/pz_bullet_velocity.rs "$oracle_dir/src/"
sh benchmarks/pz_bullet_impulses.sh "$pz_crates" "$oracle_dir/src"
sh benchmarks/pz_bullet_vehicle.sh "$pz_crates" "$oracle_dir/src"
sh benchmarks/pz_lua_float_calls.sh "$pz_crates" "$oracle_dir/src"
cp benchmarks/pz_anim_float_calls.rs benchmarks/pz_tooltip_air.rs benchmarks/pz_lua_float_calls.rs benchmarks/pz_core_float_calls.rs "$oracle_dir/src/"
sh benchmarks/pz_core_float_calls.sh "$pz_crates" "$oracle_dir/src"
cp benchmarks/pz_float_text.rs benchmarks/pz_input_callers.rs benchmarks/pz_bullet_transforms.rs "$oracle_dir/src/"
sh benchmarks/pz_controller_input.sh "$pz_crates" "$oracle_dir/src"
sh benchmarks/pz_file_names.sh "$pz_crates" "$oracle_dir/src"
cp benchmarks/pz_hearing.rs benchmarks/pz_lighting_levels.rs benchmarks/pz_vehicle_chunks.rs benchmarks/pz_zone_contacts.rs "$oracle_dir/src/"
sh benchmarks/pz_hearing.sh "$pz_crates" "$oracle_dir/src"
sh benchmarks/pz_lighting_levels.sh "$pz_crates" "$oracle_dir/src"
sh benchmarks/pz_zone_contacts.sh "$pz_crates"
sh benchmarks/pz_private_state.sh "$pz_crates" "$oracle_dir/src"
pathfind="$pz_crates/pz-pathfind/src"
sed -n '/^pub type SquareId =/p; /^pub type ChunkId =/p; /^pub struct ChunkLevel {/,/^}/p; /^impl ChunkLevel {/,/^}/p' "$pathfind/world.rs" > "$oracle_dir/src/chunk_level.rs"
sed -n '/^pub struct HlChunkLevel {/,/^}/p; /^impl HlChunkLevel {/,/^}/p' "$pathfind/high_level/hl_chunk_level.rs" > "$oracle_dir/src/hl_chunk_level.rs"
sh benchmarks/pz_char_patterns.sh "$pz_crates" "$oracle_dir/src"
sh benchmarks/pz_option_callbacks.sh "$pz_crates" "$oracle_dir/src"
for f in bytes util pool path request; do
    sed '/^\/\/!/d' "$pz_crates/pz-pathfind/src/$f.rs" > "$oracle_dir/src/pathfind_$f.rs"
done
sh benchmarks/pz_bytes.sh "$pz_crates" "$oracle_dir/src"
sed '/^\/\/!/d' "$pz_crates/pz-anim/src/xml.rs" > "$oracle_dir/src/xml.rs"
sed '/^\/\/!/d' "$pz_crates/pz-world-render/src/sprites.rs" > "$oracle_dir/src/sprites.rs"
for f in data regions; do
    sed '/^\/\/!/d' "$pz_crates/pz-world/src/isoregion/$f.rs" > "$oracle_dir/src/isoregion_$f.rs"
done
sed '/^\/\/!/d' "$pz_crates/pz-inventory/src/item_configurator.rs" > "$oracle_dir/src/item_configurator.rs"
sed '/^\/\/!/d' "$pz_crates/pz-text/src/template.rs" > "$oracle_dir/src/template.rs"
sed '/^\/\/!/d' "$pz_crates/pz-text/src/json.rs" > "$oracle_dir/src/json.rs"
sed -n '/^fn trim_trailing_number(/,/^}/p' "$pz_crates/pz-input/src/bindings.rs" > "$oracle_dir/src/numeric.rs"
sed -n '/^fn java_div(/,/^}/p' "$pz_crates/pz-lua-api/src/bind_radio.rs" >> "$oracle_dir/src/numeric.rs"
sed -n '/^fn residual(/,/^}/p; /^fn fit(/,/^}/p; /^fn solve3(/,/^}/p' "$pz_crates/pz-render/src/tile_depth/plane.rs" > "$oracle_dir/src/plane.rs"
sed -n '/^fn mix(/,/^}/p; /^fn hash(/,/^}/p; /^fn noise(/,/^}/p; /^fn level(/,/^}/p; /^pub fn .*_level(/,/^}/p' "$pz_crates/pz-iso-render/src/puddles/ground.rs" > "$oracle_dir/src/ground.rs"
sed -n '/^#\[derive(Clone, Copy, Debug, PartialEq)\]$/,/^impl Delaunay {/p; /^impl Delaunay {/,/^}/ { /^impl Delaunay {/!p; }' "$pz_crates/pz-worldgen/src/roads.rs" > "$oracle_dir/src/roads.rs"
sed -n '/^fn distance_sq(/,/^}/p; /^struct Calc</,/^}/p; /^impl Calc</,/^    fn square_in_view_cone(/p; /^    fn square_in_view_cone(/,/^    }/ { /^    fn square_in_view_cone(/!p; }' "$pz_crates/pz-iso-render/src/vispoly.rs" > "$oracle_dir/src/cone.rs"
echo '}' >> "$oracle_dir/src/cone.rs"
sed -n '/^fn frame_scale(/,/^}/p; /^struct Vtx {/,/^}/p; /^const EDGE_INSET:/p; /^fn inset_fracs(/,/^}/p' "$pz_crates/pz-world3d/src/mesh.rs" > "$oracle_dir/src/inset.rs"
sed -n '/^fn project(/,/^}/p; /^fn col(/,/^}/p; /^fn polygon_edge(/,/^}/p' "$pz_crates/pz-lua-api/src/worldmap/present.rs" > "$oracle_dir/src/edge.rs"
cat > "$oracle_dir/Cargo.toml" <<EOF
[package]
name = "pz-workspace-oracle"
version = "0.1.0"
edition = "2024"

[dependencies]
pz-anim = { path = "$pz_crates/pz-anim" }
pz-animals = { path = "$pz_crates/pz-animals" }
pz-model = { path = "$pz_crates/pz-model" }
pz-bullet = { path = "$pz_crates/pz-bullet" }
pz-character-model = { path = "$pz_crates/pz-character-model" }
pz-characters = { path = "$pz_crates/pz-characters" }
pz-classfile = { path = "$pz_crates/pz-classfile" }
pz-clipper = { path = "$pz_crates/pz-clipper" }
pz-core = { path = "$pz_crates/pz-core" }
pz-engine = { path = "$pz_crates/pz-engine" }
pz-entity = { path = "$pz_crates/pz-entity" }
pz-erosion = { path = "$pz_crates/pz-erosion" }
pz-fs = { path = "$pz_crates/pz-fs" }
pz-inventory = { path = "$pz_crates/pz-inventory" }
pz-iso-render = { path = "$pz_crates/pz-iso-render" }
pz-joml = { path = "$pz_crates/pz-joml" }
pz-kahlua = { path = "$pz_crates/pz-kahlua" }
pz-lighting = { path = "$pz_crates/pz-lighting" }
pz-lua-api = { path = "$pz_crates/pz-lua-api" }
pz-network = { path = "$pz_crates/pz-network" }
pz-pathfind = { path = "$pz_crates/pz-pathfind" }
pz-popman = { path = "$pz_crates/pz-popman" }
pz-input = { path = "$pz_crates/pz-input" }
pz-radio = { path = "$pz_crates/pz-radio" }
pz-ragdoll = { path = "$pz_crates/pz-ragdoll" }
pz-render = { path = "$pz_crates/pz-render" }
pz-sandbox = { path = "$pz_crates/pz-sandbox" }
pz-script-parser = { path = "$pz_crates/pz-script-parser" }
pz-scripts = { path = "$pz_crates/pz-scripts" }
pz-server-settings = { path = "$pz_crates/pz-server-settings" }
pz-sqlite = { path = "$pz_crates/pz-sqlite" }
pz-text = { path = "$pz_crates/pz-text" }
pz-ui = { path = "$pz_crates/pz-ui" }
pz-vehicles = { path = "$pz_crates/pz-vehicles" }
pz-video = { path = "$pz_crates/pz-video" }
pz-world = { path = "$pz_crates/pz-world" }
pz-worldgen = { path = "$pz_crates/pz-worldgen" }
pz-worldmap = { path = "$pz_crates/pz-worldmap" }
pz-world-render = { path = "$pz_crates/pz-world-render" }
EOF
cargo +nightly-2026-10-01 run --manifest-path "$oracle_dir/Cargo.toml" -- pz-port
(cd pz-port && blood check --json --all-errors --db "$oracle_dir/check.db" && BLOOD_NO_VERDICT_CACHE=1 blood test --engine native --db "$oracle_dir/native.db")
~~~

For a checked getter, supply a fresh snapshot from Rust for each call. A collection length can use `Option<u64>` with `.Some(0u64)` for an empty collection and `.None` for a conflicting borrow. Infallible getters trap on a conflict. The fallible table getters return `TableAccessError.Borrowed`. Separate fields have independent borrow states, so a write to the chat messages can coexist with a read of the chat settings.

The driver translates three JHashMap constructors and four record defaults. Direct Rust comparisons cover the generic constructors, four specializations, the stored hash functions and the initial state of Sounds, Container, Fitness and PlayerFields in 281 assertions. The generic `with_hasher` requires `V: Copy` in Blood.

A separate Rust comparison checked 128 `CharacterChat` values twice. Another 64 cases covered `Id<Connection>` and `ParticlesArray<Particle>` through the generated specializations and their callers. The generic `Id<T>` formatter also passed directly. The generic `ParticlesArray<T>` formatter remains a TODO.

The text view of a shared enum payload supports `Value::as_str`, `raw_tonumber` and `save_scalar` in `pz-kahlua`. Tests compare UTF-8 bytes and floating-point bits with Rust. Separate direct calls to generic `save_scalar` compare both output formats, the number of writes and the prefix committed before a writer error in 64 cases. Both versions panic on an invalid tag. The port adds a `TableSaveWriter` implementation for `Vec<u8>`.

Thread-local collection services keep the borrow guard alive across a field access or an operation on a field of the borrowed value. The host supplies the original key and shares its borrow state across projections of the same cell. In `pz-lua-api`, the generated `reset_session_handles`, `clear_unique_rds_spawned` and `reset_unique_rds_spawned` passed ten checks with list lengths from zero to thirteen. In two conflict cases the provider trapped before the active flag changed.

The generic character construction helper matched Rust on 256 inputs. The checks compared the six random draws, the final range request and every returned value.

The earlier run at `b15811d2` took 235.47 seconds for workspace translation and 8.91 seconds for native tests. Compared with `ae78f72`, that run retained all 13,038 earlier bodies and added 1,385. The workspace emits 455 implementation declarations, including Clone bounds for Fuse in `pz-popman` and `pz-animals`. The unused auxiliary type `Fuse<I>` and its empty `Clone` implementation disappeared from `pz-bullet` when the driver began lowering shared option iterators directly. The 64 changed receiver types now use complete records because the translator represents their ordered sets. They affect 27 methods on `LightingSession`, 18 on `LightingState`, 18 on `WorldLighting` and one on `PendingRender`. The new bodies include Clipper polygon operations, floating-point formatting, quaternion operations, vehicle suspension updates, collision manifold traversal, hearing range checks, lighting updates, zone selection, digit escape replacement, controller input, camera offsets, font measurements, file paths, pathfinder chunk initialization, XML entity decoding, script exception messages, control message decoding, action events, controller mapping reads, mod source detection and save names, audio GUID parsing, map header creation, spawn coordinate parsing, case-insensitive language lookup, font parsing, placeholder extraction, JSON object and array parsing, debug log configuration, animation events, zone construction and native request decoding. It emitted 270 of 282 requested instances. `GameItemEnv::new` passed separate Rust comparisons with and without item assets. Separate Rust comparisons cover 23 packet encodings and 28 cases for mannequin properties and skin names. Separate fixtures call the generic `channel_bits` directly with 11 sequences and compare `set_body_parts_last_state` with Rust for seven destination lengths. Rust fixtures check request map membership after additions, replacement and cancellation, and Java timestamps at second, millisecond, microsecond and nanosecond precision. Eighteen separate tests call both private map priority methods twice, checking duplicate names, missing directories and cyclic dependencies. Rust fixtures compare both square lookups, projected building lists through dynamic dispatch, spawn point reuse after clearing and cloned names after writes through an alias. Separate module tests compare 56 SQLite partitions, three direct calls to `merge_by<str>`, nine triangulations and seven mesh remapping cases with Rust. Four alarm scenarios compare the state and seven effect flags after each update. Log timestamps cover nine years including both `i64` extremes. Account timestamps cover a missing login, year 1, year 42, a leap day and the last second of year 9999. Other tests drain and reuse thread-local queues, distinguish the three states of `Option<Option<T>>` and compare float bits for water splashes, depth buffers and layered noise. The MT19937 test checks the output, cursor and four array entries after 1, 623, 624, 625 and 10,000 draws. It restores the 624-element array into a second generator with `copy_from_slice` and compares the next three draws across the wrap boundary. The translator requires matching fixed array lengths and scalar elements.

Compared with `9babfe4b`, `b15811d2` added 76 workspace bodies and retained all previous signatures. A native run with test providers passed 3,762 cases, including the 1,362 workspace tests. Rust comparisons check callback captures after registration, audio channel access under a mutex, deferred physics operations, thread-local clones and `Rc` identity.

Compared with `b15811d2`, the driver added 357 workspace bodies and retained all previous function signatures and 455 implementation declarations. The [host tests](../tests/test_typed_thread_local.py) exercise one-shot callbacks, callback replacement, shared and exclusive borrows, and ownership transfer across crates. The [constructor tests](../tests/test_typed_fmt_partial_empty.py) check that omitted fields start empty. The [loan wrapper tests](../tests/test_loan_wrappers.py) cover exclusive loans held in transparent wrappers. Two native tests exercised 25 AStar methods and compared 36 node states with Rust. Moving verified [optional snapshots](../tests/test_structural_snapshots.py) into returning branches added 45 pathfinding methods. Twenty-one native tests compared 2,121 observations and paths with Rust.

The [typed arena tests](../tests/test_typed_option_payload.py) exercise slot reuse through generic keys. Supporting these keys added 14 pathfinding bodies and 35 specializations. Nineteen native tests checked 478 pool operations and results. A separate ABI run matched Rust in 60 cases, including 36 panics that trapped in Blood.

For concrete local `Copy` elements with a safe snapshot, [slice membership](../tests/test_slice_contains.py) calls the `PartialEq` implementation selected by rustc. This added four pathfinding bodies and two specializations. Sixteen tests checked 260 results against Rust. A separate run compared 15 loops in 14 existing bodies with their previous behavior in 5,925 cases. All 96 ABI comparisons matched, including 38 Rust panics that trapped in Blood.

The [indexed slice tests](../tests/test_indexed_slice.py) check that shared views borrow the original vector and that writes through `IndexMut` reach the selected element, including a mutation before an error and a mutation inside a return expression. This added 12 pathfinding bodies and two specializations. The workspace now translates `ring_edges` and `graph_rects`. Seventeen native tests compared 574 results with Rust. A separate ABI run matched all 120 cases, including 76 panic and trap pairs.

The translator now uses the mutable view returned by `IndexMut` to assign nested fields and push into their vectors. The tests cover evaluation order and writes that precede an early return through `?`. This added seven pathfinding methods and eight specializations. The 24 native tests compared 1,755 observations of graph state with Rust. All 256 ABI cases matched, including 96 panic and trap pairs.

The [projected clone tests](../tests/test_derived_structural_clone.py) check that the translator evaluates a getter or index once and calls the concrete Rust `Clone` implementation for each field and vector element, including elements that implement `Copy`. This added six pathfinding methods and 19 specializations. The 32 native tests compared 4,548 observations with Rust. All 480 workspace ABI cases matched, including 268 panic and trap pairs.

The [iterator chain tests](../tests/test_typed_chain.py) check evaluation order and early exits for `Copy` elements. The translator advances two cursors on demand and evaluates a leading `std::iter::once` argument before borrowing the second slice. This added seven pathfinding methods and `PzbyBuilding::calculate_bounds`. The 23 new native tests compared 241 results with Rust. A separate ABI run matched 168 cases, including 48 panic and trap pairs.

For a move into a thread-local `RefCell`, the generated store service takes a ticket for one strong `Rc` reference. Its Rust provider consumes the ticket once, opens the original key and replaces the value under the exclusive borrow. The [host tests](../tests/rc_thread_host.rs) compare aliasing, reference counts, conflicts, destructor order and recovery after panic. Separate tests exercised 32 translated functions with two replacements each.

For reads from the same kind of slot, the provider holds the borrow while retaining one strong reference. An empty optional slot returns `None` without retaining a reference. Lazy getters run the resolved `Default` initializer under the exclusive borrow and release it before reporting an initializer panic. The tests cover 20 readers and four lazy getters, including retry after a panic.

For 17 direct `LocalKey<Rc<T>>` readers, the [host](../tests/rc_direct_host.rs) clones the reference on the calling thread. Seven other functions use the data address of an `Rc`. The [address provider](../tests/rc_address_host.rs) resolves the ticket to the live allocation even during an exclusive borrow of its payload.

For five more lazy getters, the Rust provider calls the resolved constructor under the exclusive borrow only when the slot is empty. The [field tests](../tests/rc_field_host.rs) check that reading a field through a temporary `Rc` releases the reference on both success and a borrow conflict. Together with their callers, these paths cover 23 more bodies in `pz-lua-api`.

The 48 `SharedBullet` methods require a Rust provider for the original physics world. Blood acquires an exclusive borrow, invokes the resolved method and releases the borrow before propagating an error or panic. The [ABI test](../tests/rc_dispatch_host.rs) compares bytes, alias conflicts, destruction and retry after a write followed by panic. Separate tests with a simulated physics provider cover 83 calls.

The generic `read_up_to` readers in `pz-fs` and `pz-sqlite` preserve the bounds of nested mutable slices. Across 1,800 comparisons with Rust, the tests checked each read request, the returned length or error, the final position and the bytes inside and outside the window.

The registry tests exercise thread-local maps cleared after loading Lua data. The service for each key delegates the borrow and collection operation to the host. A separate test updates one pose while two poses share an immutable skeleton.

The local graph tests construct `Rc<RefCell<T>>` inside the translated function. They check shared writes, conflicting borrows, weak upgrades, guard lifetimes and slot reuse for scalar and simple `Copy` payloads. Run `python3 -m unittest discover -s tests -p 'test_rc*.py'` for those cases and the input boundary tests.

### Additional Rust comparisons

For the six grapple methods and the preset setter, the Rust host holds one `RefCell` guard for the full call. It passes `None` on a borrow conflict and writes changed fields back through the same guard before releasing it. The [preset bridge](../benchmarks/pz_presets_host.sh) checks eight writes, object identity, two conflicts and recovery. Run `BLOOD_NO_VERDICT_CACHE=1 sh benchmarks/pz_presets_host.sh ../pz-rs pz-port`. Multiple guards, reentrant calls and early exits remain TODOs.

The [array oracle](../benchmarks/pz_array_patterns.rs) checks polygon vertices, camera occlusion and map tiles in 22 tests with 124 assertions. Build it as a Rust binary with path dependencies on `pz-iso-render`, `pz-render`, `pz-world3d` and `pz-worldmap` from the pinned workspace. Pass the port directory and a ZIP containing a single `pyramid.txt` with these two lines.

~~~text
bounds=-300 -128 540 650
imageSize=840 778
~~~

The [BooleanGrid oracle](../benchmarks/pz_boolean_grid.rs) runs as a Rust binary with the pinned `pz-render` dependency. Write stdout to `pz-port/grid_test.blood`. It compares 1,512 results across 27 tests, including widths around 32 and 64, invalid coordinates, fill and clear operations.

The following packages use separate checkouts and inventories. Translate each unmodified checkout before adding the Rust oracle to a scratch copy. Use `translate --rustc --workspace` on the root manifest for Chess TUI and ripgrep, and `translate --rustc` on the engine manifest for OpenFoot Manager.

| Source | Checked bodies | Native tests | Rust comparisons |
| --- | ---: | ---: | ---: |
| [Chess TUI](https://github.com/thomas-mauran/chess-tui/tree/cf5da9050939de8a52e944492b8cf9c239a3a392) | 150/511 | 66 | 4,126 |
| [ripgrep](https://github.com/BurntSushi/ripgrep/tree/af60c2de9d85e7f3d81c78601669468cf02dabab) | 1,207/2,095 | 3 | 12 |
| [OpenFoot Manager engine](https://github.com/openfootmanager/openfootmanager/tree/5ad9039343f7256bc44d160cffece45d920927c1/src-tauri/crates/engine) | 134/210 | 6 | 72 |
| [OpenFoot Manager domain](https://github.com/openfootmanager/openfootmanager/tree/5ad9039343f7256bc44d160cffece45d920927c1/src-tauri/crates/domain) | 118/168 | 4 | 84 |

- Copy the [Chess TUI example](../benchmarks/chess_tui_observations.rs) into `examples/` and redirect `cargo run --quiet --example chess_tui_observations` to `chess_test.blood` in the translated package. It checks all 4,096 pairs of squares and 30 character and notation cases.
- Append the [ripgrep oracle](../benchmarks/ripgrep_observations.rs) to `crates/ignore/src/dir.rs` and run `cargo test -p ignore --lib compare_matches`. Set `BA_OBSERVATIONS` to the absolute path of `selection_test.blood` in the port. Each variant exercises three generic predicates and the specialized `is_ignore`.
- Append the [engine oracle](../benchmarks/openfoot_observations.rs) to `src/live_match/observation.rs` in the engine crate and run `cargo test --lib compare_touchline` there. Set `BA_OBSERVATIONS` to the absolute path of `stock_test.blood` in the port. It checks the coach's decisions at six experience levels and twelve match minutes.
- Run `BA_OPENFOOTMANAGER_CHECKOUT=/path/to/openfootmanager python3 -m unittest discover -s tests -p test_openfootmanager_domain.py` to translate the domain crate and check dates, competitions, enum equality and the generic player movement constructor.

From each port, run `blood check --json --all-errors --db .check-db` followed by `BLOOD_NO_VERDICT_CACHE=1 blood test --engine native --db .native-db` with the generated test filename. Use fresh databases and verify that picked, executed and passed counts match the table.

### pz-joml

All 58 active source functions passed Blood checking both in isolation and in the linked workspace. The two generated Debug implementations still have TODOs. A Rust oracle calls all 55 public functions directly. They exercise three private helpers. The 59 native tests check 539 assertions, including bitwise float results, identity and affine inversion, ray hits and misses, and quaternion interpolation. Rust itself rejects non-axis vectors in the axis-only rotation routine. The oracle uses a supported axis.

Run from the repository root with the checkout above and a fresh destination.

~~~sh
python3 skills/blood-anything/scripts/ba.py translate --rustc ../pz-rs/crates/pz-joml/Cargo.toml joml-port
(cd joml-port && blood check --json --all-errors)
rustc +nightly-2026-10-01 --edition=2024 --crate-type=rlib --crate-name=pz_joml ../pz-rs/crates/pz-joml/src/lib.rs -o joml-port/libpz_joml.rlib
rustc +nightly-2026-10-01 --edition=2024 benchmarks/joml_oracle.rs --extern pz_joml=joml-port/libpz_joml.rlib -o joml-port/oracle
joml-port/oracle > joml-port/joml_test.blood
(cd joml-port && blood test --engine native)
~~~

## Typed library inventory

**On Linux x86-64 with Blood 0.0.30 the driver generated all 6,692 active source bodies across the ten [pinned libraries](../benchmarks/sources.json) with `--rustc --mir-fallback`.** The default `--rustc` mode generated 6,538 (97.70%). The optional [MIR fallback](../skills/blood-anything/references/automation.md#mir-fallback) generated the remaining 154. The number of MIR bodies that need host services fell from 152 to 96, then to 48, 23 and finally zero for the supported inputs. All 154 MIR entries ran in [native tests](../benchmarks/mir) without a provider. The Linux baseline at `6185539` generated 3,619 of the same 6,692 bodies.

All ten packages passed `blood check --json --all-errors`. The checker ignores TODO comments, so the inventory also checks each original entry in `translation.json`. All 2,603 [generated native tests](#runtime-comparisons-in-cargo-packages) and 67 [MIR tests](../benchmarks/mir) passed with Clang 20.1.8. No test was skipped or refused. The current inventory used Python 3.14.10 and rustc 1.101.0-nightly (`nightly-2026-10-01`). In the earlier Blood 0.0.23 run, separate fixtures passed 120 tests covering iterators (63), tuple images (41), image buffers (8), dependency MIR in `imageproc` (2), `RegexSet` and replacement forwarding plus iterator formatting (4), matrix indexing (1) and JSON reader construction (1). Ten negative cases trapped as expected, including integer overflow, out-of-bounds pixel access and a rectangular matrix transpose.

| Library | Active bodies | Default | Added by MIR | MIR without host | MIR needing host | Still blocked | Native tests passed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Rust | 1,337 | 1,318 | 19 | 19 | 0 | 0 | 497 |
| imageproc | 504 | 494 | 10 | 10 | 0 | 0 | 99 |
| itertools | 914 | 906 | 8 | 8 | 0 | 0 | 67 |
| itoa | 26 | 26 | 0 | 0 | 0 | 0 | 304 |
| ryu | 40 | 40 | 0 | 0 | 0 | 0 | 66 |
| regex | 311 | 311 | 0 | 0 | 0 | 0 | 73 |
| log | 81 | 81 | 0 | 0 | 0 | 0 | 26 |
| json | 1,009 | 1,009 | 0 | 0 | 0 | 0 | 621 |
| image | 1,441 | 1,324 | 117 | 117 | 0 | 0 | 275 |
| libm | 1,029 | 1,029 | 0 | 0 | 0 | 0 | 642 |
| **Total** | **6,692** | **6,538** | **154** | **154** | **0** | **0** | **2,670** |

The MIR columns count source bodies once each, including transitive service requirements. Of the 154 entries without a host, 150 specify layouts or concrete arguments in `mir.layout`. These include a skip list with unsigned 64-bit keys and values, memory-backed readers, sequential pixel consumers, cropped image copies and all 48 combinations of color layout and component type. The [runtime audit](../benchmarks/mir/audit.py) checks imports through the call graph and probes entry into each independent body. A probe detects execution of the entry point. It cannot establish equivalence for all inputs or implementations of a generic trait. The default column includes separate APIs that may also require a host.

The last 23 entries use [concrete Blood implementations](../skills/blood-anything/rustc/src/arena/bindings.rs) selected for the pinned Rust source files. Each exposes its binding in `mir.native_binding` and the original MIR implementation in `mir.hosted_alternative`. Across all runs, 96 entries retain this second path. The most recent audit compared the reachable import sets of all 23 general implementations with the preceding run. None lost a required operation.

The seven new Rust entries include a cooperative implementation of sleep sort with real deadlines, a bit-string genetic solver, small-field examples and a constructor that replays a recorded timestamp. The replay is an educational test fixture. It is unsuitable for generating keys. The [fixture notes](../benchmarks/mir#supported-inputs) describe the differences from the general Rust implementations.

The 16 new image entries cover color transform construction, GIF, ICO, APNG, TIFF, OpenEXR and AVIF. The native AVIF encoder accepts RGB8 sRGB images from 1 to 8 pixels on each side. FFmpeg with dav1d decoded 72 outputs, including all 64 dimensions. The maximum absolute error was one level over 5,424 channel values. The pinned Rust decoder read all f32 channel bytes from RGB and RGBA EXR files written by Blood. The [image fixtures](../benchmarks/mir#image-inputs) document the exact formats and limits. Use the hosted path for other profiles, larger AVIF images and operating-system files.

The [standalone tests](../tests/test_mir_fallback.py) compare a captured loop and 128-bit arithmetic with Rust. They also check mutation through a returned reference, independent copies, generic calls with and without a host, destructor requirements, an out-of-bounds trap and rejection of an overlapping union and its caller. These checks cover selected behavior. The 100% figure measures source body translation and static checking.

Compared with `8e87d53e`, the default mode emits 367 more source bodies. Each previously translated body is still present. A [text range test](../tests/test_string_sort_last.py) also checks the ownership fix that lets the Burrows–Wheeler transform in TheAlgorithms/Rust pass Blood checking.

The [metadata comparisons](../tests/test_image_metadata_blocks.py) check 192 successive reads across EXIF, ICC, IPTC and XMP. The driver replaces a borrowed enum payload at the original call site. A second read sees the cached bytes, the retained format hint or the replacement error. The caller lends the metadata buffers and decoder separately. A [shared attribute view](../tests/test_object_callback.py) borrows a one-element slice of the original record. Different receivers for the query and callback and repeated uses of the same function pointer remain unsupported.

The [set](../tests/test_hash_set_order.py) and [map](../tests/test_hash_key_order.py) comparisons cover ant colony optimization and stable matching. For each borrowed input and invocation the host supplies the actual Rust visit order through `BaSetOrder_u64` or `BaMapOrder_str`. The driver checks membership, length and uniqueness before reusing the sequence for the duration of the shared loan. Those checks cannot establish the original order by themselves. This path accepts immediately copied integer set elements or cloned string keys. It excludes mutable owners and escaping references.

The [seam carving tests](../tests/test_select_prefix.py) compare the selected paths, image dimensions and pixel values with Rust. For indexed selection the caller implements `BaSelectNthIndices_u64` using Rust's partition order and the generated key accessor. The tests replay the Rust partition and check the keys. The mutable prefix stays attached to the original vector. The seven native cases include drawing vertical seams by energy. The driver accepts the whole channel array of a transparent integer pixel when the verified `image` 0.25.9 MIR proves the borrow. A partial slice remains unsupported.

The [prefix tests](../tests/test_projected_try_for_each.py) compare 50 cases for `strip_prefix` and `strip_prefix_by`. The generated code preserves the rejected item and the cursor position. Reborrowing requires a local initialized by `IntoIterator::into_iter` with the standard iteration behavior. The [adapter tests](../tests/test_adapter_collect.py) compare 24 collections through `MapSpecialCase`, `FilterOk` and `FilterMapOk`. The caller implements the iterator's collection operation for the destination type, including early termination. The translated closure supplies the mapping or predicate.

The [fractional knapsack comparisons](../tests/test_unstable_float_projection.py) check result bits, comparator calls and debug output. A `BaUnstableTuple_f64_f64` service runs Rust's unstable sort using the generated floating-point comparator. The ordering of ties and the comparison that encounters an unordered value depend on the host's sort. Tests include a NaN trap.

The [tail comparisons](../tests/test_itertools_tail.py) cover 30 suffixes and 30 combinations of skipping, taking and folding. The deque cursor retains logical order. The driver requires default iterator dispatch where it replaces skipping with repeated polls.

The [alpha channel comparisons](../tests/test_image_color_conversions.py) add 60 cases. An immediately consumed `Cow` in a [checked match arm](../tests/test_cow_payload.py) borrows a matching image buffer and constructs an owned conversion only when the variant differs. This does not support a standalone helper that returns a borrowed or owned buffer.

The [Gaussian blur tests](../tests/test_image_gaussian_chunks.py) exercise eight image cases and 20 cursor examples. Zipping a local cursor with exact chunks preserves the final poll of the left cursor. The driver also checks four generic blur bodies using the component type of the intermediate pixel. The native tests run the concrete versions. The inventory excludes the 72 additional specializations of the blur routines.

The [product and heap merge comparisons](../tests/test_nested_cursor.py) cover two Cartesian product constructors and four ways to construct an ordered merge, including both `Itertools` methods. The driver tracks both the item and cursor of the inner iterable. The caller implements conversion, iteration, cloning and the merge predicate as required by the signature. Unrelated associated types and unsupported constraints on the inner iterator stay blocked.

The [noise tests](../tests/test_imageproc_noise.py) check eight grayscale and RGB images, including direct mutation and empty buffers. They compare a digest of 32,768 pairs of normal and uniform samples with Rust. The driver requires the verified dependency versions and features, including `rand` 0.10.5 and `rand_distr` 0.6.0. It keeps a local seeded `StdRng` and uses `BaFfi` for the math library. It rejects an unverified generator and unsupported distributions.

The [geometry tests](../tests/test_imageproc_mir_oracle.py) check the order of the convex hull vertices and the minimum area rectangle against Rust. The [lookahead tests](../tests/test_slice_peekable.py) cover repeated peeks and exhaustion. The returned points are owned. A live reference into a changing cursor remains unsupported.

The [circular mask tests](../tests/test_successors.py) compare the number and order of points at nine radii from 0 to 255. The driver accepts `successors` with integer or integer tuple state and immutable integer captures. Each cloned cursor starts from the same optional value. Stepping evaluates the callback before passing the current item to the consumer.

The [iterator assertion tests](../tests/test_option_pair_assert.py) compare eight successes and 42 mismatches with Rust. Three more cases check when the formatter runs. A mismatch formats each present item before trapping. Blood reports the trap without Rust's panic text.

The [permutation tests](../tests/test_itertools_permutations.py) compare 20 input lengths and selection sizes, including repeated calls after exhaustion. The driver accepts indexing that forwards directly to an owned vector. It keeps borrowed indices attached to the current variant and skips writing back the old fields when the iterator replaces its state. Changed index arguments, extra effects and aliased mutable fields stay blocked.

The [local hash traversal tests](../tests/test_hash_local_order.py) compare topological sorting and breadth-first cycle detection with Rust. For each traversal the host supplies the Rust visit order through `BaHashVisit.snapshot`, expressed as indices into the current Blood key list. Blood rejects out-of-range, duplicate or missing indices. A valid permutation alone does not establish which order Rust used.

[Product iteration](../tests/test_nested_option_rows.py) covers `MultiProduct::next` and `last` with observable clones and a custom terminal operation. Nested optional state is written back on early exits. Access to the owner during the loan and arbitrary replacement of the outer slot remain unsupported. [Tuple windows](../tests/test_prefixed_collect.py) preserve the leading item and borrow the remaining cursor. Circular windows still require a suitable implementation for `Cycle<I>`.

The [bilinear comparisons](../benchmarks/typed_traits.rs) cover 48 samples, including single-pixel and empty images, boundary points and invalid coordinates. The driver keeps [captured local arrays](../tests/test_local_array_capture.py) and [zipped array reads](../tests/test_projected_array_zip.py) inside the mutable channel borrow. [Row edits](../tests/test_symbolic_row_edits.py) and [scalar conversions](../tests/test_scalar_result_witness.py) cover arena allocation and symmetric kernel preparation. The scalar implementation must be supported by the resolved dependency MIR.

The [interleaving tests](../tests/test_chunk_stream.py) check complete output groups and untouched slots when input planes differ in length. The [BMP tests](../tests/test_mutable_cursor_fields.py) exercise single-field loans and traversal of complete mutable rows in both directions. Skipping rows on the custom mutable iterator remains unsupported. The [PNM comparisons](../benchmarks/typed_witness.rs) check reader position, read count and dimensions for P1 through P7 and compare seven failure cases. [Byte scans](../tests/test_io_bytes_scan.py) require a mutable reader borrow. A stored scan needs a literal seed and a closure without captures.

For [byte conversion](../tests/test_bytemuck_identity_cast.py), the driver verifies `bytemuck` 1.25.2. A direct match return snapshots the selected slice in target byte order. The owned conversion preserves truncation and accepts a failed vector cast only when the error branch copies exactly the returned buffer. Intermediate non-identity slice views and observable error handlers stay blocked. [Callback tests](../tests/test_forwarded_callbacks.py) check dispatch and preservation of the source pixel during brightness and contrast adjustments.

The [BRIEF and oriented FAST tests](../tests/test_imageproc_distributions.py) compare descriptor bits, sampling pairs, corner positions, scores and orientation bits with Rust. With the verified thread RNG feature, `make_rng::<StdRng>` consumes eight little-endian words from `BaRandom`. The [distribution tests](../tests/test_rand_distributions.py) check word consumption and the `num-traits/std` requirement for `Normal<f32>`. Sampling runs in Blood with math calls through `BaFfi`.

The [Huffman tests](../tests/test_huffman_compression.py) exercise ties in heap construction and repeated entries during decoding. The host supplies the original key order through `BaMapOrder_u32`. The driver checks membership, uniqueness and length before visiting the map. The [autocomplete tests](../tests/test_boxed_map_cursor.py) compare 104 queries in order. Each recursive visit needs its own permutation. A missing edge stops the lookup without cloning a node.

The [circular window tests](../tests/test_cycle_collect.py) compare circular tuple windows through a single `Cycle<I>` substitution. The [merge tests](../tests/test_merge_fold.py) check nine reductions with a forwarded callback and the exhausted state of a fused iterator. A direct [shared field getter](../tests/test_typed_borrows.py) can return a view tied to its owner. Blood rejects mutation of that owner while the view remains live. Overloaded field dereferences need their own proof.

The [reader probes](../tests/test_image_derived_default_probes.py) open eight paths on Unix, including a missing file, an empty extension and a non-UTF-8 extension. The host supplies `BaFileLines` with the original encoded path. The adapter retains the file handle and an owned copy of each nonempty extension. The [byte tests](../tests/test_bytemuck_identity_cast.py) check scalar bit patterns, including signed zero and NaN payloads. Generic copies need a `BaPodBytes` implementation. Unaligned reads require the exact byte count.

The [JPEG tests](../tests/test_image_jpeg_decoder.py) lend the decoder separately from its cached information. The host implements the external decoder operations and the debug formatter for unsupported schemes. The [PNG tests](../tests/test_png_reader.py) track source and reader handles separately. A consuming dependency call retires its source token even if it fails. The host owns the external objects and returns a fresh reader handle on success. These checks cover adapters and error paths. They do not implement external codecs.

The [BMP cursor tests](../tests/test_mutable_cursor_fields.py) exercise skipped rows, exhaustion and byte counts across errors. The [HDR tests](../tests/test_hdr_scanlines.py) check mutable chunks, trailing bytes and the position of a borrowed iterator after a zip. The [column filter](../tests/test_image_filter_symmetric_row.py) covers the 32-, 16- and 4-element paths and a three-element remainder in one row. The `BaRustSize` witness supplies Rust layout sizes for generic `Copy` arguments. The driver uses rustc's target sizes for primitive scalars. The [sample transfer tests](../tests/test_slice_reader.py) use a shared nested view and compare eight strided and out-of-bounds inputs.

The [descriptor matcher](../tests/test_imageproc_binary_descriptors.py) uses a copyable descriptor and snapshots shared entries while updating candidate buckets. Ten comparisons use a custom `u32` descriptor. They leave the concrete `BriefDescriptor` implementation untested. The [range tests](../tests/test_std_rng_range.py) check the verified `rand` 0.10.5 implementation and the position of the generator after sampling.

Both [result processors](../tests/test_result_slot.py) transfer a local result slot into a temporary cursor. After the single callback, the driver writes back its final error before handling the callback output. The 51 native comparisons include early stops and forwarded callbacks. A callback that can return a loan of the local slot remains unsupported.

The [thumbnail tests](../tests/test_image_thumbnail.py) check all 12 dynamic image formats, including 36 scenarios with direct generic calls. Accumulator conversions need the projected type's numeric operations. In [horizontal and vertical sampling](../tests/test_boxed_fn_fields.py), a private boxed kernel is represented by a tag only if all constructors select local functions without captures and all reads invoke the selected function directly. Ten [comparisons with Rust](../tests/test_image_sampling_passes.py) run both sampling passes on RGBA8 data with the five filters. The generic `resize` wrapper still depends on `copy_from`.

The [PNM writer tests](../tests/test_pnm_checked_headers.py) compare output bytes and errors with Rust for 12 header and sample combinations. They call `encode_impl` on aligned samples. The checked header is available only after a successful write.

The [chunk comparisons](../tests/test_shared_item_impl.py) check 75 steps through buffered iterators and clone a partially consumed queue. A concrete implementation of a higher-ranked trait over a borrowed item can use a shared entry point when the method is independent of the item's value and type. For cloning, the host must supply a live shared guard for the state, or `None` if an exclusive borrow prevents it. The caller implements the clone of the unconsumed portion of each vector iterator, including Rust's specialization for copyable elements. The index is read after the other clone operations.

The [JPEG encoder tests](../tests/test_jpeg_encoder.py) compare six files produced by Rust. The driver uses jpeg-encoder 0.7.1 on 64-bit targets. It extracts the default code lengths and symbols from the verified release and generates the lookup tables in Blood. Tests compare all four tables, the quality threshold for chroma subsampling and the byte contents and size limits of ICC and Exif segments. These operations preserve the writer. Eight additional cases compare JPEG write dispatch, byte counts, size and color errors and writer failure. The [consuming closure](../tests/test_once_tail.py) must be called directly in a tail position. The caller implements `BaJpegEncode` using the pinned encoder for compression. It receives the complete configured writer and a temporary view of the pixels.

The [AVIF configuration tests](../tests/test_avif_builder.py) compare 259 configurations with ravif 0.13.0 and cover invalid speed, quality and thread count. Each builder consumes the previous encoder. Transferring Exif requires a standard vector of bytes. The external pixel encoding operations remain unsupported.

The [JPEG reader tests](../tests/test_image_jpeg_builder.py) compare the default, lenient and strict settings on a real JPEG. The host provides the dependency's default options, each option update and a constructor that takes ownership of the source and returns the initialized decoder. It then lends that decoder alongside the header state. The [PNG reader tests](../tests/test_png_reader.py) also cover constructors. The host consumes the raw source token when creating the limited decoder, returns a fresh token and configures text chunk handling on that same decoder.

The [boxed iterator tests](../tests/test_boxed_stream.py) exercise a live frame stream across 50 sequences. A host ticket identifies the original boxed iterator. The provider polls that iterator once per request and releases the ticket when the stream is consumed. Blood collects the frames in order and stops at the first error or end of stream. The driver checks the forwarding body and rejects iterator overrides that can change collection behavior. The host must clean up outstanding tickets on unwind.

The [error conversion tests](../tests/test_boxed_error_parameter.py) use a consuming `BaIntoSendSyncError` implementation for a type parameter with an explicit conversion into a boxed, thread-safe error. Concrete text and verified payload conversions keep their existing representations. The [hook tests](../tests/test_locked_os.py) cover ASCII case folding, lookup under a shared lock and appending a format signature under a write lock. The provider keeps the original keys, byte strings and guards. Registering and retrieving the callback objects themselves remain unsupported.

The [Bell number comparisons](../tests/test_locked_table.py) check the same cache across repeated queries. The caller must report the original Rust vector capacity, retain the guard until release or commit and update the same allocation on writes. The tests include a poisoned lock and a case where spare capacity exceeds the initialized length.

The [iterator tests](../tests/test_itertools_slot_terminals.py) compare 17 cases for `set_from`, `partition` and `k_smallest`. A slot represents a live mutable loan. The caller implements assignment, reverse search, swapping, predicate calls and destruction on the original cursor. For bounded selection the caller provides the fused prefix and tail operations and element comparisons. Blood maintains the heap and orders the result.

The [group and chunk tests](../tests/test_buffered_cursor.py) compare 52 operations on interleaved cursors. The caller must keep one stable token and the same `BaBufferedOwner` for all cursors over that owner, report conflicting borrows and run the translated child destructor once before dropping the fields. Debug formatting of these cursors remains unsupported.

The [HDR tests](../tests/test_hdr_encoder_calls.py) compare 13 writes, including raw and run-length encoded rows. A failed write must stop the lazy mapper. The consumer must return its result directly and the mapper must have no captures. The [PNG and ICO tests](../tests/test_png_encoder.py) compare 13 cases. The host supplies the stream operations and returns the borrowed icon buffer on both success and failure. The [WebP tests](../tests/test_webp_operations.py) compare 28 encodes, three opens and two traps. The caller transfers the reader or writer to the host once. Further decoder operations use the resulting live token.

The [GIF writer tests](../tests/test_gif_writer.py) exercise writer reuse, frame conversion, delay saturation and cleanup on failure. The provider owns the writer and encoder tokens, builds frames from the supplied pixels and closes the appropriate token on each exit. The [row comparisons](../tests/test_image_blend_rows.py) cover GIF disposal and the inner PNG blending operation. PNG requires both address residues for alignment checks and the pixel operations for the selected type. The outer PNG format dispatch remains blocked.

The [image opening tests](../tests/test_imageproc_open.py) cover two PNM files, a missing path and invalid data. The provider uses image 0.25.9 on Unix path bytes and retains a failed open's error until the trap. Only the failure path calls `AsRef` a second time. The trap does not preserve the panic message.

The [APNG tests](../tests/test_apng_sequence.py) compare seven streams. The animation control and frame control chunks are independent. In png 0.18.1 a frame count above 2,147,483,647 can invalidate the animation control while leaving the first frame control visible. Mixing the next frame still needs simultaneous mutable loans.

The [grayscale tests](../tests/test_image_grayscale_types.py) cover 280 conversions, including 168 calls through the same-channel wrappers. A generated trait ties the result pixel to the required type. For [separable convolution](../tests/test_image_filter_2d_sep.py) the driver distinguishes the sample conversion from the kernel conversion. The [iterator identity test](../tests/test_impl_trait_into_iterator.py) checks that a blanket `IntoIterator` implementation preserves the borrowed data and current position. Blood tracks the returned view through the trait signature. The test only reads the view. Mutating a cursor through a shared view remains unsupported.

The [tuple conversion tests](../tests/test_multizip.py) use the pinned `multizip` constructor on six pairs of iterators. They compare both returned values and the number of polls on each side, including iteration after a missing value. A positive Rust bound `Record<T>: From<U>` permits a witness for `U: Into<Record<T>>`. The output must be a complete local struct applied to type parameters. Nested arguments, borrowed outputs and unrelated methods named `from` remain outside this conversion.

The [parallel crop tests](../tests/test_parallel_grid.py) compare 16 grayscale and RGB crops with Rayon, including empty rectangles and extra trailing samples. For image 0.25.9 the driver can use the verified sequential grid constructor when the callback reads a shared pixel at integer offsets. Pixel witnesses must implement pure views of the underlying channels. The generated loop preserves the resulting image and makes no guarantee about parallel scheduling. Calls with observable effects or computed offsets stay unsupported.

The [shared iterator tests](../tests/test_rc_owner.py) check owner counts, cursor identity and live borrows with a Rust host. The host adopts `BaFreshRcCell<T>` once in a new `Rc<RefCell<T>>`. For a clone, `BaRcOwners.retain` adds a strong reference to the same token. The host must release each linear `BaOwnedRcCell` result. Derived debug formatting requires a shared borrow held for the whole call, or `None` if an exclusive borrow prevented access. Wrappers with a custom destructor or additional clone effects remain unsupported.

The [QOI comparisons](../tests/test_qoi_operations.py) exercise the local reader and writer adapters in 11 cases. The reader implements `BaQoiOpen` and `BaQoiDecode`, the encoder needs the `BaQoiEncode` service and output uses the existing write trait. The external calls must resolve to the verified qoi 0.4.1 release. Partial destinations and owned vector inputs are rejected.

The [parallel filter tests](../tests/test_imageproc_parallel_filters.py) compare sharpening and the Laplacian with Rust in 16 cases. A function item passed through a synchronous Rayon map must resolve to a local scalar operation with a proven body. The negative tests reject an atomic write and a panic.

A [mutable chunk test](../tests/test_exact_chunk_bindings.py) checks cursor consumption and [flat buffer comparisons](../tests/test_image_flat_copy.py) exercise dense and strided RGB copies. The caller supplies the pixel layout and source view. The driver requires a vector-backed destination and keeps the bounds check ahead of the writes.

The [iterator debug tests](../tests/test_key_table_debug.py) compare formatting after advancing unique, duplicate and conversion iterators. The host provides the current hash table order through `BaHashVisit` and the Rust name of a phantom type through `BaRustTypeName`. Direct field reads can use this path. An overloaded dereference or a temporary with effects cannot.

The [returned scan tests](../tests/test_returned_scan.py) compare lazy iteration, captured state, empty polls and error results. The caller implements `BaScanInput` for the source and advances the returned state with its generated next function. The midpoint calculation switches to halved operands above half of the largest finite `f64`, including at 2¹⁰²³.

The [PageRank tests](../tests/test_generic_hash_visits.py) compare rank bits with Rust on six graphs and exercise non-copyable keys. The host supplies a validated permutation through `BaHashVisit`. Deduplication of borrowed links compares each link with the preceding links and takes quadratic time in the out-degree.

The [Huffman command tests](../tests/test_huffman_demo.py) compare the output streams and exit status on seven inputs. The host supplies file, stream, argument and process operations. It also provides the iteration orders for the two ordered input maps and the dense local code table. The formatter supports literal fixed precision on `f64` without a field width.

The [text layout tests](../tests/test_imageproc_text.py) compare 32 combinations of strings, fractional scales and asymmetric kerning using a synthetic font. The driver checks the ab_glyph 0.2.33 dependency. Font handles must stay live and the caller implements the font metrics, glyph outlines and scale conversion. The generated code positions the glyphs and computes the dimensions. The [drawing tests](../tests/test_imageproc_textdraw.py) compare glyph coverage and 24 rendered images for six strings. The caller supplies raster samples in the order produced by ab_glyph and implements alpha operations for the selected pixel type. Blood performs clipping, reads and writes the canvas and computes each weighted sum.

The [color profile tests](../tests/test_image_cicp_profiles.py) check CICP metadata with moxcms 0.8.2. The caller implements profile creation and `BaColorProfileUpdateCicp`. A [promoted provider](../tests/test_promoted_unit_object.py) can use local dispatch when the shared object is a stateless unit value. The [blur test](../tests/test_linked_projection.py) checks accumulator selection and the scalar fallback. Forwarding a vector clone requires a projected element sealed to primitive scalars.

The [mutable row tests](../tests/test_fmt_mutable_chunks.py) compare the debug text of partially consumed chunk iterators. On 64-bit targets the caller provides the original Rust slice address, element size and type name. A [hook lookup](../tests/test_bounded_copy.py) takes an ordered snapshot under a read lock. Its provider must preserve raw extension bytes, hold the lock until release and report a poisoned lock.

The [PNG tests](../tests/test_png_reader.py) include XMP and IPTC snapshots, limits and APNG forwarding. The reader provider applies limits before opening the stream and must implement bounded decompression and text extraction for ITXt and ZTXt chunks. For [GIF metadata](../tests/test_gif_reader.py) the provider duplicates the decoder configuration by value. Opening the reader consumes the source even on failure. A successful call supplies the live reader token used for dimensions and ICC and XMP snapshots.

The [TIFF tests](../tests/test_tiff_reader.py) exercise metadata, YCbCr parameters and limit changes. The host owns the decoder and implements the primitive decoder, tag conversion and error formatting operations. Transferring a reader to `with_limits` consumes the old token. The provider also consumes the source on decoder construction and exposes the native bytes of each decoded plane. Ten cases include planar interleaving, missing XMP and partial buffer updates. Reading a full image still requires mutable YCbCr chunk views.

The [tee tests](../tests/test_cursor_loan.py) compare 144 interleaved polls with Rust. The host consumes the fresh `BaTaggedRcPair<S>` once to create two strong owners of one `Rc<RefCell<S>>`. Each owner keeps its own tag. The constructor must move the input exactly once and cannot perform extra user-defined operations.

The [format detection tests](../tests/test_bounded_copy.py) compare short reads, interrupted reads and early returns. The driver accepts `io::copy` from a limited reader into a fresh `Cursor<&mut [u8]>` when the literal limit fits both the destination array and the 8,192-byte buffer. The caller implements read and relative seek operations. The reader must use the default `Read::by_ref` and `read_buf` behavior.

The [PNM entry point tests](../tests/test_pnm_entrypoints.py) exercise reading and writing in 14 cases including truncated and malformed inputs. The host implements the read and write operations and `BaVecReserve_u8`. The driver resolves local sample operations to known implementations and checks bytemuck 1.25.2 for slice conversion. Unaligned 16-bit samples use a native-endian copy. Open dispatch and conversions with side effects remain unsupported.

The [ndarray tests](../tests/test_ndarray.py) cover all seven methods of the support vector classifier in TheAlgorithms/Rust. The driver accepts owned one- and two-dimensional `f64` arrays from the verified `ndarray` 0.17.2 release without BLAS. Supply values in logical index order and preserve the signed vector stride. Contiguous dot products use the crate's eight-lane reduction. The 51 array comparisons check rounding, strides, broadcasting and matrix indexing. Another 22 cases check fitted coefficients, offsets, predictions, input independence and error handling. Five invalid shapes and indices must trap. Other ranks, storage types and path replacements stay unsupported.

The [mapped iterator tests](../tests/test_mapped_terminal.py) compare the return values and key visitation order of `position_min_by_key`, `position_max_by_key` and `position_minmax_by_key` in 30 cases. The caller supplies the projection state and the mapped iterator's trait implementations. The generated `BaMapState` holds the source and projection, and `baMapNext` applies the projection on each successful poll. The minimum and maximum methods use the mapped iterator's fold after the first poll. The combined method uses successive polls. The fixture reverses the remaining elements during fold so an incorrect traversal changes the result.

The [record ordering tests](../tests/test_record_sort.py) cover Kruskal's algorithm and job scheduling in 36 cases. A `BaUnstableKey` service sorts the original records using the generated integer field accessor and direction. The caller must preserve Rust's ordering of equal keys for the same record type. The test service checks each key and replays the permutation from Rust, including cases where equal keys change order. The job scheduler consumes the vector of optional names and moves each present name into the result. Capturing key functions and user-defined `Reverse` wrappers stay unsupported on this path.

[Regex replacements](../tests/test_regex_replace.py) use the caller's match and capture cursors. The translated code peeks once, consumes matches lazily and respects the replacement limit. The 60 Rust comparisons check text and byte output, the `Cow` variant and stateful replacements. The byte literal fixture owns its buffer because the mutable replacer must satisfy `std.Storable`. The compiled search engine is still external.

[Iterator formatting](../tests/test_itertools_format_cell.py) consumes the stored iterator once and stops on the first write error. The caller supplies a cursor whose `next` calls reproduce Rust's default `try_for_each` behavior, a live formatting sink with the original options and any custom callback. The 77 comparisons cover nine formatting traits, custom formatting, empty input, multibyte separators and failed writes. Three more tests check cloning with a `BaCellClone` implementation for each stored type. Formatting a consumed clone traps. A `defer` restores the original cell on structured exits. Blood traps do not unwind, so the tests make no claim about recovery from a panicking `Clone`.

[Iterator ordering tests](../tests/test_iterator_slice_order.py) compare the output and callback arguments of eleven `itertools` methods in 282 cases. For a collected vector of iterator items, the caller supplies the corresponding slice sort or selection routine. It must preserve tie handling and the order of comparator and key calls. The [test implementations](../tests/slice_order.blood) cover slices of up to 16 elements on the pinned nightly. The relaxed selection loop checks the length against the original prefix limit only when the driver proves that every refill reaching that limit immediately truncates the same vector. Other capacity observations and uses of the three returned partition loans stay TODO.

The [`EitherOrBoth` tests](../tests/test_pair_loan.py) exercise ten methods on all three variants. Mutable access runs inside a callback. The generated function writes the edited payloads back before returning the callback result. The caller supplies the `Deref` operations for shared reads and scoped `DerefMut` operations for edits. Payloads and projected values must be `Copy` and `std.Storable`. Escaping references, volatile transfers and extra effects in the insertion sequence remain unsupported.

The [default hash builder tests](../tests/test_default_entry_fold.py) compare `all_unique`, `counts`, `counts_by`, `into_group_map` and `into_group_map_by` with Rust. These functions take the remaining elements of a `Vec` iterator and use primitive keys. Each call requests one seed from `BaHashKeys`, including for empty input. The tests check the remaining elements after a duplicate, callback order and the order of values in each group. The driver requires a direct call to the standard constructor and rejects trait forwarding when an implementation overrides the reduction.

The [grayscale mask tests](../tests/test_imageproc_mask_rows.py) compare dilation, erosion, opening and closing against Rust on 25 image and mask combinations. A further 25 comparisons use wrapping subtraction to detect swapped arguments or reordered operations. The driver verifies `image` 0.25.9 and `itertools` 0.15.0 before translating the grouped row loop. The loop retains the order of the horizontal offsets, clips each row independently and checks for zero width only when processing a nonempty mask.

[Array tests](../tests/test_const_param_arrays.py) compare partial and complete collection, linear windows and folds after a prior read. The driver accepts the initialized prefix destructor only for `Copy` items when it can verify the slice conversion and retain its bounds check.

Blood 0.0.28 treats a slice returned through a generic array field as read-only. For a direct mutable array field or a single element indexed by a parameter, the driver also generates a [scoped edit helper](../tests/test_array_edit.py) named `baWithMut_` followed by the translated function name. It passes the original storage to a callback and returns its result. The [pixel tests](../benchmarks/typed_merged.rs) write each channel of four pixel types this way and verify the results through both the field and the returned view. The extra helpers do not count as source bodies.

The [nonempty reductions](../tests/test_once_chain.py) compare `sum1` and `product1` with Rust on 20 cases. The port polls once, returns `None` on empty input and gives the result type its first item and the remaining iterator in a `BaOnceChain`. A custom `Sum` or `Product` can stop after one item. Another [25 comparisons](../tests/test_iterator_query.py) check the position after a borrowed-key search and the first error from `try_collect`. The caller supplies the iterator's `any` and `collect` operations, including overrides, and the borrowed projection used by the search predicate.

The [JSON visitor tests](../tests/test_json_mapkey_bool.py) check both `variant_seed` implementations. The caller retains the original exclusive deserializer loan. The [formatter adapter](../tests/test_json_formatter_writer.py) keeps its buffer locally and sends text to a caller-provided `BaFormatterWrite` service that can report an error.

All 1,009 active source bodies in the pinned default build of `serde_json` now translate. Two derived `Debug` methods for mutable map iterators remain outside that count. The [JSON boundary tests](../tests/test_json_boundaries.py) compare 44 cases with Rust. For `Value` and `Map` parsing, a separate provider deserializes through the parser that checks for trailing input. The ordered map hash sends a length prefix and the sorted key and value operations to the caller's hasher. For `Error::source`, the caller supplies the original optional I/O cause alongside the input. The stored error message alone cannot identify that cause.

For `collect_str`, the caller implements `BaStreamDisplay` and emits the same fragments as Rust, stopping when a write fails. The adapter escapes each fragment and saves the original I/O error. For `Value::fmt`, the caller supplies the alternate flag, a live formatter token and the two `Serialize` implementations for pretty and compact output. The port restores the buffer after serialization and flushes it only on success. The tests exercise a failure during serialization and a failure on the final flush.

The [image error tests](../tests/test_image_error_source.py) compare 16 causes with Rust, including those from malformed HDR and PNM headers. The port dispatches on the image error variant and borrows the stored cause or the original I/O cause supplied by the caller. A decoder with more than one concrete cause returns a tagged view, so callers can distinguish integer and floating-point parse errors. The test starts at the decoder error value. Guarded matches, filtered variant fields and unproven overrides stay TODO.

The [EXIF tests](../tests/test_image_exif_cursor.py) compare orientation reads, removal and every output byte with `image` on 84 little-endian and big-endian inputs, including invalid tags, truncated entries and out-of-range offsets. A shared `Cursor<&[u8]>` reads from a byte snapshot. The driver specializes calls with the two `byteorder-lite` 0.1.0 markers before they erase to the same Blood type. A generic caller supplies `BaByteOrder`. A local writer over a mutable slice parameter updates the original bytes, including partial writes. Writers that escape, change owners or are captured by a closure stay TODO.

The [BMP metadata tests](../tests/test_image_bmp_profiles.py) provide three services for `moxcms` 0.8.2, covering sRGB construction, colorimetry updates and ICC encoding. They test gamma handling and both encoding outcomes with simulated services, using the standard, strict, headerless and ICO constructors. For [direct image conversions](../tests/test_image_float_cast.py), the driver verifies `image` 0.25.9 and requires identical channel layouts. The tests compare the float bits for all 256 input bytes, color metadata and buffers with extra data.

The [pixel difference tests](../tests/test_imageproc_pixel_diffs.py) compare identical and changed images. For `Copy` tuples of scalars and type parameters, the driver evaluates `!=` in field order and stops at the first difference. Handwritten `PartialEq` implementations in this port must now supply `ne`, which Rust can override independently of `eq`.

Regenerate callers when migrating to Blood 0.0.28. Many generic functions now require `std.Storable`. Mutable cursors can return a slice with an index or bounds. Nested JSON edits use an owned value with a path for writeback. The translated callers perform the writeback. Hand-written callers need to apply the returned update to the original value.

The [tree update tests](../tests/test_tree_write.py) compare the root, links and colors after rotations, replacement and rebalancing. The caller supplies a mutable table with stable indices. The translated operations modify links and colors in place. [Insertion](../tests/test_tree_insert.py) appends a row for a new allocation. [Deletion](../tests/test_tree_delete.py) takes a separate vector of live flags. It checks the root and every link before searching and after a removal. It clears the released row's links and marks the row inactive. Both operations require exclusive ownership and copyable keys and values.

[Linked list removal](../tests/test_link_remove.py) clears the payload slot and repairs both neighboring links. Each removal validates the entire table, which makes [draining](../tests/test_link_drain.py) quadratic. These operations require the standard allocator and exclude payloads with observable destructors.

[Builder construction](../tests/test_random_state.py) uses the default builder type of the standard `HashMap` and checks both key fields. The caller implements `BaHashKeys.random_state()` with the next pair of keys for the current Rust thread. Bloom draws once even for an empty vector and reuses that pair for every element. CountMinSketch draws once per row. Hashing the items remains blocked.

[Byte ranges](../tests/test_input_span.py) preserve the borrow from a direct `&str` parameter when dependency MIR converts it to a slice. [Vector forwarding](../tests/test_paired_enum_writeback.py) specializes `Clone` calls on primitive vectors with the global allocator. A vector of elements with custom clone behavior remains blocked. [Mutable dereference tests](../tests/test_typed_nested_projections.py) verify that two writes reach the same owner. [Slice dispatch](../tests/test_overloaded_compound_place.py) distinguishes two methods by their returned lengths.

[Grouped reductions](../tests/test_group_fold.py) accept a vector cursor, primitive keys and the standard builder. For `min_by_key` and `max_by_key`, the projection runs on the saved value first. The three `minmax` methods compare the new value with the minimum first and skip the maximum comparison when the new value is smaller. On ties the minimum keeps the first value and the maximum keeps the last. The 33 grouped min/max comparisons cover empty and partially consumed iterators, ties and stateful projections. The caller implements `BaGroupLess` using Rust's `Ord::cmp` for direct and projected keys. [Projected bounds](../tests/test_projected_moves.py) keep composite arguments such as `Option<I::Item>` blocked when the signature cannot represent them.

[DynamicImage tests](../tests/test_image_dynamic_transforms.py) compare the variant, dimensions and every channel with Rust in 420 cases across 12 pixel formats. These include 132 brightness and contrast adjustments and 24 comparisons of the borrowed and owned byte conversions. They cover grayscale, inversion, 3×3 filtering, unsharp masking, flips, rotations and all eight orientations. The 36 unsharp masking comparisons exercise three combinations of sigma and threshold. The driver commits the replacement pixel after the borrowed callback returns. The underlying generic `imageops::sample::unsharpen` still has a TODO. The driver specializes operations on concrete borrowed buffers. The five generic functions for producing flipped or rotated images still have TODOs. In-place operations copy the payload and write it back on exit, which requires extra space proportional to the buffer size. [Enum tests](../tests/test_paired_enum_writeback.py) check writes before an error and inside a return expression. Returning or storing a mutable loan from the matched payload stays blocked.

[Hough tests](../tests/test_imageproc_hough.py) compare line order, maxima and trigonometric values for all 180 angles. The [image tests](../tests/test_image_projected_pixels.py) cover channel permutations, alpha writes and color indexing on five input shapes. For `index_colors`, the caller supplies the color map operation. The driver proves the projected destination has the same layout as the backing slice before writing the indices. Generic `ImageBuffer` debug formatting requires a caller implementation of `BaRustTypeName` that returns the fully qualified Rust pixel type.

The [tree cursor](../tests/test_tree_cursor.py) returns node indices into the original snapshot. Each step validates all node links and stack indices, which adds linear work. The [skip list cursor](../tests/test_link_levels.py) follows the first link at each step and returns copies of the key and value. Both require the caller to preserve node identities and supply valid links throughout the traversal. The [skip list search tests](../tests/test_level_search.py) use the active level count from the header. With duplicate keys, changing that count can select a different value on the same links. The result is a copy of the value.

The [indexed list tests](../tests/test_link_index.py) compare traversal by node identity and reads of copyable values. The [tree lookup tests](../tests/test_tree_lookup.py) use zero for null and one-based indices for live nodes. The tested lookups use scalar keys and copyable values. The [cycle tests](../tests/test_link_view.py) supply one row per distinct live node and use row indices for shared links. [Graph traversal](../tests/test_map_visit.py) requires the key sequence observed on the same Rust map. Blood checks that each key occurs exactly once. [Edges](../tests/test_map_entries.py) preserve traversal order and return copies of the text. Callers that observe pointer identity require a different representation.

The [tree tests](../tests/test_indexed_map.py) compare trie lookups and UTF-8 boundaries in `word_break`. [Graph tests](../tests/test_map_projection.py) cover duplicate edges, self-loops and map restoration on early return. Where hash order affects the result, the [provider](../tests/test_set_visit.py) supplies Rust’s visit order. Collecting graph keys supports membership tests. Iteration over the collected set remains blocked. Deletion preserves the observed iteration order only for the audited standard library build (strict hash `93b66ee497ecde7fba7e1a99f6bd49f8`).

[Pixel tests](../tests/test_image_projected_pixels.py) exercise projected channel ranges, indexed writes, bounds checks and grayscale conversion to RGB. Conversion requires a copyable input, a destination backed by a vector and a single update per pair of pixels. The fixture accesses the projected pixels through a layout witness. A shared row iterator borrows the sample vector and computes each range on demand, including overlapping rows and zero strides. The alpha channel tests compare the whole destination and mask for grayscale and RGBA pixels with u8, u16 and f32 channels. They compare floats by bit pattern. The alpha mask tests compare grayscale inputs with and without an alpha channel and check constructor argument order. [Gradient tests](../tests/test_imageproc_gradients.py) check channel order and iterator exhaustion in 151 comparisons and verify six overflow traps. The generated grayscale, Sobel and Prewitt functions use a concrete pixel type. The generic `gradients` and `sobel_gradient_map` functions use separate channel projections for the filter and callback. The caller implements both channel mappings, snapshots the shared input channels and grants scoped access to the output slice. Extra projections and mutable captures in the scoped callback stay blocked. [Edge detection and thresholding](../tests/test_imageproc_edges.py) compare output pixels and panic cases with Rust. The [byte layout tests](../tests/test_image_encodable_layout.py) compare native byte order for 16-bit samples and 32-bit floats. Direct shared returns use an owned byte snapshot, so callers requiring storage identity remain blocked. The [drawing tests](../tests/test_imageproc_unit_result.py) compare antialiasing, callback order and traps. Translated Rust callers exercise line and polygon drawing with the generated `Canvas` implementation for the test image. Unchecked writes require valid coordinates and a proven channel layout.

[Regex error conversion](../tests/test_regex_error.py) borrows the syntax error and needs two caller-provided display implementations. The fixture supplies the messages for the tested cases. The [regex cursor tests](../tests/test_regex_cursor.py) supply the external iterator through a trait and check the backing addresses of byte matches after advancing again. [Iterator tests](../tests/test_cursor_loan.py) cover partial consumption, predicate order and resumption. The [duplicate iterator constructors](../tests/test_key_table.py) retain the hasher and key function alongside an empty table. With a vector cursor and primitive keys, `DuplicatesBy` advances from either end and emits each duplicate once. The [tee tests](../tests/test_cursor_loan.py) compare alternating reads and size hints under a shared borrow guard. For `RcIter`, Rust holds the borrow guard during the call and writes the updated iterator back before releasing it. A conflicting borrow traps. The same rule applies to `drop_group` on `ChunkBy` and `IntoChunks`, which forward a scalar argument to a method under an exclusive borrow. `ChunkBy::step` also needs copyable key, iterator and callback types and a witness for the key function. Rust retains ownership of active drain iterators and restores the tail on drop. `MultiPeek` and `PeekNth` require copyable snapshots. The [circular window tests](../tests/test_const_param_arrays.py) distinguish an explicit `Clone` call from an implicit copy and compare the prefix and ring after each step. The [tuple buffer tests](../tests/test_itertools_tuple_windows.py) check the length, size hint and remaining slots when the visible slice starts at an offset. The [result folds](../tests/test_result_slot.py) require copyable cursors, items, errors and accumulators and the standard `try_fold` or `try_rfold` implementation. [Iterator equality](../tests/test_eq_counterproofs.py) excludes pairs with the standard `TrustedLen` specialization.

[Random draws](../tests/test_rand_semantic_binding.py) use a caller-supplied stream of 32-bit words. The driver verifies the registry source for rand 0.10.5 with `thread_rng` enabled and `unbiased` disabled. The [input provider](../tests/test_stdin_find.py) returns a line including its terminator, an empty string at EOF or `.None` on error.

The [probabilistic container tests](../tests/test_default_hasher.py) compare three Bloom filters, `mask_128` and a count-min sketch with Rust. The translator resolves the standard builder through the default `HashMap` type argument and the hasher through its associated type. It implements the pinned library's SipHash-1-3 for signed and unsigned 8-, 16-, 32- and 64-bit integers in target byte order. The tests supply matching builder keys and compare every bitmap byte and counter after each insertion. For a borrowed item, the driver checks that the wrapper uses the generic argument only as a shared receiver and that the reference implementation forwards the arguments to the same trait method. Unsupported concrete hash implementations remain TODOs.

The [JSON visitor tests](../tests/test_json_expected_dynamic.py) call both generic 128-bit visitors with an error implementation and compare out-of-range errors with Rust. The [index tests](../tests/test_json_number_coverage.py) cover `index_or_insert` for `usize`, `str` and `String`. The generated code returns the selected value and a snapshot of its owner. This requires space proportional to the owner. String keys turn null into an object and insert missing keys in sorted order. Invalid array indices and incompatible owners trap. [Writeback tests](../tests/test_enum_variant_insert_loan.py) check the stored value after an early error and a return expression. The generic `&T` forwarder remains blocked.

The [ordered map tests](../tests/test_ordered_map_collect.py) call the generic predicate wrapper directly and through a closure that updates a counter. The driver checks that the wrapper forwards its predicate to the standard `BTreeMap::retain` method. It snapshots the key and passes the stored value by mutable reference. Separate Rust comparisons exercised all 256 combinations of input and retention masks over four keys, including empty and multibyte strings. Predicates with moved captures and values with observable destructors remain blocked on this path.

The [constructor tests](../tests/test_std_iter_constructors.py) call generic `zip` directly and compare its two stored cursors with Rust's first pair on 256 inputs. Handwritten Blood callers implement `BaDefaultZipSource` on the left source only when its converted iterator uses the default `zip` method and lacks the random-access specialization. Concrete calls retain Rust overrides, including a tested panic. Forwarders with one fixed operand still require specialization.

The [pixel write tests](../tests/test_image_put_pixel.py) compare two writes on each of the 12 `DynamicImage` variants against Rust, first through a generic `GenericImage` bound and then directly. They also check two concrete buffers and an out-of-bounds write. The pixel update in `410828b1` added one source body, 42 specializations and one implementation.

Compared with `d4dca919`, the driver translates 19 more bodies. The [AVL tests](../tests/test_recursive_branch_argument.py) check that `take_min` and `merge` restore borrowed branches. The [const trait tests](../tests/test_const_generic_trait_hmac.py) call four generic HMAC methods with a test hasher and reject ambiguous implementations.

The [image view tests](../tests/test_image_shared_result.py) compare `try_view` on a copyable image. The [byte layout tests](../tests/test_image_encodable_layout.py) compare native byte order for 16-bit samples and 32-bit floats. Direct shared returns use an owned byte snapshot, so callers requiring storage identity remain blocked. The [drawing tests](../tests/test_imageproc_unit_result.py) exercise `draw_cross` and check five expected traps, including four dimension mismatches in the underlying copy operation. Handwritten implementations of the generated imageproc `GenericImageView` trait now supply `pixel_CHANNEL_COUNT`.

The [iterator tests](../tests/test_key_table.py) cover construction, size hints, `next`, `next_back` and `count` for `Unique` and `UniqueBy`. The [regex tests](../tests/test_regex_reborrow.py) alternate byte and text `Replacer::by_ref` calls on the same receiver.

The two earlier `image` bodies are `GifEncoder::new` and `GifEncoder::new_with_speed`. Twenty Rust and Blood ABI comparisons covered the writer token, speed bounds and initial repeat state.

The [mutable slice tests](../tests/test_witness_error_bridge.py) split the first or last element from the remaining slice and pass the remainder to a reader. The BMP decoder's generic `read_scanline` matched Rust in 375 cases covering the destination bytes, current row, reader position, operation order and partial reads. The [callback tests](../tests/test_field_callbacks.py) reborrow the same mutable slice on each invocation. The generic BMP loop `with_rows_resumable` matched Rust in 300 cases covering callback order, resumption and partial writes on error.

[Stack iteration](../tests/test_chain_iter.py) uses independent cursors over the same linked list. [AVL and Treap rotations](../tests/test_avl_rotate.py) update the selected child and transfer the inner subtree. Across 42 comparisons with Rust, both cursors and every tree node agreed, including heights and priorities. Rotating without a required child panicked in both languages.

The [mutable chunk tests](../tests/test_mutable_exact_chunk_pass.py) cover the iterator used to write indexed BMP pixels. The four 1-, 2-, 4- and 8-bit routines passed 4,354 assertions in 120 Rust comparisons on output bytes, cursor position and return value. Twelve short-pixel and palette-boundary cases panicked in both languages. The generated `Iterator` implementation for `Fuse<I>` carries the trait bound.

The driver forwards the reduction callback to the iterator implementation in both `concat_impl::concat` and `Itertools::concat`. In 120 comparisons with Rust, the generic functions preserved the empty collection default, extension count and element order. A test iterator overrides `reduce` and traps on any call to `next`. The [regression test](../tests/test_iterator_reduce.py) also checks two levels of callers.

The [image buffer tests](../tests/test_image_field_slice_views.py) exercise pixel snapshots, enumeration and copying flat samples through generic slice conversions. The [slice cast tests](../tests/test_transparent_slice_casts.py) cover transparent representations and the [trait tests](../tests/test_trait_output_type_parameter.py) check the target type of each slice witness.

The [row tests](../tests/test_image_row_counts.py) compare the length and size hint of both row iterators with Rust at 21 positions, including empty images. The fixture consumes rows from both ends and compares the returned pixels with Rust. It also checks pixel coordinates, values and counts through exhaustion. The debug text matches Rust at 38 iterator positions. The histogram tests compare both equalization methods with Rust on six images. Rayon slice traversal runs sequentially when the callback uses only checked, independent scalar operations. The matrix formatter compares nested arrays against Rust for rectangular, square and empty shapes. Three generic folds match Rust in 94 cases, including early termination. The tests compare row coordinates and advance a cloned pixel iterator independently. The [chunk tests](../tests/test_sequence_cursors.py) check the incomplete tail and a zero-width panic. Row construction covers the generic body and four LumaA and Rgba specializations. The [reversed iterator tests](../tests/test_rev_peeking_next.py) check rejection, restoration through a custom clone, repeated calls and exhaustion.

The [polyline test](../tests/test_noncopy_slice_views.py) checks recursive calls with temporary slices of non-Copy points. [String extension](../tests/test_string_extend_chars.py) appends Unicode scalars from owned and shared iterators.

The driver queries rustc for concrete `size_of` layouts. Formatted panic arguments are evaluated in source order, with each formatting operation checked against the field rustc selected. Calls with observable payload effects or custom formatters stay blocked. The [APNG test](../tests/test_apng_animatable_color.py) checks the same twelve color types with debug assertions enabled and disabled.

The [character pattern tests](../tests/test_text_guard_char_literals.py) compare literal prefixes and suffixes in match guards with Rust, including quotes, newlines and Unicode. Outside guards, a computed character is evaluated once when the short-circuit expression reaches it. Dynamic scalar conversion inside a Blood pattern guard leaves a TODO.

The [array tests](../tests/test_phantom_data.py) compare repeated arrays of Copy records containing PhantomData with Rust, including a non-Copy type parameter.

The [collection tests](../tests/test_result_vec_collect.py) compare fallible vector collection with Rust. Collection stops at the first error. A mapper can propagate an error directly through `?` when the enclosing collection propagates the same error immediately. The driver follows local iterator bindings and blocks this shortcut when another adapter could discard or rewrite the error. The [zip tests](../tests/test_zip_eq_panics.py) compare forward and backward iteration and the panic site when lengths differ. The library fixture alternates the two directions on equal-length inputs and compares both IPv4 parsers on 18 addresses, including the first invalid octet.

The [ordered set tests](../tests/test_tree_sets.py) compare sorted insertion, duplicate removal and consuming cursors with Rust. The translation uses a sorted vector, so insertions and removals can take linear time. Custom ordering and wide integer keys remain blocked. The [library fixture](../benchmarks/typed_missing.rs) checks five inputs to `mex_using_set` and calls `Tournament::select` directly. Rust and Blood receive the same four draws, including a repeated index. Both select indices 1 and 2. [Sequence tests](../tests/test_vec_vecdeque_conversion.py) cover conversions between standard vectors and deques, including evaluation order and generic calls. The imageproc test compares four point specializations and their generic bodies using test implementations of numeric conversion and point equality. [Option callback tests](../tests/test_option_fn_callbacks.py) check Unicode decoding, conditional evaluation and enum constructors that accept borrowed text.

The driver uses rustc’s exhaustiveness check for integer and character ranges and evaluates constant bounds with the resolved type arguments. [Range tests](../tests/test_exhaustive_range_match.py) compare all 256 EXIF orientation bytes with Rust, including invalid tags. They also call a generic function, its `u16` specialization and its caller. For exhaustive ranges without a fallback, guards containing assignments or calls stay TODO. [Line tests](../tests/test_lines_text.py) cover LF, CRLF, lone carriage returns, empty fields, UTF-8 and evaluation of the receiver exactly once. Fresh line iterators support collection into a vector of string values, filtering, counting and lookup from either end. Blood owns the materialized lines. Stored iterators still have TODOs. [Conversion tests](../tests/test_integer_try_from_let_else.py) compare integer `TryFrom` and `TryInto` in `let … else` with Rust, including early returns, argument evaluation, direct generic calls, a `u8` specialization and its caller. Seven workspace fixtures compare the original private Rust controller database reader with Blood. Each checks the path bytes and exactly one call to `BaFileRead.read_to_string`, including a missing file and invalid UTF-8.

The translator calls local `Neg` and `Not` implementations selected by rustc, including implementations with const parameters. Implementations with type parameters stay blocked because the operator call can lack the required trait witnesses. The [operator tests](../tests/test_typed_custom_operators.py) exercise generic bodies, concrete instances, callers and operand evaluation counts. A [TheAlgorithms fixture](../tests/test_unary_impl_dispatch.py) compares 14 calls to `PrimeField::integer_mul` with Rust.

[Inclusive range products](../tests/test_wide_range_product.py) evaluate both 128-bit endpoints once and respect the Rust overflow setting. The [numeric fixtures](../benchmarks/typed_searches.rs) compare factorials, the generic series, five f64 specializations and eight trigonometric callers with Rust.

The [associated constant tests](../tests/test_generic_enum_assoc_const.py) check that a generic implementation can return a unit variant selected by rustc. Initializers that depend on the layout of the type parameter remain blocked.

[Reverse folds](../tests/test_owned_vec_rfold.py) consume an owned vector from the back. The test calls the generic `PutBackN::fold` on strings and supplies the remaining iterator’s trait implementations. For function pointers, the generated signature can require `T: Copy` and block callers with non-Copy elements. The [eager option tests](../tests/test_typed_then_some.py) cover owned records and reject hidden references, unresolved type parameters and custom destructors. [Tuple error tests](../tests/test_result_tuple_error.py) check error conversion and propagation in the pattern used by the BMP decoder.

The driver supports a [labeled break](../tests/test_labeled_for_as_chunks.py) from a single inner loop that forms the entire body of a shared slice or array loop. It also copies wide scalar blocks from `as_chunks` by index. These changes enable `sha512_hash`, `sha512`, `sha384`, `sha512_224` and `sha512_256` in TheAlgorithms. Separate comparisons with Rust checked the output bytes and all eight internal state words for 16 input lengths.

[Vector conversions](../tests/test_vec_sequence_conversion.py) move fixed arrays and clone shared slice elements in order. Tests cover empty literals, zero-length repeats with side effects, move-only elements and a custom `Clone` implementation. The conversion enables six SHA-3 functions and generic `padding` in TheAlgorithms. Separate native tests compare 48 digests, six bit sequences and 11 padding lengths with Rust. The generic padding function requires `Copy` in Blood. The tests supply `Default` for the `u8` and `u32` specializations.

The driver resolves [concrete `Into` callbacks](../tests/test_snapshot_result_conversions.py) through local `From` implementations. This enables `serde_json::Number::from_str` and 19 specializations. Separate tests compare the public parser, generic reader and `StrRead` specialization with Rust on 116 inputs, including floating-point bits, errors and final cursor positions. [Kernel tests](../tests/test_imageproc_kernel.py) compare all six coordinates of a rectangular kernel. The driver accepts shared slice reads via `get_unchecked` and keeps unchecked writes and raw pointer dereferences blocked.

The driver checks unsafe operations individually. The [image tests](../tests/test_image_unsafe_pixel.py) compare six reads from an image buffer with Rust and exercise the default pixel accessors on a mutable image. The buffer implementation of `unsafe_put_pixel` still requires a mutable unchecked slice and stays blocked.

The translator passes an exclusive trait object as a mutable witness when all uses dispatch through the principal trait. The two PNM sample readers matched Rust on 364 cases involving partial reads, buffer contents and errors. A caller can pass a mutable local to that witness when rustc proves the conversion from its generic type. The Farbfeld constructor matched 225 Rust cases, including the retained reader position after parsing. The Farbfeld header parser matched 225 cases including the exact hexadecimal formatting of invalid signatures. The PBM bit decoder matched 600 Rust cases, including partial final bytes. The OS/2 BMP header reader matched 384 cases for decoded fields, short input, reader position and errors. A primitive integer conversion followed by `map_err` and `?` can skip a capture-free error closure when the entire input range fits the destination.

The generic PNM reader `read_graymap_header` matched Rust in 384 cases covering dimensions, maximum grayscale value, encoding, read counts and errors. The driver evaluates each plain `Copy` record once before destructuring it in the callback.

The HDR decoder constructors passed 1,320 native comparisons against Rust. Separate tests covered dimension lines, floating-point metadata, PNM line reads and PAM header values. The image processing tests compare pixel writes and contrast stretching on mutable views, including calls to the generic pixel mapper.

The generic HDR component decoder matched Rust on 324 inputs. The tests check the index and byte passed to each callback, the reader position and errors for truncated and oversized runs. A further 360 Rust comparisons cover all four channels written by the generic scanline reader, the read position and errors on truncated rows.

The [mutable slice tests](../tests/test_mutable_windows.py) check evaluation order and writes through nested ranges. In `image`, 48 comparisons with Rust check the entire buffer after copying and clearing regions in L8, Rgb8 and Rgba16, including incomplete rows. Another 76 cases compare the generic and specialized conversions from a weighted f32 to u8, u16 and f32. The blur passes remain blocked.

The [vector reservation tests](../tests/test_vec_reserve.py) check evaluation order and capacity overflow for the resolved element layout. Blood models the contents of a vector. Actual capacity and out-of-memory failures remain outside this model. Separate Rust comparisons cover FFT permutations, the bits of forward and inverse transforms, Clipper normals and polygon vertices.

The [iterator tests](../tests/test_opaque_iterator_all_any.py) cover short-circuiting, direct generic calls, specializations and forwarding through 141 functions. The translator preserves custom iterator dispatch and leaves unresolved or expanding recursive requirements as TODOs. Separate Rust comparisons cover 28 calls to `itertools` and 41 cases involving UTF-16 and zone lookup in `pz-world`.

The [float formatting tests](../tests/test_fmt_float_display.py) compare Rust’s default `Debug` notation on both sides of the exponent thresholds, including signed zero and subnormals. [Sequence joins](../tests/test_sequence_join.py) copy scalar elements in order and check capacity using the target layout. [Fallible collection](../tests/test_shared_text_result_collect.py) preserves a shared text error and stops at the first failure. Separate tests cover 55 cases across five new TheAlgorithms functions, including the printed output of `fast_inv_sqrt`.

The driver translates named function items into function pointers for pure scalar calls, formats integers through explicit mutable borrows of local strings and reads nested shared slice elements when the element is plain copyable data. The new paths cover four functions in TheAlgorithms and the per-channel median in imageproc. The direct tests compared 46 results and state updates in TheAlgorithms and 16 medians in imageproc. Both runtimes detected integer overflow when encoding a single zero byte in Base85.

The driver lowers standard iterator collection into hash maps with copyable keys and values. It preserves the last value for duplicate keys. It also supports Unicode character case mappings and floating-point display through `ToString`, and keeps `?` local to stored captureless closures returning `Option`. Rust comparisons cover six Morse functions, decimal conversion, three combination-counting functions and a workspace lookup that resolves method and field names.

The driver copies a scalar slice into a fixed array when the lengths match and returns the Rust error value otherwise. It evaluates a mutable slice index once at the borrow site. The generated `GenericImageView` trait in `imageproc` now requires `unsafe_get_pixel`. The three test implementations read the same backing buffers as `get_pixel`. Direct Rust comparisons cover 136 inputs to `bytes_to_word` and 1,280 calls to generic `local_binary_pattern`.

Mutable `zip` evaluates indexed places in Rust order on either side. For numeric arrays the driver supports `flat_map` with a capture-free primitive byte conversion and up to 64 output bytes. Direct comparisons cover 127 results from `blake2` and `blake2b`. Lexicographic tuple ordering enables `contains_greater_value`, checked against Rust for 7,200 combinations of pixel, image and search region.

The driver represents owned arrays of const-parameter length as vectors and checks the length on entry. A Rust `Copy` array can be reused after a call. Indexed writes through a mutable borrow reach the caller's storage. Concrete specializations use fixed arrays. The [array tests](../tests/test_const_param_arrays.py) exercise the generic bodies, their callers and concrete specializations.

The driver lowers binary searches and ordered map iteration for keys with a supported ordering. Shared iteration rejects snapshots that would invoke a handwritten clone. Nested Debug formatters use a separate index for each dimension. The tests compare rectangular matrices, signed zero, NaN and all 79 newly generated workspace formatters against Rust.

The [row filter](../tests/test_image_filter_symmetric_row.py) compares two direct generic calls and three specializations with Rust. The translator copies generic accumulators through a Copy witness and retains trait parameters used as return types. The [histogram tests](../tests/test_imageproc_histogram.py) check Otsu and Kapur thresholds, percentiles and pixel values after histogram matching on six grayscale inputs. The [Peekable tests](../tests/test_peekable_peeking_next.py) check how a rejected item stays cached for the next call. Channel extrema match Rust for grayscale and RGB images. Empty images trigger an assertion.

The [early exit tests](../tests/test_opaque_try_fold.py) compare the generic `Itertools::fold_while` with Rust in 45 cases. They check the returned variant, value and iterator position. Direct calls to a generic `ControlFlow` reduction, its specialization and its caller also check the cursor after a break.

The [iterator tests](../tests/test_impl_trait_into_iterator.py) exercise distinct item types and generated cursors through generic bodies, specializations and callers. [Bits64](../tests/test_imageproc_bits64_new.py) checks all 64 bits and rejects short and long inputs. The [map loan tests](../tests/test_enum_variant_keyed_loan.py) check that nested writes reach the original key on early return and after errors. A forwarding method can borrow the complete string as a lookup key.

The [UTF-8 cursor tests](../tests/test_rev_peeking_next.py) compare `Chars` and `CharIndices` with Rust after acceptance, rejection and exhaustion. Both iterators now implement `PeekingNext`.

The [fold tests](../tests/test_owned_sequence_fold.py) compare the generic `PeekNth::fold` and `MultiPeek::fold` bodies with Rust. Both consume buffered items before forwarding to the inner iterator’s own `fold`. The tests also consume owned elements of `VecDeque` and `LinkedList`. All previous signatures, 1,477 implementation declarations, 1,391 instance requests and 854 specializations match `718c3630`.

The [pixel view tests](../tests/test_imageproc_projected_view.py) compare generated bodies with Rust in 378 grayscale and RGB cases. The 60 translation cases check every pixel, both dimensions and the original buffer with wrap, replicate and constant borders. The fixture supplies the implementation that writes each pixel into the original buffer.

Since `30be12fc`, [Result filters](../tests/test_filter_result_next.py) retain callback state in both directions. [Slice tests](../tests/test_slice_repeat_zip.py) check evaluation order, overflow and writes through zipped iterators. The driver adds two distance transform specializations for the boolean constant, bringing the total to 854.

Since `01b422f0`, [inclusive ranges](../tests/test_inclusive_range_slices.py) preserve exhaustion and UTF-8 boundaries for indexing and replacement. Sorting into split mutable windows writes back to the original slice. The [transposition tests](../tests/test_transposition_encrypt.py) compare three calls to `decrypt` with Rust, including an incomplete final row.

Since `16453d56`, the driver translates `imageproc::seam_carving::compute_energy`. The [image tests](../tests/test_imageproc_compute_energy.py) compare dimensions and all 45 energy values across nine images with Rust. The [slice tests](../tests/test_mutable_chunks_for_each.py) compare writes through enumerated mutable chunks, including partial tails, and check that zero width traps even on an empty slice.

Since `f587e0f8`, the driver translates the four `Itertools` methods `position_max`, `position_min`, `position_max_by` and `position_min_by`. The [owned iterator tests](../tests/test_owned_vec_rfold.py) compare their generic bodies with Rust over 63 sequences, including ties and empty iterators. The [dispatch tests](../tests/test_reference_key_extrema.py) cover integer comparisons on associated items and block callers that lack a witness or override `fold`. Prior signatures, 1,477 implementation declarations, 1,391 instance requests and 852 specializations match.

Since `a25fa966`, the driver lowers boxed integer ranges and their reverse iterators to a pair of bounds and a direction flag. The [rainwater tests](../tests/test_reference_key_extrema.py) compare water volume, maxima and traversal order on seven profiles. They also check early exit and the order of bound evaluation. Mixed sources and arbitrary iterator inputs remain blocked.

Since `9e1918c9`, Rust comparisons cover `find_or_last`, 14 image formats, 381 Moore voting results, 24 patience sorts and interest calculations including stdout. Prior function signatures, 1,477 implementations, 1,391 instance requests and 852 specializations match. The driver retains the inner slice cursor in `Copied` and checks for iterator terminal overrides before lowering a default method to a loop. [Reference tests](../tests/test_reference_key_extrema.py) call the generic bodies, concrete instances and callers. [Print tests](../tests/test_print_services.py) compare floating-point bits and output bytes.

Since `d6d66765`, the driver translates `encrypt`, `hog::copy`, `all_equal`, `all_equal_value` and `PropertyContainer::property_pairs`. A shared view of the remaining iterator elements enables `PeekingNext` on `Vec::IntoIter`. All earlier signatures, 1,391 instance requests and 852 specializations match. Two new `Clone` implementations for `Vec<T>` in TheAlgorithms and image bring the total to 1,477. The [clone tests](../tests/test_field_callbacks.py) compare custom element updates on overlapping slots and cloning on growth. The [property oracle](../benchmarks/pz_property_pairs.rs) checks ordering and values after each insertion.

Since `39dca129`, the driver translates `floyd_warshall`, `k_nearest_neighbors` and `enumerate_haar_features`. The [map tests](../tests/test_tree_entry_modify.py) compare the generic algorithm, a specialization and its caller. The [neighbor tests](../tests/test_deferred_mutable_find.py) exercise mutable tuple bindings and the [Haar tests](../tests/test_imageproc_haar_product.py) check feature order. Six existing Blood signatures add `std.Storable` to the element type of `Matrix<T>` for `identity`, `transpose`, `add`, `sub`, `mul` and `mul_2`. The 1,475 implementation declarations, 1,391 instance requests and 852 specializations match that revision.

The earlier change after `4c948a33` added `strand_sort`, `merge_sorted`, the `chain` and `cloned` constructors and `EncodableLayout::as_bytes` for `[u8]`. The iterator comparisons cover construction and initial state. The byte view requires the audited bytemuck release and identical u8 element types. All prior signatures, 1,475 implementation declarations, 1,391 instance requests and 852 specializations match.

Debug formatting reads standard iterator fields through shared views. Six more itertools formatters now translate. Tests compare the output twice per state and exercise front and back iteration in both regex set variants.

Cartesian products preserve order and evaluate each bound once for signed and unsigned half-open ranges through 32 bits and inclusive ranges through 16 bits. Adjacent pairs from slice iterators preserve the order of shared elements. The three Haar constructors and the three pixel rendering functions now translate. The CoalesceBy formatter preserves the iterator state.

Match guards evaluate once in source order. Dijkstra and Bellman-Ford pass 1,000 comparisons with Rust across generic bodies, specializations and callers. Column sums match 152 output buffers and 208 panic locations. Mutable slice splits retain writes to the original buffer. Iterator searches through a mutable reborrow preserve the position of the original iterator. A concrete iterator that overrides try_fold blocks a next-based search. Optional slots can hold an owned snapshot. Text coercions invoke the resolved local Deref implementation, enabling boolean map keys and a new Reference<str> specialization in serde_json.

Ordered map traversal and heap entries with shared references now support both generic Prim algorithms. The driver checks that the referenced elements are Copy under the Rust bounds. Shared receiver adjustments support 26 owned JSON deserialization methods. Direct Rust comparisons cover the selected visitor, its result and error text. Callback signatures use rustc to instantiate bound regions. Hash collection operations evaluate the destination, key and value before replacing a map entry.

Mutable slice iteration writes through to the original buffer in imageproc. Trait method arguments now specialize separately from the enclosing trait parameters. Rust comparisons cover row sums, JSON serialization with custom array formatting and write errors, borrowed and owned enum keys, float formatting and each texture level.

Ordered map indexing, mutable lookups, set membership and heap construction enable generic Prüfer encoding and decoding. Eight iterator clone methods dispatch to the selected implementations in field order. Rust comparisons cover 595 Prüfer calls, 40 expected failures, cloned iterator state and 96 cases for player and vehicle IDs.

In the previous group the driver added 8 source bodies. It preserves every previously generated body and signature, all 1,449 prior implementation declarations and 847 specializations across 1,387 requests.

The driver flattens owned vector rows in order and checks external trait implementations against the operations the program actually uses. Rust comparisons cover 300 matrix conversions, the 36 expected matrix failures, histogram updates, pixel distances and the remaining entries in five ordered map cursors. Matrix failures preserve the failed condition but lose the Rust panic text.

In the previous group the driver added 17 bodies across four libraries. All previously generated bodies, their signatures, 1,449 implementation declarations and 847 specializations are preserved. Six additional requests in `image` have TODOs, bringing the total to 1,387 requests.

The new bodies cover convex hulls, graph updates through `BTreeMap::entry`, tournament sorting, both contour finders, iterator position and reverse traversal, and three JSON deserialization methods. Rust comparisons cover point order and coordinate bits, map state on early return, iterator exhaustion and visitor errors. Blood providers for the affected traits supply `expecting` and the numeric conversions used by their callers.

The library changes cover owned stacks, B-tree splits, tuple ordering, iterator adapters, capture groups, JSON visitors and escapes, pixel operations and image decoders. The stack lowering checks that the destructor drains the chain without other effects. Borrowing a node through `peek` or `peek_mut` still has a TODO. Blood callers implementing the generated pixel and accumulator traits now need channel access and accumulator operations. JSON visitors supply their error implementation.

The workspace adds 24 initializers from `thread_local!`, six constructors and three functions that calculate iteration order and weighted selection. Direct comparisons cover 554 initial values and 2,282 assertions about order, callback arguments and results. Two Rust probes invoke the constructors used by the macro.

The earlier change after `e7852bc` added ten bodies and preserved all previous signatures, 1,444 implementations, 1,368 instance requests and 827 specializations. The two workspace bodies format script load errors and validate server settings. The 55 Rust comparisons check the error text and when the validation callback runs.

In `itertools`, `fold1` forwards an immutable non-Copy callback to the iterator's own `fold`. Mutable or Copy captures still have TODOs. In `serde_json`, six bodies handle owned and borrowed enum values. `JsonUnexpected` delegates formatting to dependency MIR for the variants that earlier unguarded arms leave reachable. The tests compare 86 enum cases and 158 display strings with Rust, including infinities and NaN.

The earlier change after `8fd8f5d` added six library bodies and two workspace bodies. An implementation of `PeekingNext` for byte iterators brings the total to 1,444 implementations. The generated `DoubleEndedIterator` trait now requires `nth_back`. The two test iterators implement it.

Inclusive slice operations evaluate each bound once. Reversing a slice swaps elements in place. Rust comparisons cover the return value and mutated slice on 133 inputs to generic `pancake_sort` (which requires `Copy` in Blood), 132 calls to generic `wave_sort`, 124 convex hulls, 400 longest increasing subsequences, 375 iterator states for `dropping_back` and 356 cases for `PeekingNext`. An empty input to `wave_sort` triggers the same overflow as in Rust. The workspace comparisons check device removal and water updates in 103 cases with 866 assertions.

The previous update introduced eleven scalar Copy implementations in `itertools`. The generated `ExactlyOneError` methods require Copy items and `enumerate_graph` requires Copy keys. The row iterator tests explicitly connect the Debug implementation of `Luma<u8>` to its generated method.

Compared with `d647d19`, the earlier change added 21 library bodies and 18 workspace bodies. It retains all prior signatures, 1,419 implementation declarations and 825 specializations. The new output includes 12 more implementations in `imageproc`, one in `pz-popman` and two specializations of the cumulative energy calculation. Direct comparisons with Rust cover closest pairs, Naive Bayes, template scores with and without masks, iterator bounds and formatting, nested JSON and the 18 new workspace bodies. The file tests compare every byte in four 65,536-byte buffers and the chunk counts after truncated and complete reads.

The earlier array change added 13 bodies in `itertools`, `BasicBloomFilter::default` in TheAlgorithms and three byte readers in the workspace. All previous signatures and 1,419 implementation declarations are preserved. Direct Rust comparisons cover 14 filter capacities, 252 array operations and 168 calls to byte readers, including truncated inputs and the final cursor position.

[Mutable chunk tests](../tests/test_mutable_chunk_positional_zip.py) check iteration order and writes through zipped ranges. [Vertical blur tests](../tests/test_image_box_blur_vertical.py) compare 16 specializations with Rust. Resolving shared arguments against the concrete receiver enables `DynamicImage::crop_in_place`. [Vector tests](../tests/test_vec_reserve.py) check receiver evaluation and bounds for `shrink_to_fit`. Blood preserves the elements and length. Allocated capacity is outside the model.

[Reverse iteration](../tests/test_positions_enumerate_next.py) reads the remaining length once before polling from the back. [Horizontal blur](../tests/test_image_box_blur_horizontal.py) preserves the source offset across nested chunk zips. The driver also translates byte signatures of different lengths in `image::guess_format`.

[Chunk cursor tests](../tests/test_mutable_chunk_cursor.py) check offsets after advancing and splitting a mutable slice. This enables [separable convolution](../tests/test_image_filter_2d_sep.py) across twelve pixel formats. [Cross-type equality](../tests/test_cross_type_partial_eq.py) preserves operand order in `PeekNth::next_if_eq`. [Iterator folds](../tests/test_fold_item_accumulator.py) start from the current cursor and preserve concrete overrides.

Rust comparisons cover 156 states of `MultiProduct::size_hint`, 85 HDR buffers, 768 color profile checks and 187 calls to `GameVersion::parse`. The driver also translates `DynamicImage::to_alpha_mask` through an owned slice iterator.

The driver restores the borrowed child after a recursive B-tree insertion. Rust and Blood produced identical keys, child order and subtree sizes for 216 input sequences with duplicates and up to 150 insertions. A shared cursor searches packed B-tree children. All 3,672 searches matched Rust and preserved the tree.

Rust and Blood produced the same sorted values and binary tree shape for 186 inputs to `tree_sort`, including duplicates and both `i32` extremes.

Two calls to `Diff::clone` on each of 72 inputs matched Rust, including the order of custom iterator clones and the state of the original fields.

Rust and Blood agreed on 80 sequences of 24 union-find operations through two constructors, including parent links, sizes and the key map. Compared with `d82df711`, three receivers change from `UnionFindView` to the full structure. `find_by_key` and `union_by_key` take `mut UnionFind<T>`, and `count` takes `UnionFind<T>`. The 97 permutation cases compare output order, existing entries and restoration of the input. The histogram tests compare 126 inputs, including repeated keys and both `i32` extremes. The mode tests cover tied counts and Unicode keys.

Rust and Blood agreed on Huffman construction for 144 alphabets, encoding for 144 messages, code tables for 60 trees and decoding for 196 streams. Tests also compared 80 stack histories with shared and mutable access to the head and 144 heap traversals before and after removal. In `imageproc`, `local_maxima` preserves chunk order and `compute_intensity` uses the associated pixel component type. Its tests supply `Pixel` implementations for `Luma<u8>` and `Rgb<u8>`.

Compared with `75c9ad09`, `prufer_decode<V>` adds `BaTrait_std_marker_Copy` and `BaTrait_std_marker_Freeze`. In 120 cases Rust and Blood produced the same ordered adjacency lists and preserved both inputs. The 14 additional `imageproc` implementations cover `Position` and `Score` for `Corner` and `Freeze` for 12 primitive types.

The `ExactlyOneError` formatter tracks whether a field has already been written across match arms. On the full `itertools` port, 80 sequences matched Rust for 514 debug strings and 514 calls to `next()`. The generated trait bounds add 12 primitive `Freeze` implementations.

Unix path snapshots preserve invalid UTF-8 bytes through extension lookup and formatting. On the full `image` port, 797 formatting cases and 1,078 path and extension cases matched Rust. The generic path calls used test implementations of `AsRef`. Another 304 cases compared `ImageReaderOptions::format` after setting or clearing a format and when inferring it from an extension. Rust opened files and Blood received the same extension bytes because `open` is still a TODO.

Separate tests compared two consecutive Debug calls on 72 `Diff` values with Rust, including iterators with observable clone behavior. The `UnsupportedError` tests compared Display and Debug byte for byte on 1,083 inputs covering all five variants.

The driver moves owned errors into boxed payloads and preserves the result of each match arm across `?`. Separate tests compared 557 HDR and PNM cases and error conversions with Rust. The PNM tests supply the parsed header fields through a reader witness. The full header parser remains a TODO.

The TGA decoder reverses rows by zipping disjoint mutable windows. The translator computes the reversed index from the full right-hand chunk count before truncating the zip. Separate comparisons with Rust checked 600 cases of `fixup_orientation` on the generated library. Another 896 cases exercised `read_encoded_data` with raw and run-length packets, comparing the output bytes, reader position, call count and errors.

The standard conversions from `&str` and `String` to boxed errors enable four BMP bodies and one each for ICO and TGA. Tests compared bytes and errors against Rust for 576 BMP and 125 ICO cases. Another 504 cases checked two private TGA methods extracted from the pinned source, including partial writes before an invalid index.

The `GroupInner` formatter reads the remaining items of each buffered cursor. Separate tests checked two consecutive Debug calls against Rust for 128 groups, including partially consumed and exhausted cursors.

The HDR and PNM error formatters preserve the numeric parse error kind and hexadecimal padding. Tests compared two calls each to Display and Debug against Rust for 1,580 inputs. The WithPosition formatter passed 48 sequences with 480 Debug strings and 240 calls to next using a Blood test iterator. The driver rejects Peekable operations when the specialized Fuse implementation can poll an exhausted iterator again.

The driver formats vectors of scalar indices and linked lists in order. It reads derived iterator fields through shared views. Tests compared Rust and Blood on 72 Powerset sequences, 128 ChunkBy and IntoChunks states, 90 MergeBy sequences and 80 Queue sequences. Blood used test iterators and the borrow flag corresponding to each Rust RefCell state. An exclusive loan produces `<borrowed>` until release. The Queue formatter comes from a derive and counts separately from source bodies.

The generic free function `itertools::join` binds its owned cursor once before borrowing it for the method call. Nine Rust comparisons exercise the generated method. For `AVLTree::contains` and `Treap::contains`, 1,600 searches on 160 reconstructed trees check the generic results and the tree structure against Rust. Reading the compiler's concrete `type_name` constants enables 12 `ImageBuffer` Debug specializations. The 240 image cases compare 960 strings, including zero-height buffers.

The AVL and Treap iterators keep snapshots of shared nodes in a private stack. The driver checks the standard Box conversion, the vector operations and the uses of each popped node. It rejects captures and address observations. On 160 trees reconstructed from Rust, direct calls to the generic node and value iterators matched 4,176 elements each. The tests check metadata, stack sizes after each step and three reads after exhaustion.

The [join tests](../tests/test_itertools_join.py) check the iterator dispatch that permits repeated calls to `next`. The free function fixture calls the generated method. On the full port, 480 cursors produced 1,440 matching strings and cursor positions, including resumed iteration after `None`. Derived formatters for log records and builders matched Rust on 270 inputs with preformatted dynamic arguments. Five PZ error constructors matched 570 Rust messages in 228 tests. Together the libraries and workspace add 54 scalar implementations for formatting. Existing signatures and all 1,476 specialization requests match the previous measurement.

The [sorting tests](../tests/test_sort_permutation.py) check collection through the original iterator and reject unverified overrides of `size_hint`. On the full itertools port, 288 input sequences produced 576 matching results for direct calls to `sorted` and `sorted_unstable` with a test cursor. The cases include duplicates, partial consumption and early exhaustion.

The [Debug tests](../tests/test_fmt_debug_text.py) format a recursive enum twice through shared borrows of boxed fields. On the full TheAlgorithms port, 240 cases matched 480 strings from the original Huffman and decision tree definitions, including random forests. The [collection tests](../tests/test_sort_permutation.py) compare the keys and serial numbers of owned records through a generic function and two callers. Sorting distinguishable ties with a custom ordering remains a TODO.

A borrowed `Box<T>` can lend its payload to a single trait method. The [forwarding tests](../tests/test_reference_fields.py) cover shared and exclusive calls and reject escaping loans. On the full image port, all 11 generic `ImageDecoder` methods ran with a test decoder. Rust and Blood agreed on the byte written before a dimension error and the decoder state at the next read.

The [extension tests](../tests/test_projected_moves.py) distinguish calls to `Extend` with `Some(item)` and `once(item)`. A collection can observe the source type. On the full itertools port, direct calls to both generic partition methods with test cursors matched Rust in 192 cases, including output order and early exhaustion.

The ICO decoder selects the best entry with a cached tuple key. On the full image port, 253 cases matched the private Rust function, including ties, zero-encoded dimensions and the error for an empty directory. The [eager error tests](../tests/test_typed_option_payload.py) check evaluation order and reject constructors that could return a value with observable destruction.

The translator can lend an exclusively borrowed record field to a resolved dependency method that returns unit. The [cross-crate tests](../tests/test_exclusive_view_reads.py) cover changes to the owner and rejection of escaping borrows. On the imageproc port, 110 tests construct row and column views and compare their lengths and 4,300 pixel values with Rust after 410 writes.

An exclusive view can reborrow a local record for one immediate call. The translator restores the modified field to its owner on return. The [view tests](../tests/test_exclusive_view_reads.py) also exercise reuse and closure capture. On the imageproc port, 198 tests compare 76,632 values against Rust, including squared distance bits, morphology output bytes and input preservation across all three distance norms.

The [projected pixel tests](../tests/test_imageproc_projected_view.py) call the generic horizontal, vertical, separable, equal-kernel and Gaussian filters with test implementations of the pixel traits. On the complete imageproc port, the five generic functions and their five concrete counterparts each passed 140 native cases comparing 22,932 bytes with Rust. Both paths trapped on unequal kernel lengths. The translator reborrows a checked range in the original vector during one call and resolves scalar constructors through dependency MIR.

The generic `filter` passed 210 grayscale cases with seven kernel shapes and 15,351 output bytes checked against Rust. The pixel view tests also cover RGB. The callback used its call count in the pixel value. Rust and Blood stopped at the second call in the panic case. The translator accepts a projected destination in a mutable zip only when it can prove direct writes without saving or capturing the destination.

The generic `filter_clamped` passed 210 cases with 15,351 output bytes checked against Rust. Both filter tests also compare the original input after the call.

The six Sobel, Scharr and Prewitt filters, `laplacian_filter` and `sharpen3x3` passed 120 native cases comparing 105,264 output values with Rust. Concrete function items require a representable signature and direct invocation. In the PZ workspace, 210 cases compared the generic and specialized bodies of `java_regex_split`, `split` and `scan` with Rust, including the last character read.

The generic `median_filter` passed 240 cases comparing 11,520 bytes and the original input. Both implementations trapped on a radius of `i32::MAX` for a single pixel. The translator keeps the checked buffer range through two adjacent bindings and rejects reuse or capture of the slice.

The integral image tests compare sums and squared sums for grayscale and RGB inputs in 132 generic cases and 66 specializations. The port adds ten numeric `AddAssign` implementations. Tests for `sharpen_gaussian` and its callees compare pixel bytes, floating-point bits and callback order across 8,772 pixels. The private `compute_bottom_up_min_cumulative_energy<C>` now requires `Clone` for repeated values. The generic body and both integer specializations passed 100 comparisons with Rust covering 14,144 output values.

At `b15811d2`, the ten translations took 31.79 seconds in sequence. Native tests took 26.03 seconds with fresh databases. Compared with `ae78f72`, that run added 762 library bodies. It retained all 4,697 previous bodies including the three UnionFind methods and `prufer_decode` with the signature changes described above. The 1,141 implementation declarations include `IntoIterator` for `VebTreeIter` and both iterator traits for `BresenhamLineIter`. Direct lowering of `Mask::diamond` removes the unused `Fuse` clone.

Compared with `9babfe4b`, the driver added 18 bodies in `regex` and four in `image`. All prior signatures and implementation declarations matched. Rust comparisons cover 528 formatting results for byte matches and captures, 512 replacements and expansions, and 51 image error messages. The Python suite passed all 1,685 tests across nine partitions.

The driver translates integer durations in seconds, milliseconds, microseconds and nanoseconds. The [duration tests](../tests/test_duration_constructors.py) compare the generic body, its concrete specialization, a caller and a side effect with Rust. Eight inputs exercise the conversion from `image::Delay` to `Duration` and the driver now emits `Into<BaDuration>` for `Delay`.

The driver translates 13 more bodies in `image` by resolving the built-in `Default` derive on enums. It forwards mutable comparator parameters in `itertools::heapify`. In TheAlgorithms/Rust, it translates the palindrome check with a double-ended cursor over pure character transformations and both Karatsuba functions using 128-bit decimal conversion. Rust comparisons also cover unsigned saturating powers, rounding up with overflow checks enabled and disabled, and derived defaults containing standard hash maps and sets.

The driver now uses a separate witness for Rust’s implicit copies. Calling a handwritten `Clone` for these copies could change the value or run user code. The 87 signature changes between `c6e04ce` and `ae78f72` affect only `Copy` and `Clone` witnesses (45 in `image`, 19 in TheAlgorithms/Rust, 15 in `libm` and eight in `imageproc`). All 87 add a copy witness. Of those, 17 also retain a clone witness. Callers that supply their own trait implementations may need to provide the new copy operations. The driver emits scalar implementations. The [callback tests](../tests/test_field_callbacks.py) use a type whose explicit `clone` adds 100 to distinguish the two operations.

The grouped reduction tests compare changes to the accumulator and the order of mutable callbacks. They cover primitive keys and the standard hash builder. The graph and sorting tests compare in-place mutations through borrowed vectors and check that unwrapping a missing value traps.

The new fixtures compare compound serialization and reader position with Rust, including partial output after a write fails. Image tests mutate the original buffer through nested views and check that conflicting mutable borrows fail. Regex tests cover capture names, slot counts and empty capture locations for both byte and string patterns.

Generic matrix tests call the original bodies, a scalar specialization and its caller. Field callbacks use separate `Fn` and `FnMut` witnesses. JSON reader tests compare byte columns and line numbers with Rust at every offset, including EOF. The byte search translation requires the verified crates.io archive and matching sources for `memchr` 2.8.4. Local replacements keep their own behavior.

For overloaded compound assignments, the driver evaluates the receiver index once before evaluating the right operand. [Rust comparisons](../tests/test_overloaded_compound_place.py) cover early returns, nested fields, Fenwick tree updates and the flow and ordered edges of a Dinic network. Receivers that require custom `DerefMut` remain blocked.

The translator uses rustc’s `Copy` proof for overlapping slice copies and checks `TrivialClone` before filling slices of structures. It can also prove that a private trait requires `Copy` when all its implementations are concrete and copyable. Tests call the RGB and RGBA channel swaps directly and compare the coordinates and order of the points returned by `approximate_polygon_dp` with Rust.

The Rust oracle checks 18 inputs to `ipv4_to_decimal`, including the payload of `InvalidOctet`, integer overflow and malformed addresses. The driver can propagate numeric parsing failures through `?` when the selected `From` body ignores the error and returns a unit variant. It checks the body and the absence of drop effects before discarding the original error.

For an optional string field, `get_or_insert_with(...).clone()` evaluates a capture-free closure only on a cache miss. A test modifies the returned string and compares the next read with Rust.

For owned vectors in a local option, `get_or_insert_with(Vec::new).push(value)` installs the empty vector before evaluating the argument. [Direct tests](../tests/test_std_batch3.py) exercise early returns, generic pushes and a concrete specialization. Custom vector initializers remain blocked.

[Slice comparisons](../tests/test_std_batch3.py) dispatch `PartialEq::eq` for matching prefixes and suffixes of Copy elements. Tests call the generic and specialized functions with a type that compares by parity. [Optional mutable loans](../tests/test_optional_get_mut_loan.py) support immediate use of an element returned by a vector field's `get_mut`. The translator rejects overlapping owner access and escaping loans. [Numeric tests](../tests/test_std_batch3.py) compare ASCII byte conversion, power-of-two checks through u128, wrapping division and `is_ok_and` on parse results against Rust.

Slice and deque rotations now swap elements in place without requiring `Clone`. Fixtures call `binary_insertion_sort<i32>` on four sequences and `rotate_to_value<i32>` on four deques, including a repeated target. The [rotation tests](../tests/test_std_batch3.py) cover borrowed subranges, evaluation order and excessive shifts. The Rust oracle also checks both halves of the 128-bit result of `binary_lifting_fibonacci` from 0 through 185.

The Rust fixtures check decoded UTF-8 bytes in `run_length_decoding`, the bits of `area_of_polygon` in both winding orders and the result of `perfect_square_binary_search` up to the last input before the first square overflows. The [numeric and text tests](../tests/test_std_methods.py) compare every pair of `i8` and `u8` operands for `midpoint` and verify that parsing and removing a Unicode scalar evaluate each input once in Rust order.

The translator now handles owned const arrays and generic iterators that convert items through `Into`. Tests call the generic bodies directly and compare sorted map entries, duplicate keys and the state of `SerializeMap` after a failed write with Rust. Unsupported iterator overrides and ambiguous conversions still produce TODOs. A byte cursor and a break to the immediately enclosing loop allow `base64_decode` to preserve both the bytes and the first invalid input byte.

`std::fs::copy` declares `BaFileCopy` and returns a byte count on success. `rename` requires `BaPathRename`. Both services receive separate source and destination path bytes in Rust evaluation order. `remove_file` and `remove_dir` use distinct operations on `BaPathRemove`.

`PathBuf::new` produces an empty byte buffer. On Unix targets, `Path::is_absolute` and `Path::is_relative` inspect the first encoded byte without querying the filesystem. The workspace oracle checks eight input paths against Rust and all fields of three newly constructed `LotHeader` values, including 1,024 intensity entries per header.

Standard `std::fs::write` declares `needs { BaFileWrite }`. The provider receives the path and contents as separate byte slices and returns success or an I/O error. The translator evaluates the path before the contents. It accepts standard strings, byte slices, arrays and vectors. Custom `AsRef` conversions stay blocked.

Standard `std::fs::create_dir` and `create_dir_all` calls declare `needs { BaDirectoryCreate }`. The provider receives the original path bytes and returns success or an I/O error. The workspace tests check that `mkdirs` skips existing paths and ignores creation errors. They also verify that `ensure_subdirectories_exist` stops at the first error and preserves the directories already created.

Standard `std::fs::read` and `read_to_string` calls declare `needs { BaFileRead }`. The provider takes the path bytes and returns a byte vector or UTF-8 text, or an I/O error with its kind and message. The [file tests](../tests/test_file_read.py) compare Rust and Blood on missing files, invalid UTF-8, embedded NUL bytes and permission errors where supported.

The standard Rust path methods `exists`, `is_dir` and `is_file` declare `needs { BaPathMetadata }`. Providers receive the original platform bytes. They follow symbolic links and return false for a failed lookup, matching Rust. [Metadata tests](../tests/test_path_metadata.py) check the generic function, its specialization and the caller.

Functions that read the Unix clock declare `BaClock`. Output macros use `BaStdout` and `BaStderr`. [Clock tests](../tests/test_typed_clock.py) cover dates on either side of the epoch. [Output tests](../tests/test_print_services.py) check each stream against Rust with Unicode and reordered arguments. Hash map reconstruction requires order-independent inserts using the complete source key. The queue returned by `initialize_men` exposes hash order and still has a TODO.

The new generic call in `itoa` requires eight `Integer` and eight `Sealed` implementations. The driver also emits ten primitive `Clone` implementations. On this target, `usize` and `isize` can share implementations with `u64` and `i64` respectively when the associated types and constants match and any methods forward directly. The same checks enable four additional implementations in `image`, covering `Primitive` and `WithBlurAcc` for both 64-bit types.

Six bodies write signed integers in `itoa`. Five private variants let the unsigned formatters write into an exact-length slice of the original buffer. The mutable `zip` path requires one input item per position. It rejects filters that skip items and maps with observable effects. Tests compare NaN payloads and signed zeros bit for bit for qualified float operations.

The fixtures call the generic hash table methods directly and compare growth, collisions and duplicate lookup order with Rust. Four JSON bodies cover ordered map append, indexing, `clone_from` and conversion from `Vec<T>`. Tests invoke the generic conversion directly and compare key order, duplicate replacement and reuse after copying with Rust. The hash tests invoke the generic methods directly and compare the sequence of writes with Rust. The generic `ImageBuffer::deref` returns every sample in the container, including any beyond the image dimensions. In `image`, a generic `Deref` implementation for `Vec<T>` replaces the byte-only implementation and supports `ImageBuffer::from_vec` with an associated subpixel type. The regex byte replacement trait now requires both `no_expansion` and `replace_append`. The standalone `no_expansion` body for byte slices is available, but the driver cannot generate a complete trait implementation for them yet.

The partition fixture compares both 64-bit words with Rust for six inputs up to 500. Indexed updates evaluate the right operand first and check each index before evaluating the next. The log fixtures compare the initial ranges of both iterators. Separate tests consume opaque iterators with captureless closures, exercise early exit and verify interleaved calls to `next` on two distinct closures. A panic on the second call and an unwrap on an absent value trap in the corresponding functions.

[Partial specialization](../tests/test_projected_moves.py) fixes the concrete reader type while keeping the visitor generic. In `serde_json`, 136 additional cases compare 128-bit keys and parser results against Rust, including both halves of the value and error positions. Two reader specializations still require `serde::de::Expected`.

The JSON fixtures compare bytes, error messages and write counts with Rust when the writer fails at each of five successive calls for a string and at each write for characters encoded in one to four UTF-8 bytes. They call 58 generic deserializer bodies with owned and borrowed maps. They compare the error text for unconsumed entries against Rust. Thirteen generic `MapKey` methods and the reader forwarding method exercise escaped and borrowed strings with test readers. The checks cover visitor selection, cursor position and scratch storage. The iterator fixtures compare predicate calls as well as the result of `find_or_first`.

The builder fixtures check the receiver and the returned value after 72 syntax updates across the four regex builders and eight setters on `log::RecordBuilder`. A mutable partial view can return the original receiver when rustc identifies a unique mutable input and the final expression names that input.

Compared with `6185539`, 93 previously generated signatures changed. The counts are 18 in TheAlgorithms/Rust, 17 in `imageproc`, one in `json`, 43 in `image` and 14 in `libm`. Changes include explicit return provenance for shared slices and updated generic bounds. The ten libraries contain 1,252 `impl` lines, up from 723 in that baseline. Handwritten `Pixel` implementations supply `apply`, `apply2` and `apply_with_alpha`. The `map_without_alpha` fixture calls the generic body directly and supplies a `map_with_alpha` implementation that passes the alpha value by move.

The driver emits the two `Float` implementations for `libm`, including `IMPLICIT_BIT`. The tests invoke all three generic `Norm` functions for both float widths and compare the f64 specialization. Another 42 bitwise checks cover direct calls to generic `sqrt` and `sqrt_round` and both `sqrt_round` specializations, including signed zero, subnormals and positive infinity.

At [libm 8f7436d](https://github.com/rust-lang/libm/tree/8f7436d260f000f054042545bb6e4c0d99fe35b2) with default features, all 1,029 active source bodies and all 82 requested specializations passed checking. Two automatically derived `Debug` methods for `u256` and `i256` remain TODOs outside the table.

The 642 native `libm` tests run 41,795 assertions. They call generic `fma_round` directly on 72 inputs across both float widths and all four `Round` arguments, comparing result bits and status with the original Rust body. This revision ignores the rounding argument. The formatter tests compare 255 strings with Rust, including direct calls to `fmt_any_hex`, `LowerHex`, `Display` and `Debug` for scalars and pairs. They cover signed zeros, subnormals, infinities and both NaN signs.

The ten reports list 2,239 local instances under `instances`. The driver emitted 2,139 of them and recorded a TODO for 100. The driver emitted 472 of 516 derived methods. The table counts original function bodies only. A generic body keeps its TODO when only a concrete instance succeeds.

Generated share is the number of emitted function bodies divided by all active bodies the driver counted. Each body counts once regardless of size. The compiler counts private functions, methods and macro expansions and excludes automatically derived implementations. The earlier [syntax inventory](../benchmarks/README.md#rust-inventory) scanned 14,183 functions including tests, examples and inactive source, so its percentage uses a different denominator.

On macOS arm64 with Blood 0.0.19, the most frequent first blockers were unsupported items (813), callers of blocked functions (518), generic arguments that move (97), generic trait operations (95), const generics (91) and external types (70). For example, the generated code lacks a representation of the compiled regex engine. These counts reflect one diagnostic per blocked function. Additional blockers can surface once that diagnostic is resolved.

Follow the [typed setup](../skills/blood-anything/references/automation.md#typed-rust-translation) and check out each pinned revision under `../clones/<basename>`. Review the crates before running Cargo. Dependency resolution, platform and active features can change the counts.

~~~sh
set -e
export RUSTUP_TOOLCHAIN=nightly-2026-10-01 BLOOD_NO_VERDICT_CACHE=1 CARGO_PROFILE_DEV_DEBUG=0
for name in Rust image imageproc itertools itoa ryu regex log json libm; do
    crate="../clones/$name"
    if [ "$name" = libm ]; then crate="$crate/libm"; fi
    python3 skills/blood-anything/scripts/ba.py translate "$crate/Cargo.toml" "port-$name" --rustc --mir-fallback
    (cd "port-$name" && blood check --json --all-errors)
    if [ -f "benchmarks/mir/$name.blood" ]; then
        cp "benchmarks/mir/$name.blood" "port-$name/mir_test.blood"
    fi
done
PYTHONPATH=tests python3 -m unittest test_mir_fallback
~~~

For the default run, omit `--mir-fallback` and the copy of the four MIR fixture files. Use fresh output directories for each run. The [native test loop](#runtime-comparisons-in-cargo-packages) below executes all test files in each package.

To repeat the focused comparisons from the repository root with the same checkouts and toolchain, run the following commands.

~~~sh
export BA_ALGORITHMS_CHECKOUT="$PWD/../clones/Rust" BA_IMAGE_CHECKOUT="$PWD/../clones/image"
export BA_ITERTOOLS_CHECKOUT="$PWD/../clones/itertools" BA_IMAGEPROC_CHECKOUT="$PWD/../clones/imageproc"
export BA_REGEX_SOURCE="$PWD/../clones/regex" BLOOD_ANYTHING_SERDE_JSON="$PWD/../clones/json"
PYTHONPATH=tests python3 -m unittest test_image_metadata_blocks test_object_callback test_hash_key_order test_hash_set_order
PYTHONPATH=tests python3 -m unittest test_select_prefix test_projected_try_for_each test_adapter_collect
PYTHONPATH=tests python3 -m unittest test_unstable_float_projection test_itertools_tail test_cow_payload test_image_color_conversions test_image_gaussian_chunks
PYTHONPATH=tests python3 -m unittest test_nested_cursor test_slice_peekable test_imageproc_mir_oracle.ImageprocRotatingCalipers test_imageproc_noise
PYTHONPATH=tests python3 -m unittest test_imageproc_gradients test_generic_trait_args test_image_dynamic_transforms test_successors test_option_pair_assert test_itertools_permutations
PYTHONPATH=tests python3 -m unittest test_nested_option_rows test_prefixed_collect test_hash_local_order test_itertools_tuple_windows
PYTHONPATH=tests python3 -m unittest test_local_array_capture test_projected_array_zip test_symbolic_row_edits test_scalar_result_witness
PYTHONPATH=tests python3 -m unittest test_chunk_stream test_mutable_cursor_fields test_io_bytes_scan test_bytemuck_identity_cast
PYTHONPATH=tests python3 -m unittest test_forwarded_callbacks test_rand_distributions test_imageproc_distributions
PYTHONPATH=tests python3 -m unittest test_huffman_compression test_boxed_map_cursor test_map_visit test_cycle_collect test_merge_fold
PYTHONPATH=tests python3 -m unittest test_result_slot test_typed_borrows test_path_snapshots test_image_derived_default_probes
PYTHONPATH=tests python3 -m unittest test_image_jpeg_decoder test_png_reader test_pnm_checked_headers test_hdr_scanlines
PYTHONPATH=tests python3 -m unittest test_image_filter_symmetric_row test_size_of_layout test_copy_owned_argument test_slice_reader
PYTHONPATH=tests python3 -m unittest test_imageproc_binary_descriptors test_std_rng_range test_image_thumbnail test_typed_num_cast
PYTHONPATH=tests python3 -m unittest test_boxed_fn_fields test_image_sampling_passes test_image_colorops_copies test_image_grayscale_types
PYTHONPATH=tests python3 -m unittest test_shared_item_impl test_avif_builder
PYTHONPATH=tests python3 -m unittest test_jpeg_encoder test_image_jpeg_builder
PYTHONPATH=tests python3 -m unittest test_once_tail test_boxed_error_parameter test_boxed_stream test_locked_os test_locked_table
PYTHONPATH=tests python3 -m unittest test_itertools_slot_terminals test_buffered_cursor test_impl_trait_into_iterator
PYTHONPATH=tests python3 -m unittest test_imageproc_open test_imageproc_textdraw test_png_encoder test_hdr_encoder_calls
PYTHONPATH=tests python3 -m unittest test_gif_writer test_image_blend_rows test_apng_sequence test_webp_operations
PYTHONPATH=tests python3 -m unittest test_trait_output_type_parameter test_image_filter_2d_sep
PYTHONPATH=tests python3 -m unittest test_multizip test_cursor_loan test_rc_owner test_key_table_debug
PYTHONPATH=tests python3 -m unittest test_generic_hash_visits test_returned_scan test_huffman_demo
PYTHONPATH=tests python3 -m unittest test_imageproc_text test_parallel_grid test_imageproc_parallel_filters
PYTHONPATH=tests python3 -m unittest test_exact_chunk_bindings test_image_flat_copy test_linked_projection
PYTHONPATH=tests python3 -m unittest test_image_cicp_profiles test_promoted_unit_object test_fmt_mutable_chunks
PYTHONPATH=tests python3 -m unittest test_bounded_copy test_pnm_entrypoints test_qoi_operations
PYTHONPATH=tests python3 -m unittest test_tiff_reader test_png_reader test_gif_reader
PYTHONPATH=tests python3 -m unittest test_ndarray test_mapped_terminal test_record_sort
PYTHONPATH=tests python3 -m unittest test_regex_replace test_const_param_arrays test_json_mapkey_bool test_loan_operations test_json_formatter_writer test_image_bmp_profiles test_image_float_cast test_imageproc_bench_image test_imageproc_pixel_diffs test_imageproc_projected_view test_custom_partial_eq_chain test_string_sort_last
PYTHONPATH=tests python3 -m unittest test_itertools_format_cell test_imageproc_mask_rows test_pair_loan test_default_entry_fold test_array_edit
PYTHONPATH=tests python3 -m unittest test_json_boundaries test_once_chain test_iterator_query
PYTHONPATH=tests python3 -m unittest test_iterator_slice_order test_image_exif_cursor test_byte_order test_try_for_each_byteorder test_spare_byte_cursor
PYTHONPATH=tests python3 -m unittest test_tree_insert test_tree_delete test_tree_write test_link_push test_link_pop test_link_remove test_link_drain test_random_state test_group_fold test_key_table test_cursor_loan test_projected_moves test_input_span test_paired_enum_writeback test_typed_nested_projections test_overloaded_compound_place test_image_row_counts test_image_field_slice_views test_image_projected_pixels test_imageproc_hough test_transparent_slice_casts
~~~

### Runtime comparisons in Cargo packages

An earlier run recorded 91,886 Rust/Blood comparisons on 1,873 functions across all ten partial Cargo packages. In standalone files, 28 functions copied from TheAlgorithms/Rust, `serde_json` and `imageproc` passed 960 comparisons, six numeric exports from the [example](../examples/translate/typed.rs) passed 192 comparisons and four extracted `libm` helpers passed 256.

The [test generator](../benchmarks/typed_generics.rs) calls the pinned Rust libraries and writes assertions into the Blood packages generated above. For `itertools`, they exercise nine methods on all three variants of `EitherOrBoth<i32, u32>` and both variants of `FoldWhile::into_inner`. For `imageproc`, they compare both coordinates from `Point::new` and `Point::from(Corner)` on three inputs, including `u32::MAX`. For TheAlgorithms/Rust, they compare the full Catalan sequence and the last digit of the Fibonacci sum at six input sizes. Three tests call the generic linked list constructor `Node::new` directly and compare its visible value with Rust.

The immutable snapshot cases cover checked slice indexing in `kth_factor`, the private JSON digit test, JSON string and number accessors, four optional PNM header views, the PNM decoder header, the flat descriptors of both image views and all twelve immutable dynamic image accessors. They use the pinned Rust implementations as oracles, including public constructors for the PNM values and an extracted private body for `starts_with_digit`. Recursive JSON values cover object and array snapshots, numeric indexing, and owned and borrowed `IntoDeserializer` identity implementations. Borrowed textual keys cover `Map::get`, `contains_key`, `get_key_value` and `remove`, plus full-string indexing through both `str` and `String`; the fixtures include hits, misses, nested arrays and objects, removal and absent-key behavior.

The [error probes](../benchmarks/typed_errors.rs) compare 95 results from 23 `serde_json` functions and 50 from 16 `image` functions. The JSON cases cover four error categories, positions and map key serialization. Image cases cover dimension limits, arithmetic overflow, format and color errors, metadata buffers and decoder layouts. Private methods use the pinned source bodies with minimal receivers containing the fields they access. The driver represents standard paths as encoded bytes and keeps Path and PathBuf distinct. External I/O errors and boxed dynamic errors in data fields can use caller-provided opaque handles. Blood can preserve those handles and match the surrounding variants. Inspecting or releasing the underlying resources requires host support.

Plain `Display` formatting uses the stored message of `std::io::Error` and reads the text of either `Cow<str>` variant. The [formatting test](../tests/test_fmt_io_text.py) compares a generic function, its specialization and its caller with Rust. It also checks argument evaluation order when a format string uses the second argument twice.

`std::io::Error` keeps its kind and `Display` text, so construction from text or an `ErrorKind`, `kind()`, `to_string()`, `map_err`, `err()` and `?` with a local `From` impl translate. The driver also accepts plain local error records when rendering the message has no other observable effect. It rejects custom destructors and effectful formatting. Arbitrary payloads, `Debug` output and OS error codes stay TODO. `from_str_radix` returns the same values as Rust and stops on a radix outside 2 to 36. Its error value cannot be read.

The [value probes](../benchmarks/typed_values.rs) compare 136 results from 45 `serde_json` functions. They cover scalar accessors, conversions and serialization, empty sequences and objects, serialized variants, and map insertion, size, clearing and key order. Maps are stored as key-value vectors.

The [math probes](../benchmarks/typed_libm.rs) compare 62 public `libm` functions, their `Libm` wrappers and the private scaling, Bessel, normalization and cube root helpers bit for bit. Inputs cover signed zeros, subnormals, infinities, NaN, values around common multiples of pi, overflow limits and random mantissas.

The [kernel probes](../benchmarks/typed_kernels.rs) run 2,425 assertions on 30 functions. For `libm` they compare `lgamma` and the Bessel asymptotic helpers by their bits, covering signed zeros, subnormals, infinities and NaN. They also check JSON number equality, image form ordering, projection products Stein's greatest common divisor, widening products and optional algorithm results. Six more `libm` functions implement `abs` on unsigned integers as a panic in Rust and stop with an assertion in Blood, so they are not counted as comparisons.

The [float probes](../benchmarks/typed_floats.rs) run 694 assertions on 56 functions in four libraries, comparing floats by their bits. They cover pixel rounding at integer limits, NaN and infinities, plus color conversions, interest formulas, loss functions and Simpson integration with a callback. Two private centroid helpers are exercised through their caller.

`f32::powf` can differ from Rust in the last bit: 5 of 1,041 separate samples did. Rust does not guarantee a bit-exact result for it.

The [trait probes](../benchmarks/typed_traits.rs) run the same visitor in Rust and Blood on 65 `serde_json` functions. They compare 630 results: the callback selected, the exact value received and errors returned by the visitor. Three more checks copy a color space between `image` buffers whose pixel type implements the generated trait.

The [move probes](../benchmarks/affine_oracle.rs) cover 28 `itertools` functions and six `serde_json` reader and writer methods. They run the pinned Rust code, then check the matching Blood bodies against fixed expected values. Closures are replaced by an empty value in Blood, so these probes check how the constructors move their inputs, not iteration.

The [hash probes](../benchmarks/std_cmp/hash_probe.rs) copy the 19 TheAlgorithms/Rust functions that use `HashMap` or `HashSet` and compare 520 results. Keys are limited to scalars, text and tuples of them. Struct keys and anything that exposes iteration order stay TODOs.

Mutable methods run through `Box` and `Option<Box>` by moving the content out and restoring it on every structured exit. Direct field writes through a box, returned borrows and arguments that read the same box stay TODOs.

`f32` and `f64` trigonometric, hyperbolic, exponential and logarithm methods call the platform libm through a `BaFfi` extern service, as Rust std does. The same service provides `hypotf` and `hypot`. Tests compare results bit for bit on the same system. The sign of a NaN produced by combining several NaNs can differ. `total_cmp` orders the raw bit patterns, including signed zeros and NaN payloads. For `log` with an explicit base, the driver checks that the selected Rust implementation divides the natural log of the receiver by the natural log of the base. `exp_m1`, `ln_1p` and `acosh` stay TODOs.

Cloning a struct or enum with a derived `Clone` copies its fields. A type whose tree contains a handwritten `Clone` stays a TODO unless that implementation is translated and called directly. An or-pattern that binds a non-`Copy` plain-data value is a TODO.

`str::to_uppercase` and `str::to_lowercase` use Unicode tables generated from the pinned toolchain, including multi-character mappings and the final sigma. Local `char::to_uppercase` and `char::to_lowercase` iterators support successive `next()` calls.

Chains of `step_by`, `skip`, `take`, `rev`, `enumerate` and `zip` over slices, ranges, `chunks`, `chunks_exact` and `windows` loop by index without an intermediate list. `as_chunks` reads each chunk from the source bytes. `to_vec`, `first` and `last` on its result, and iterators passed to another function, still build a list. `str::split` returns views, or copies the text first when a `&str` variable can be reassigned during the loop.

Named functions and closures that only read their captures can be passed as values. Closures that change a capture, use `?` or destructure a parameter stay TODOs. Generic functions declare only the trait bounds their body uses, so some calls take fewer type arguments than before.

Generic iterator functions take the item type as a type argument, functions can return mutable slice views, and every `Result` that does not leave the function is an ordinary `std.Result` value. `Cow<str>` and `Cow<[u8]>` keep their `Borrowed` or `Owned` variant; `to_mut` stays a TODO. Local aliases of mutable references can still produce TODOs.

Plain function pointers can be passed, stored and called. A call whose arguments change a variable read by an earlier argument, a pointer that takes shared mutable state such as `Cell`, and a handwritten ordering used as a callback stay TODOs. A local struct that only wraps `&mut T` lowers to `T` while it is used in place. Returning it, storing it in a collection or rebinding it stays a TODO. `HashMap` iteration is limited to results that do not depend on order. The [function pointer oracle](../benchmarks/fn_pointer_oracle.rs) checks 13 bodies of TheAlgorithms/Rust. The [radix and map oracle](../benchmarks/radix_maps_oracle.rs) and the typed tests cover the other 15 added with them.

The derived equality tests compare 54 results from the private tic-tac-toe win check on 18 boards for both players and the blank marker. The driver uses rustc structural equality for fieldless enums and preserves custom equality as a TODO.

The ordering tests compare 486 results across 29 functions. They cover search indices and mutated bounds, dynamic programming tables, reversed priority comparisons, image geometry and storage, and every pair of log levels and filters in both directions. The four image layout and view methods are checked after shrinking two RGB buffers. Each changed layout counts as one result.

The tests for literal panic guards and owned copies compare 295 results across 14 functions. They include segment intersections, rectangle dimensions, LZ77 search buffers, integer arithmetic, a matrix, mixed-case Unicode text and leaky ReLU outputs. Nine separate invalid inputs triggered Rust panics and Blood assertions. Those failures are excluded from the result count.

The `itoa` fixture compares the returned text and every buffer byte with Rust for signed and unsigned integers from 8 to 128 bits, `isize` and `usize`. It also checks digit offsets for fixed-width unsigned types. The generated conversion checks bounds, initialization and UTF-8 validity before returning the text. It calls the generic `enc_16lsd` directly and exercises both specializations.

For `itoa::Buffer::format`, rustc verifies that every implementation of the private trait uses a fixed array of `MaybeUninit<u8>` that fits the source storage and has byte alignment. The translator accepts a single mutable reborrow from a stable field. Generic calls copy the required prefix into an array and write it back on return. Specialized calls pass a mutable view of the prefix. This models byte contents. Raw pointer identity and writeback during panic unwinding are outside the verified scope.

The main fixture calls the generic body 50 times across ten Rust integer types and checks the returned string and all 40 buffer slots after each call. A [separate fixture](../tests/test_uninit_utf8_slice.py) adds Rust callers for all twelve types in a temporary copy of the crate. It calls the generated wrappers and specializations directly and repeats the generic calls where dispatch is available. Blood represents both `i128` and `u128` as two `u64` words, so those two types require distinct specializations.

For direct calls that pass a mutable slice through `TryInto::try_into().unwrap()`, the driver checks the trait identity and both reference types. A private variant accepts the slice after checking its bounds and exact length. The original function keeps its fixed-array parameter. For arrays of up to 64 non-borrowed Copy elements, the private variant can copy the previous contents and write replacements into the original buffer. The tests cover generic reads and writes, reborrowing through an empty block, `mem::replace` and `mem::swap` with one or two views. The [array tests](../tests/test_mut_array_try_into.py) call the generic bodies and concrete specializations, check that an index runs once, and verify that writes before an early error reach the caller.

For scalar outputs in `ryu`, the driver checks that each raw output pointer is written once with `ptr::write` and that every direct call uses distinct local `MaybeUninit` values. Blood represents each scalar destination as an `Option` and traps on premature reads. The [differential tests](../tests/test_unsafe_outparams.py) compare both writes and the return value with Rust. They also compare the decimal mantissa and exponent from `d2d` for 32 inputs and two mantissas at each of the 2,047 finite exponents. Set `BLOOD_ANYTHING_RYU` to the pinned Cargo manifest to run them.

The `ryu` byte writers receive a mutable view of `Option<u8>` slots and a signed cursor passed by value. The [writer tests](../tests/test_raw_byte_trait_buffers.py) cover overlapping copies, including uninitialized slots. Out-of-range copies, premature reads and invalid UTF-8 trap. The [formatting tests](../tests/test_ryu_specializations.py) call the generic bodies, specializations and nested callers. Direct calls to both generic formatters compare 9,208 strings with Rust across two mantissas per finite exponent of `f32` and `f64`. The [main fixture](../benchmarks/typed_generics.rs) checks all 24 buffer slots after reuse and guard bytes around raw output.

The `log` tests construct and reuse record builders, then read earlier records after subsequent changes. The tests call the generic `<&T as Log>::log` directly with two loggers that check different fields. A trait operation with a shared input excludes implementations that require writeback through that input. Cloning a partial view requires checking the derived clone of each field, including fields omitted from the view. The tests call the generic `log` and `log_impl` directly and compare Unicode literals, file, line and argument evaluation order with Rust. [Caller tests](../tests/test_caller_location.py) compare file, line and column through direct, generic, macro and method calls. Indirect caller locations and custom formatters with observable writes remain TODOs.

The [logger fixture](../tests/test_static_handles.py) supplies a shared slot and dispatches host loggers by token. It checks fallback, registration, repeated registration and a simulated interleaving during publication. Both racy setters require `std.Unsafe`. Each [atomic static](../tests/test_typed_atomic_statics.py) gets a separate service initialized from Rust, with explicit memory ordering. The host must share one instance per static across callers. Two derived `Debug` methods for `Record` and `RecordBuilder` remain TODOs outside the table.

The repeated array tests compare five complete histogram lookup tables, both hexadecimal decoding tables, a zeroed block and three nested boolean arrays together with their flattened results. For each of `itoa` and `ryu`, three checks compare the capacity returned by `new`, `default` and `clone` with the Rust buffer size. Blood also checks that each slot starts empty. Rust leaves these bytes uninitialized.

For each of 12 `DynamicImage` variants, six comparisons cover conversion from an owned pixel buffer, color type, alpha, width, height and dimensions. The conversion checks the variant and every channel. For `libm`, 48 comparisons cover float bit conversions, including signed zeros and NaN payloads. Ten inputs exercise the private gamma helper `s` on both sides of its branch.

For `itertools`, 25 pairs of size hints exercise ten functions, including four merge implementations. The 250 results cover missing upper bounds, zero and integer overflow. Five layouts in `image` exercise eight indexing and buffer-size methods on both `SampleLayout` and `FlatSamples` for 150 comparisons. Six Sudoku comparisons cover the public solver and the private recursive search on complete, partial and unsolvable boards. Each search checks the final board and success flag together.

The associated-output projection cases compare three matrix element reads, the grouping key state after five calls at three sizes, six merge-side constructor functions, the identity duplicate-key container, three direct and three blended canvas pixel reads, and two `SubImage` dereference snapshots. The JSON forwarding methods exercise owned and borrowed `Number` deserializers through the same visitor.

The driver represents `PhantomData` as unit and retains type arguments on the enclosing struct. Tests compare 40 Haar feature geometry results across all five feature shapes in `imageproc` and one marker clone in `itertools`. In `image`, two RGB layouts exercise 15 methods for 30 comparisons of dimensions, strides, color updates and sample data. These probes use fixed arrays in Blood for the six bytes read from Rust slices. They check values and do not exercise writes through a borrowed pixel buffer.

Local closure probes check 32 tuple updates in TheAlgorithms/Rust and 80 results from the two `roundeven` entry points and their wrappers in `libm`. The floating-point comparisons include signed zeros, halfway cases, subnormals, infinities and NaNs. On macOS arm64, the public `rint` functions select the `frintn` instruction, which lowers to `round_ties_even`.

Eight Fibonacci functions account for 1,491 calls. The tests check both words of every 128-bit value, including both members of the pair returned by the recursive logarithmic helper. Three functions run through index 186 and five through 185. A separate call to `memoized_fibonacci(187)` traps on overflow. The mapped character collector in `gronsfeld::process` runs in both directions on six strings, comparing each result byte for byte.

The text and collection tests compare 156 letter shifts, six Morse fragments, four XOR vectors and one complete character table. Two depreciation functions each receive six inputs, checking error variants and every returned float by its bits. The disjoint set constructors in TheAlgorithms/Rust and `imageproc` each receive four sizes, including zero. Each returned collection counts once. Together these nine functions account for 187 comparisons.

The immutable borrow tests compare 40 `regex::Match` coordinates and UTF-8 slices, 26 pixel channel and index reads in `image`, 43 bytes produced by the public XOR helper and nine Rabin–Karp rolling-hash results. The regex cases use byte coordinates measured by the original string and bytes regex engines.

The mutable slice accessor tests compare three complete `pad101` bit vectors and four Huffman encodings built bit by bit. They cover direct writes through `first_mut` and `last_mut`, indexed `get_mut` writes and a local mutable alias whose index is snapshotted when the borrow is created. The owned mutable accumulator tests compare six naive Levenshtein distances, five rod-cutting profits, three complete knapsack matrices, three public knapsack solutions, four parabolic interpolation results and four interpolated Yin frequencies. They cover mutation of owned vector accumulators inside folds and static `Ord::min`/`max` calls on primitive integers. The `Option::as_mut` writeback tests compare five direct reservations, four releases and four buffer reservations in `image::Limits`, including exact-success, exhausted, saturated and dimension-error cases; every case also compares the allocation left in the original receiver. The [vector tests](../benchmarks/typed_vectors.rs) compare two lists of units, two empty Huffman encodings, four ancestor tables, four Pascal triangles and four harmonic sums. The `for_each` tests compare seven sets of Knuth–Morris–Pratt and Rabin–Karp pattern offsets and four matrix updates, including a zero pivot. Each complete result counts once.

The Hamiltonian cycle tests compare eight public results, nine edge checks and five recursive searches with their final paths and visited flags. They include invalid inputs, missing cycles and backtracking. Seven inputs each exercise the Knuth–Morris–Pratt prefix table and the full search. Five arrays each exercise maximum subarray and bingo sort extrema. The copy tests compare three suffix nodes, five LZ77 match lengths and four deflated matrices, including the original matrix after each call.

The driver uses `std.text.chars` for Unicode scalars and derives ASCII predicate ranges from Rust. It collects primitive scalars into vectors. Nested vector collection and capacity requests for directly recursive generic elements receive TODOs. Blood 0.0.19 accepts the recursive tree constructors during checking but fails to link them at runtime.

Eight arrays exercise 19 sorting and search functions from TheAlgorithms/Rust. The 240 comparisons include duplicates, equal keys, reversed inputs and both signed 32-bit limits. Each mutation counts as one result, including the pivot index for partitions. The driver maps `T: Ord` to `T: Copy + Ord + Eq` and accepts comparisons on matching operands. Calls with custom ordering such as `Reverse<i32>` receive a TODO.

The reverse range tests compare eight heap sorts, eight bead sorts, eight shuffles and four Gaussian elimination steps. Each shuffle includes the next pseudorandom value. Each matrix comparison checks all entries by their floating-point bits. The position search checks the 36 characters of the alphabet used by `HillCipher` and four absent characters.

The `step_by` tests compare 256 primality checks, 12 lists of primes and 10 sieve updates, including both mutated collections. Odd-even sort, Shell sort and its inner insertion pass each run on eight arrays. Together these six functions account for 302 comparisons.

Seven move-to-front encodings check the byte sequence after repeated removals and insertions, including text outside the initial character table. Nine upper bounds exercise amicable number searches and compare the complete list of pairs or its absence.

Partial slices account for 14 recursive GCD and LCM results, 11 totient vectors and 18 recursive introsort runs at three depth limits. The `nth` tests check 39 alphabet lookups, seven run-length encodings and five LZ77 outputs. Each collection or mutated array counts once.

The integer `clamp` tests check eight complete cocktail shaker sort outputs and 35 clipped overlays in `image`, including offsets at both signed 64-bit limits. Each overlay result includes six coordinates and dimensions.

The optimized Levenshtein distance test compares all 64 pairs of eight strings, including empty strings, multibyte characters and a combining mark. For `libm`, 972 comparisons exercise `fdim`, `fmin`, `fmax` and their wrappers on both float widths. Each test compares the result bits for all 81 pairs, including both zeros, infinities and NaN.

The `fmod` tests compare 324 results across both widths and their wrappers. The `scalbn` and `ldexp` tests check another 720 result bit patterns on ten inputs per width at nine exponents from −2000 to 2000.

Another 1,296 comparisons cover the four `fminimum` and `fmaximum` variants and their wrappers on the same pairs. The sign and absolute value tests compare 80 results, including negative NaNs. The two private `erfc1` helpers match 52 public `erfc` results on the interval where Rust forwards the input directly.

The rounding tests compare 320 results from `ceil`, `floor`, `trunc`, `round` and their wrappers, including values on both sides of 0.5. Another 480 compare `copysign` with signed zeros and signed NaNs as sign sources. The private gamma helpers contribute 192 comparisons, and the status methods and `FpResult::ok` contribute 32. The tests also compare 120 pairs of rounded values and inexact flags on six specialized helpers. These extra pairs are excluded from the original-body totals.

For signed and unsigned 128-bit integers, 672 comparisons exercise zero checks, wrapping negation, three binary wrapping operations and two operations that return overflow flags. The tests check both the value and the flag as one result. Seven positive inputs exercise the private `u128_ilog2` helper.

Another 587 comparisons exercise 14 methods on wide integers. The tests compare high words, widening into the upper half, leading zeros and integer logarithms. They also cover shifts and rotations on eight bit patterns with eleven counts each, including 63, 64, 65, 127, 128 and `u32::MAX`.

The 128-bit tests compare 404 results on 102 more methods in `libm`. They cover 44 checked and 44 lossy conversions, eight sign and low-word methods, four widening methods and two boolean conversions. Each returned pair counts as one result. The Rust reference splits the expected value at bit 64, including for negative inputs and values above `i128::MAX`.

Primitive conversions exercise 17 color sample conversions, eight icon dimensions, six HDR pixels, five rectangle bounds, five TIFF buffer sizes and six packed scanlines. Each HDR comparison checks all three channels by their bits. Seven palindrome inputs compare complete prefix tables. Twelve inputs each exercise `libm::log2` and its wrapper, including both signed zeros and the smallest positive subnormal.

The shared text tests compare all seven weekday names and seven hexadecimal inputs, including invalid digits. They check eight PNM tuple names in `image`. In `log` they compare three complete default metadata values and five calls each to the level getter, target getter and null logger.

The string mutation tests compare eight move-to-front decodings and eight Base64 encodings, including one input containing every byte. Ten numbers each exercise Base85 digit generation and hexadecimal conversion. Six padding cases check insertion at the start of a string, including a two-byte character. Each complete string counts as one comparison.

The `imageproc` probe checks `min_shift` on all 256 bytes. For TheAlgorithms/Rust, `find_previous_power_of_two`, `is_power_of_two` and `index_of_rightmost_set_bit` each receive 12 inputs. Another five exercise `find_unique_number`. These tests check both successful results and the exact error strings. The bitwise trailing-zero helper receives 66 inputs. Four `maximal_square` calls compare the return value and every updated cell as one result per matrix. The string probes check both fields of one empty suffix tree node and 16 initial Z-array values.

The `regex` probe compiles the original private `find_byte` module with `perf-literal` enabled. It checks all 256 needles on four inputs, including repeated bytes, UTF-8 text and an empty slice. These 1,024 comparisons cover the first matching byte offset or absence. Six more cases compare the error descriptions for syntax errors and compiled size limits. The compiled regex engine remains unsupported.

The private `libm` decimal and hexadecimal digit decoders and the `serde_json` hexadecimal decoder cover all 256 byte inputs each. The 64 floating-point tuple comparisons cover `frexp`, `remainder` and their `Libm` wrappers at both widths. Each of the eight functions runs on eight inputs, including signed zeros and the smallest positive subnormal. Each returned tuple counts once.

The unit conversion tests compare 32 energy and volume conversions bit for bit. Four rectangular and square matrices exercise `snail`, counting each full spiral as one result. A separate 4×1 case underflows in both debug Rust and Blood and is excluded from the count. The `image` tests compare five color properties on 12 variants and all eight EXIF orientations.

The iterator cases cover 17 inputs each for `mae_loss`, `mse_loss`, `classify`, `payback`, Lagrange interpolation and counting sort. A sorted array counts as one result. Four forest configurations exercise `imageproc`’s `num_trees`. The `log` tests compare both maximum levels, 60 cross-type equality results, 22 severity changes, five conversions to filters and six conversions to optional levels. They also compare all 11 string representations and parse 24 inputs each as a level and a filter, including case variations, invalid names and Unicode. The driver reads discriminants from rustc, including explicit values and signed representations. The `serde_json` tests compare 50 results from eight `Number` methods, including the signed integer boundary, negative zero, infinities and NaN.

The `libm` probe enables `unstable-public-internals` on the Rust reference to call the integer trait implementations directly. It checks 17 methods for each of ten integer types on four cases each, including signed and unsigned limits, overflow flags, checked operations and masked shifts. It also covers 42 methods for splitting and widening integers and six bit conversions and casts on floats. For 100 integer `CastInto::cast` methods it compares the two smallest and two largest inputs shared by the source and destination ranges. The driver evaluates `TryFrom` integer predicates before narrowing. For `debug_assert!` with one formatted integer local it preserves the failure condition and omits the panic text. This benchmark runs separately from the standalone CLI verifier.

~~~sh
set -e
probe=$(mktemp -d)
sh benchmarks/typed_helpers.sh ../clones "$probe"
cat > "$probe/Cargo.toml" <<EOF
[package]
name = "ba-generics"
version = "0.1.0"
edition = "2024"
[dependencies]
itoa = { path = "$PWD/../clones/itoa" }
ryu = { path = "$PWD/../clones/ryu" }
itertools = { path = "$PWD/../clones/itertools" }
imageproc = { path = "$PWD/../clones/imageproc" }
image = { path = "$PWD/../clones/image", default-features = false, features = ["ff", "hdr", "png", "pnm", "tga", "webp"] }
the_algorithms_rust = { path = "$PWD/../clones/Rust" }
libm = { path = "$PWD/../clones/libm/libm", features = ["unstable-public-internals"] }
log = { path = "$PWD/../clones/log" }
serde_json = { path = "$PWD/../clones/json" }
serde_core = "1.0.220"
regex = { path = "$PWD/../clones/regex" }
num = "0.4"
memchr = "=2.8.4"
zune-core = "=0.5.6"
byteorder-lite = "0.1.0"
either = "1"
gif = "0.14"
num-bigint = "0.4"
pic-scale-safe = "0.1.5"
moxcms = "0.8"
ravif = { version = "0.13", default-features = false }
jpeg-encoder = "0.7"
[features]
default = ["perf-literal"]
perf-literal = []
EOF
for name in itertools imageproc image regex Rust libm log json itoa ryu; do
    cargo +nightly-2026-10-01 run --quiet --manifest-path "$probe/Cargo.toml" -- "$name" > "port-$name/generic_test.blood"
    (cd "port-$name" && blood test --engine native --db "$probe/$name.db")
done
~~~

The [direct oracle](../benchmarks/direct_observations.rs) uses the same manifest. It provides 89 comparisons across 13 bodies, including the generic `ceil`, its `f32` specialization and the `ceilf` caller. Each report records which tests entered each probed function and which compared its result with Rust.

~~~sh
mkdir -p "$probe/src/bin"
cp benchmarks/direct_observations.rs "$probe/src/bin/"
cargo +nightly-2026-10-01 build --manifest-path "$probe/Cargo.toml" --bin direct_observations
for name in itertools imageproc image regex Rust libm log json itoa ryu; do
    BA_CRATE="$name" python3 skills/blood-anything/scripts/ba.py body-coverage "port-$name" \
        --rust-tests "$probe/target/debug/direct_observations" > "$probe/$name.json"
done
~~~

The [decimal test generator](../benchmarks/typed_decimal.rs) uses the original Rust helpers extracted from the pinned sources so it can call private functions. The Blood tests call the corresponding implementations in the generated packages. One test compares both components of the `divmod100` return value for each of 10,000 valid inputs. Six tests compare 14,886 results from `ryu` covering every allowed exponent of five logarithm helpers and 27 digit-count cases. Eight more tests compare both power-of-five multipliers over all 342 inverse and 326 direct table entries with four input and shift pairs per row, adding 2,672 comparisons. One test checks `is_nonfinite` on 32 inputs and `format_nonfinite` on the 16 infinities and NaNs across `f32` and `f64`. Four tests compare the mantissa and exponent returned by `f2d` on 1,019 nonzero inputs spanning every finite binary32 exponent and four significand patterns. The high-product tests compare both words of `itoa::mulhi` on 100 pairs and check `ryu::mul_shift_64` on all 668 table rows at shifts 64, 127, 128 and 191. Another 19 inputs to `itoa::div_rem_1e16` compare the quotient and remainder together at decimal and binary boundaries. Together with six buffer checks, these two packages account for 31,422 of the 89,482 comparisons.

~~~sh
set -e
probe=$(mktemp -d)
cp benchmarks/typed_decimal.rs "$probe/decimal.rs"
sed -n '/^fn divmod100(/,/^}/p' ../clones/itoa/src/lib.rs >> "$probe/decimal.rs"
sed -n '/^pub(crate) fn mulhi(/,/^}/p' ../clones/itoa/src/u128_ext.rs >> "$probe/decimal.rs"
echo 'mod u128_ext { pub(crate) use super::mulhi; }' >> "$probe/decimal.rs"
sed -n '/^fn div_rem_1e16(/,/^}/p' ../clones/itoa/src/lib.rs >> "$probe/decimal.rs"
ryu=../clones/ryu/src
sed -n '/^pub fn mul_shift_64(/,/^}/p' "$ryu/d2s_intrinsics.rs" >> "$probe/decimal.rs"
cp "$ryu/common.rs" "$ryu/f2s.rs" "$ryu/f2s_intrinsics.rs" "$probe/"
echo 'mod common; mod f2s; mod f2s_intrinsics; mod d2s {' >> "$probe/decimal.rs"
sed -n '/^pub const DOUBLE_POW5.*BITCOUNT:/p' "$ryu/d2s.rs" >> "$probe/decimal.rs"
cat ../clones/ryu/src/d2s_full_table.rs >> "$probe/decimal.rs"
echo '}' >> "$probe/decimal.rs"
sed -n '/^const .*: &str = /p; /^pub trait Sealed:/,$p' ../clones/ryu/src/buffer/mod.rs |
    sed '/^    unsafe fn write_to_ryu_buffer.*;/d; /^    #\[inline\]$/d; /^    unsafe fn write_to_ryu_buffer/,/^    }/d' >> "$probe/decimal.rs"
rustc +nightly-2026-10-01 --edition=2024 "$probe/decimal.rs" -o "$probe/decimal"
for name in itoa ryu; do
    "$probe/decimal" "$name" > "port-$name/decimal_test.blood"
    (cd "port-$name" && blood test)
done
~~~

The [BMP test generator](../benchmarks/typed_bmp.rs) compares the complete result of the private `image` constructor `Bitfield::from_len_shift` for all 261 valid input pairs. The nine tests check the length, shift and both coefficients read from the tuple table.

~~~sh
set -e
probe=$(mktemp -d)
cp benchmarks/typed_bmp.rs "$probe/bmp.rs"
sed -n '/^struct Bitfield {/,/^    fn from_mask(/{ /^    fn from_mask(/!p; }' ../clones/image/src/codecs/bmp/decoder.rs >> "$probe/bmp.rs"
echo '}' >> "$probe/bmp.rs"
rustc +nightly-2026-10-01 --edition=2021 "$probe/bmp.rs" -o "$probe/bmp"
"$probe/bmp" > port-image/bmp_test.blood
(cd port-image && blood test)
~~~

### Floating-point helpers

Of 42 `libm` bodies blocked directly by `from_bits`, ten now translate. Of the remaining 32, 16 encounter unsafe blocks. To reproduce the 256 bitwise comparisons, expose the four private helpers from the pinned revision as standalone exports.

~~~sh
math=../clones/libm/libm/src/math
sed -n '/^fn with_set_high_word(/,/^}/p; /^fn with_set_low_word(/,/^}/p; /^fn combine_words(/,/^}/p' "$math/mod.rs" | sed 's/^fn /pub fn /' > words.rs
sed -n '/^fn zero_low_word(/,/^}/p' "$math/k_tan.rs" | sed 's/^fn /pub fn /' >> words.rs
python3 skills/blood-anything/scripts/ba.py translate words.rs port-words --rustc --verify --edges --count 64
~~~

Calls into dependencies can translate even though the driver never sees their Rust source. When the callee is safe, loop-free and has no visible effects, the driver reads its MIR and inlines it. Arithmetic that can panic, 128-bit values, destructors and unsafe callees keep the call a TODO. The [dependency tests](../tests/test_dependency_bodies.py) compare enum discriminants, integer casts, nested conditions and `Result` values with Rust. A mutable borrow stored in a tuple, array or `Vec` is a TODO, because Blood would copy the value and lose later writes.

A function that returns `&mut` to a field or to the owner itself can return a one-element vector that the caller writes back. For an indexed element of a vector tied to one input, the caller can instead mutate a one-element slice directly. This also supports lookups that choose between two vectors on the same owner. Overlapping borrows, computed owners and loans that escape stay TODOs. The [loan probe](../benchmarks/std_cmp/loan_probe.rs) compares these bodies with Rust.

`VecDeque` and `LinkedList` become `Vec`, so operations at the front take linear time. Methods whose `Vec` version behaves differently, such as `remove`, stay TODOs. The inline `sort_by` implementation uses stable merge sort and accepts only comparators without mutable or interior-mutable captures. Generic iterator sorts with stateful callbacks use the caller-supplied slice routines described above.

A generic function that needs `Clone` can be called with primitive types. For structs and enums the call stays a TODO, because the generated `Clone` witness could skip a handwritten implementation.

Shared borrows of acyclic, immutable data can be returned or stored as copies. The [borrow snapshot probe](../benchmarks/std_cmp/borrow_snapshots_probe.rs) copies 22 function bodies from TheAlgorithms/Rust, `itertools`, `image` and `serde_json` and compares them with Rust. Recursive shared graphs stay TODOs. Tuple iterators are checked in the [iterator tests](../benchmarks/iterator_tests.append.blood), and in-place image operations in the [image tests](../benchmarks/tuple_image_tests.append.blood). The [witness tests](../benchmarks/typed_witness.rs) run both `serde_json` map visitors, including an error at every step, and the two `regex` replacement checks. A Blood trait implementation resolves an associated type declared by a supertrait. Calls that need a standard trait implementation for a nonlocal type, such as `AsRef` for `Vec<u8>`, stay TODOs.
