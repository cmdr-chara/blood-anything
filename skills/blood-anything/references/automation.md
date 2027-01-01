# Automatic translation and live HTTP

Run from the repository root with Python 3.10+, rustc, a working Blood toolchain and a native linker. Use a fresh destination.

~~~sh
BA=skills/blood-anything/scripts/ba.py
python3 "$BA" translate examples/translate/math.rs math-port --verify --count 32 --seed 42
python3 examples/translate/live.py
~~~

## Typed Rust translation

On Linux x86-64 with Blood 0.0.30, the experimental `translate --rustc` driver generated 6,538 of 6,692 active function bodies (97.70%) across ten Rust libraries. With [`--mir-fallback`](#mir-fallback) it generated all 6,692 bodies. All 154 MIR entries ran without a caller-supplied host under the documented conditions. Of these, 150 require specific layouts or arguments. All ten packages passed `blood check`. The main fixtures passed 2,603 native tests. Another 67 tests exercise the MIR output. See the [per-library inventory](../../../docs/status.md#typed-library-inventory).

The `tokens` estimate sums Rust input tokens and Blood output tokens for translated functions. It counts shared Rust source locations once and excludes TODOs, generated helpers, extra specializations and retries. It uses a local heuristic. Actual model tokenization varies.

When reporting a port, give the generated and blocked counts out of `translated + blocked`. Report type-check results separately. Name the exports compared at runtime and the sample count, or state that no comparisons ran. Use the current input's report for these numbers.

Use trusted inputs. Cargo resolves dependencies, writes build artifacts and can execute build scripts and procedural macros. The driver uses private compiler APIs pinned by `rustc/rust-toolchain.toml`. Its first build needs Cargo access to the locked dependencies.

~~~sh
rustup toolchain install nightly-2026-10-01 --profile minimal --component rustc-dev,llvm-tools-preview,rustfmt
BA=skills/blood-anything/scripts/ba.py
python3 "$BA" translate examples/translate/typed.rs typed-port --rustc --verify
python3 "$BA" translate ../my-library/Cargo.toml library-port --rustc
(cd library-port && blood check)
python3 "$BA" translate ../my-workspace/Cargo.toml linked-port --rustc --workspace
~~~

Use `--workspace` with a trusted Cargo manifest to analyze default-feature library and binary targets in dependency order. Each target gets a namespace and each Rust module gets a file under the target directory. Declarations and helpers live in the target's root module. The report lists qualified names, calls, files, counts by target, skipped packages and feature-disabled targets. Build scripts and procedural macros run as Cargo inputs. Duplicate target namespaces or multiple build configurations of one library stop translation.

Workspace translation requires Blood 0.0.30. The driver links supported sibling calls and types by compiler identity, including renamed dependencies. Calls needing crate-local witnesses, services or loan projections still use the existing fallback. Rust analysis marks unsupported functions and dependent callers before rendering. The translator runs `blood check` on the linked package. Any diagnostic stops publication and reports the error. Use `blood test` with a separate Rust oracle to compare behavior.

Pass a Rust crate root (`--edition 2018`, `2021` or the default `2024`) or a package manifest with a library target. Cargo selects the package's edition and default features. The driver analyzes one target after expansion and type checking. It follows module imports and resolves local trait implementations. Generated names flatten Rust modules and distinguish collisions. The input must compile with the pinned nightly.

Inspect `translation.json` alongside `port.blood`. Each function records its Rust path, location, generated name, calls, zero-based mutable parameter indices, required services, failures and any blocking reason. The source hash covers the input file, which for Cargo is the manifest. A blocked function produces a TODO comment and blocks its callers. Type diagnostics appear separately in the report. Check `needs_port` even after a successful command.

The driver lowers local structs and enums, generic functions and local data types with Copy parameters, non-escaping borrows, primitive Cell updates, Option, direct Result calls, matching and compatible `?` propagation. Errors use nominal wrappers with a `value` field. It propagates `mut`, `fails` and service requirements such as `std.sys.Env` through calls. Dispatch on `dyn Trait` uses a closed enum of concrete local implementors. Local shared trait object aliases support concrete `Copy` values. Coercing `&&T` requires a dispatch variant for `&T`. The driver emits a TODO when that variant is missing. When a caller inspects a dynamic method’s `Result`, failures inside its arguments still propagate. Iteration covers ranges, slices, arrays and vectors with selected adapters and reductions including `filter`, `map`, `enumerate`, `sum`, `fold`, `any`, `all` and `for_each`. Direct collections support `zip` up to the shorter length. Tuple patterns support nested scalar elements, options, arrays, wildcards and rest patterns. Mutable iterators in `zip` and tuples containing `Cell` require manual work.

The driver maps Rust `char` to `u32`, iterates Unicode scalars with `std.text.chars` and checks ASCII predicates before any narrowing cast. It supports `collect` into `String` for iterators of `char` and into vectors of primitive scalars and recognizes the standard `vec![a, b, …]` expansion. Fieldless local enum casts use the discriminants computed by rustc, including explicit values and gaps.

The driver inlines calls to immutable local closures without captures when their arguments are primitive scalars. It evaluates arguments once, left to right. Conditions built from boolean literals and short-circuit operations can discard unreachable target-specific code after macro expansion. Passing the closure on as a value produces a TODO.

The driver lowers `Option::map`, `and_then` and `is_some_and` with inline closures on supported, unborrowed scalar data. It evaluates the receiver once and runs the closure body only on `Some`. It evaluates the fallback of `Option::or` even when the receiver contains a value. Tuple matches can destructure nested options.

For `Option::unwrap` on supported `Copy` payloads, the driver matches the receiver once and traps on `None`, omitting the Rust panic text. It accepts direct `map(Option::unwrap)` callbacks. `skip`, `take` and `nth` evaluate their counts once after constructing the source. `take` counts items at its position in the pipeline and stops upstream callbacks even when a later filter rejects the last item. The `nth` loop executes upstream adapters on skipped items and breaks at the selected item. Slice `to_vec` copies primitive elements from slices, arrays and vectors. It also accepts shared slices with a generic `Copy` element.

Inline slice bounds support `start..end`, `..end` and `start..` on arrays, slices and vectors. Passing a mutable subslice to another function updates the original storage. Direct assignments and mutable iteration through partial slices produce TODOs. Custom dereference and clone behavior require manual work.

`position` stops at the first matching item. `rposition` scans direct immutable collections from the end. Integer `for` loops over direct `.rev()` ranges evaluate bounds in written order, including inclusive ranges. The driver copies strings indexed from literal `const` and immutable `static` tables and supports `str::eq_ignore_ascii_case`.

`step_by` evaluates its stride once and traps on zero, including empty sources. Direct `for` loops over unsigned ranges through 64 bits jump by the stride after checking the remaining distance. Other supported pipelines count down skipped items so earlier adapters retain their effects.

`Vec::remove` and `Vec::insert` support direct receivers with scalar data, including tuples. Arguments evaluate in Rust order before the edit. An invalid index triggers an assertion in Blood.

The driver copies immutable `&str` content into owned Blood strings for local bindings, direct returns and named fields of supported non-Copy structs. It evaluates each getter once. Mutable string references that escape, custom dereference coercions and Copy structs containing references require manual work.

Direct `String` receivers support `push`, `push_str`, `insert` and `insert_str`. Insertion rebuilds the string from two UTF-8 slices, so indices inside a scalar or past the end trap. The driver also supports `str::repeat`, character constants and nonempty byte string constants typed as `&[u8; N]`.

Matches and simple `if let` expressions support alternative patterns, including shared bindings across local tuple variants. Top-level integer and character ranges with literal bounds in a `match` use guards and require an unconditional fallback. Tuple bindings in parameters and local declarations support nested scalar data, shared references to that data and wildcards. Mutable aliases require manual translation. The driver qualifies `Option` constructors before method calls and evaluates the right-hand side of boolean compound assignments before reading the local destination.

The driver recognizes the external `memchr::memchr(u8, &[u8]) -> Option<usize>` API and assumes its standard first-occurrence behavior. It emits a linear search with byte offsets. Automatic slice conversion through a custom `Deref` produces a TODO.

For wide integers, the driver supports `leading_zeros`, `ilog2`, rotations and left and right shifts. It checks ordinary shift counts according to the Rust overflow settings and masks wrapping counts to seven bits. Signed right shifts propagate the sign across the word boundary.

Scalar slice patterns such as `[first, rest @ ..]` become a length check and a guard. Mutable bindings, suffixes and nested patterns stay TODOs. Labeled jumps are translated only when they target the innermost loop.

Casts between floats and 128-bit integers round and saturate like Rust. Direct `i128` and `u128` parameters and return values use a Blood `(u64, u64)` pair, low word first. Integer casts extend the source sign or truncate to the destination width. Standard `TryFrom` predicates check both words before narrowing. The standalone numeric verifier excludes pair signatures. Unsigned 128-bit addition, subtraction and multiplication evaluate each operand once and follow the Rust overflow-check setting. Multiplication splits each low word into 32-bit halves to compute the carry. Signed and unsigned comparisons, wrapping sums, differences, products and negation use both words. Overflowing sums and differences return a pair of words and an overflow flag. Ordinary signed arithmetic, general division, float conversions and storage in structs still require manual work.

For calls with concrete type and const arguments, the driver specializes local functions and default trait methods transitively. It accepts supported primitive scalars, vectors of those scalars, local Copy types with scalar arguments and fieldless structs without a destructor. A non-Copy local container can own a vector when it stores its type parameters directly or uses them in markers. Shared pattern bindings require immutable data without interior mutability. Array parameters retain their exact lengths. The report lists type and const arguments under `types` and `consts`. Each specialization has its own call edges, mutation, errors and TODO in `instances`. The `translated` and `blocked` counts cover original bodies. A call to a dependency whose HIR is unavailable still needs a supported mapping.

For standard `From` and `Into` calls between supported primitive scalars, the driver uses the source and destination types resolved by rustc. It evaluates the operand once, including boolean conversions to integers and floats. A local trait with the same method names follows normal call resolution.

The driver stores the contents of a standard `Box` directly for scalars, `str` and nonrecursive local data without generic parameters. It rejects custom allocators and recursive box layouts. Fields containing I/O errors, paths or boxed dynamic errors can carry distinct opaque handle types. The host supplies and manages those resources. Operations on them still need a manual port.

A standard `BTreeMap` becomes a vector of key-value pairs. The driver supports `new`, `default`, `len`, `is_empty`, `clear`, `insert`, `remove`, `contains_key`, `get` and `get_key_value`; reads return copies rather than references. Mutating and query calls require a direct receiver and a string, integer, `char` or `bool` key. Host code that builds the vector must supply unique keys in ascending order. Iteration remains a TODO. Indexing through a custom `Index` implementation is also a TODO.

A parameter such as `impl Fn(usize) -> Slot` becomes a Blood function value, `(u64) -> Slot`. `FnMut` parameters stay TODOs.

The driver also lowers `array.map`, `find`, `rfind`, `Range::contains`, simple match guards and irrefutable array or struct patterns. Supported float methods are `min`, `max`, `round`, `ceil`, `trunc`, `powf`, `rem_euclid` and `clamp`. `powf` on `f32` can differ from Rust in the last bit.

A `ref mut` binding to a primitive payload of a local enum is copied, updated and stored back when the match arm ends. Arms with guards, early exits, borrows of the binding or reads of the matched enum stay TODOs. `slice.get(i).unwrap()` becomes checked indexing for `usize` indices. The checked mutable forms `get_mut`, `first_mut` and `last_mut` followed by `unwrap` write through the original indexed place; the index is evaluated and checked once where the borrow is formed. A local `Option::as_mut` on a primitive payload uses the same copy-and-writeback shape, while receiver reads, closure captures, alias escapes and non-primitive payloads stay TODOs. Constant slices of scalars become arrays.

`Range` values of integers become pairs and can be stored, read, cloned and iterated. `Arc<str>` becomes a `str` copy; `Arc::get_mut` and `Arc::ptr_eq` stay TODOs because a copy cannot answer them. `?` on an `Option` returns early outside closures. `partition_point` probes the same elements as the standard library. `trim`, `split_once` and integer `parse().ok()` use generated helpers, since Blood's `trim` only removes ASCII whitespace.

A function returning a shared reference to immutable cloneable data returns a copy, including recursive data made of plain fields, and a shared slice stays a Blood view. A tuple, `Option` or local generic struct holding such references is returned as a full copy, with its generic slices as `Vec`, so large data costs a copy per call. A slice passed as an input can be returned directly or inside `Option` without copying because no new borrow is created; locally built slice temporaries and reborrowed forms stay TODOs. References to data with interior mutability or mutable references stay TODOs. `bytes`, `match_indices` with a character list, `split_whitespace` and `split_inclusive(char::is_whitespace)` are collected before the loop, which Rust code cannot observe. Integer `pow` stops on overflow. Enum variants with named fields can be matched, nested or combined with `|`. `into()` calls the matching local `From` implementation. A chain such as `let xs = range.map(f);` can be stored in a local if the next statement reads it before running anything that could change its inputs. Otherwise it stays a TODO. Text collected from `rev()`, `chain`, `scan`, `Vec::append`, `to_string` on integers and text, and local operator implementations are also translated. `powi` multiplies in the same order as the compiler, so its bits match. `assert_eq!` and `assert_ne!` on primitive values become Blood assertions without the message. `split`, `replace`, `strip_prefix`, `encode_utf16` and Unicode checks such as `char::is_alphabetic` follow the pinned Rust tables. `sort_by_key` is stable and accepts integer, character and optional integer keys. An `impl Read` parameter used as `reader.take(n).read_to_string(&mut s).ok()` becomes `Option<Vec<u8>>`: the caller reads the file and passes its bytes, or `None` after an I/O error. Optional references to immutable data, including `get`, `first`, `last` and `iter().find`, become optional copies, even when the type is not `Copy`. Data containing `Cell` or mutable references stays a TODO. An `impl Iterator` or `impl ExactSizeIterator` parameter with plain items becomes a slice, and callers collect the items before the call. A caller that passes a lazy closure stays a TODO unless the callee always reads every item. A local such as `let b = &mut v[i]` writes to the original place. Its index is evaluated and checked once. `iter_mut().zip(values)` works on arrays and slices when `values` is a plain collection. A derived `Default` is expanded field by field; fields with a custom `Default` stay TODOs. `Option::take` works on locals and their fields. `filter_map` and `then_some` accept plain data. `collect` also builds vectors of plain structs and of values a `map` closure creates, but not of cells or references.

A default trait method that uses `Self` becomes a generic function over `BaSelf`, and overrides keep their own bodies. A call with a type that is not `Copy` stays a TODO. An inherited default needs a hand-written wrapper when the host implements the trait.

Associated types become extra trait parameters. A function taking `V: Visitor` and returning `V::Value` takes a `V_Value` parameter and requires `BaTrait_serde_de_Visitor<V_Value>`. The generated trait lists only the operations used. Implement it in Blood for each type passed in. Those types must be `Copy`. Operators, associated constants and static methods on a bounded parameter also become trait operations. The driver writes the implementations for primitives and for local types it can represent; supply the others by hand. A call stays a TODO when a later argument changes an aggregate passed by value. Iterator and closure traits, traits with type arguments and generic error types remain TODOs.

The driver uses the compiler’s `Ordering` enum for `Ord::cmp` and handles `min` and `max` on supported scalar and `Ord`-bounded operands. It evaluates both arguments once, from left to right. Generic calls that require a custom Rust ordering remain TODOs.

Literal panic messages and assertions with literal text lower to Blood assertions. The failure stops execution and omits the diagnostic text. Formatted arguments with side effects remain TODOs. Standard `to_owned` copies strings, primitive slices and primitive vectors. Slice copies also accept a full range such as `values[..]`.

Array repeats evaluate the element once, including for zero-length arrays. Eager boolean `&` and `|` evaluate both operands left to right. `MaybeUninit<u8>` maps to `Option<u8>` with an empty slot for `uninit()`. Pointer access and unchecked initialization still require manual work.

The driver evaluates scalar numeric and boolean constants with rustc. Floating-point constants use exact bit patterns. It also lowers deferred scalar initialization, boolean-to-integer casts, checked and wrapping integer arithmetic, overflow flags, bit counts, lowest-set-bit isolation, integer minima and maxima, rotations and masked shifts. Standard Rust `to_string()` on `str` and `String` copies the text.

For supported owned locals with a direct `Drop` implementation, the driver schedules destruction with `defer` on normal exits and early returns. It blocks unhandled observable drops. Blood traps skip unwinding. Iterator callbacks that produce `Result` also get a TODO because an `Err` can be a regular item in the stream. For `vec![value; length]`, the driver evaluates the value once before the length, including for zero-length vectors. It supports primitive values and vectors or options of primitives. Custom clone behavior requires manual work. The driver snapshots owned arrays and scalar `move` captures when constructing an iterator. It evaluates a `fold` seed after the source and adapters, before the final callback. By-value captures of fields and non-scalars, computed borrows that could change before iteration, and reassignable references get TODOs.

For a shared `&Rc<RefCell<T>>` or a shared reference to a single-field wrapper, follow the generated parameter type.

- For `BaOpaqueRcIdentity`, assign one `u64` token per live allocation. Pass the same token for all clones, even during a mutable borrow. Distinct allocations with equal contents require different tokens. Local calls can forward a token to another verified identity parameter. This covers `Rc::ptr_eq` and unused inputs.
- For a single `Copy` field read through `borrow()`, call `try_borrow()` in Rust at the call site. Pass `Some(snapshot)` with the requested fields on success and `None` on conflict. Blood traps on `None`. The getter can use the field in a built-in scalar expression with literal operands. Rust retains ownership of the handle and the guard.
- For a collection getter taking `Option<u64>`, pass `Some(collection.len() as u64)` under a successful Rust read guard. Pass `None` on conflict. A getter using `borrow()` traps on conflict. A verified `try_borrow().map_err(...)` accessor reports the original unit error variant through the generated failure wrapper. The driver requires exactly one recognized collection field so the host can identify which length to supply.

For a partial view with named collection fields, pass the length of an owned collection as `u64`. For a field behind `RefCell` or `Rc<RefCell<_>>`, use a separate `try_borrow()` for each field at the call boundary. Supply `Some(length)`, `Some(is_some)` or `Some(StateView)` according to the field type. A conflict is `None` for that field only. For example, a readable empty option is `Some(false)`. The view exposes these fields only to checked getters. Refresh it after any change to the underlying Rust state.

Inside a nongeneric function with scalar inputs and a scalar or unit result, the driver can instead manage a local group of cells with one payload type. It supports integers through 64 bits, booleans and local `Copy` records of these fields. MIR moves and drops determine when to release guards, decrement counts and reuse slots. A failed `try_borrow_mut` can be matched and retried after dropping readers. An incompatible `borrow_mut` traps. Escaping handles, custom wrapper clones and arbitrary destructors remain TODOs.

A `Display::fmt` implementation becomes a function that returns the text it writes. `write!`, `format!` and `to_string` accept `{}` holes for text, integers, `bool`, `char` and local `Display` types, in any argument order. Width, fill, alignment and an explicit sign work on text and numbers. On a local `Display` type they are ignored when its `fmt` only writes text, as in Rust, and apply when it only calls `f.pad`. Forwarding to another `Display` works without options and stays a TODO with them. Derived `Debug` on structs and enums, including `Option` and tuple fields, is generated for callers and listed under `derived`, outside the function counts. Operands run once, in source order. Precision, floats, hexadecimal, `{:#?}`, `Debug` text and implementations that return `Err` stay TODOs.

Structs and enums from other crates are generated as `Ext_` types when every field has a Blood form and the type has no destructor. Their methods, custom comparisons and constructors stay TODOs, as do recursive types and unions. `NonZero` integers become their plain integer; `new` and `get` are translated, while 128-bit values and other operations stay TODOs.

The driver resolves concrete array lengths and direct `&str` constants through rustc. For the Rust `transmute` intrinsic it maps `f32` and `f64` to and from unsigned integers of the same width with `to_bits` and `from_bits`. It lowers direct numeric reads through `*slice.get(index).unwrap()` to checked indexing. An `unsafe` block is translated when every operation inside has an exact form, such as a numeric table read or a pure hardware square root, fused multiply-add or round-to-even. Statements after an `if true` that always returns are dropped, because Rust never runs them. `get_unchecked` becomes checked indexing, and `unchecked_add` stops on overflow. `read_volatile` is translated only on a scalar local or a fresh temporary. Raw pointers, other volatile access, mutable statics and other assembly stay TODOs. `mem::swap`, `Vec::pop`, `sort`, `fill`, `swap` and `copy_from_slice` need a whole variable, field or element and primitive data. `sort`, `fill` and `copy_from_slice` also accept a subslice such as `v[a..b]`; inclusive ranges stay TODOs. `unwrap` and `expect` work directly on a call that returns `Result`, not on a stored one. Blood checks the index and traps on out-of-bounds access.

Expect manual work for complex aliasing, escaping references, open trait objects, borrowed or non-Copy type arguments, async, unsafe code, indirect calls and external APIs. Review ownership, casts, overflow and iterator semantics for the target program. The current integer mapping assumes a 64-bit host.

Without `--verify`, run `blood check` in the generated package. With `--verify`, use a self-contained Rust file. The harness builds the package and compares eligible numeric public functions at the crate root. Helpers and TODO comments go into `module.blood`. Only `verified_symbols` and `verified_samples` count toward differential coverage. A partial port can pass these comparisons.

### MIR fallback

For a single crate, add `--mir-fallback` to translate bodies that the default typed backend cannot represent. This option leaves the existing direct translations in place. It uses rustc's optimized mid-level intermediate representation (MIR) to generate Blood control flow, scalar operations, aggregate construction, calls and mutable projections.

~~~sh
python3 "$BA" translate ../my-library/Cargo.toml library-mir --rustc --mir-fallback
(cd library-mir && blood check --json --all-errors)
~~~

The report separates `direct_translated` and `mir_translated`. The latter equals `mir_host_free` plus `mir_requires_host`. The `mir_specialized` subset of `mir_host_free` lists a concrete representation or restriction in `mir.layout`. These counters describe generated dependencies. Use [the native fixtures and entry probes](../../../benchmarks/mir) to check execution.

Each added function retains its original diagnostic in `mir.direct_blocker`. Read `mir.params`, `mir.result` and `mir.imports` for the Rust signature and direct service operations. The `needs` list also includes requirements inherited from callees. Look up generated support functions and closure tags in `mir_helpers`. They never increase the source body count. If a body or a required local callee cannot be lowered, its TODO remains and `mir_error` explains the failure when available.

An arena function takes `mut mem: BaMirMemory`, a context `cx: u64`, then one `BaMirValue` per Rust argument. It returns a `BaMirValue`. Use a fresh `BaMirMemory { slots: [] }` for a call tree and keep it alive while using returned references. Slots grow until the caller discards the arena. Use `baMirScalar` for low bits and `baMirWords` for two 64-bit limbs or an address and slice length. Floating-point inputs use their bit patterns. Use `baMirRecord` for arrays, tuples, closures and structs. Its first numeric argument is zero for records, the Rust discriminant for enum variants or the generated tag for a closure. Fields follow Rust declaration order. Allocate a slot with `baMirAlloc(mut mem, 1)` and write the value there before passing its address. Slot zero is reserved. The [mutable slice test](../../../benchmarks/mir/itertools.blood) shows how to follow a returned loan.

For a function with empty `needs`, use the layout and context recorded for that entry. Pass zero when no context is needed. The [line iterator test](../../../benchmarks/mir/imageproc.blood) passes the number of pixel channels and exercises clamping, swaps and writes in Blood. A [hook registry](../../../benchmarks/mir/image.blood) instead uses the arena slot returned by `baMirHookRegistry`. Keep that arena and slot across registrations and lookups.

If a call or destructor still needs a provider, the translator keeps the hosted call graph for the entire entry. Hosted helpers retain their generic bindings even when the same Rust body is used by a specialized entry. Read `needs` to decide which services to implement.

For 23 pinned entries, `mir.native_binding` names a hand-written Blood implementation of the concrete interface. Selection requires the expected crate, source digest, entry name and arity. Dependencies with version-specific tables or behavior must also pass the corresponding Cargo checks. The bindings are selected when generating the package. Before calling one, check `mir.layout` and the [fixture notes](../../../benchmarks/mir#supported-inputs). The package does not select another implementation dynamically for an out-of-scope input. In particular, the clock replay needs a captured timestamp and the single-block AVIF path requires RGB8, speed 10, quality 100 and sides up to eight pixels.

Some entries also expose `mir.hosted_alternative`. This is the symbol of a separately generated helper for the same Rust function. For example, `load_from_memory` accepts RGB8 and RGBA8 QOI data in its independent version. For other codecs, find the alternative in `mir_helpers`, supply its `needs` and call that symbol with the hosted ABI. The two versions have separate call graphs and count as a single original body. See the [supported inputs and limits](../../../benchmarks/mir#image-inputs) before choosing a version.

| Required service | Host responsibility |
| --- | --- |
| `BaMirCalls` | Dispatch external calls, unresolved trait operations and indirect calls by the supplied symbol. Preserve side effects on the referenced slots. |
| `BaMirInstances` | Bind the caller context to a local callee's generic arguments. |
| `BaMirConstants` | Supply named statics, promoted values, generic constants and external function items. |
| `BaMirCasts` | Implement layout-dependent conversions and pointer or trait object coercions. |
| `BaMirDrops` | Run destructor glue for the specified type and place on normal control-flow edges. |

Reject unknown operations in a provider. The caller must uphold Rust's lifetime, initialization, aliasing and unsafe preconditions. Arena addresses are indices scoped to one memory object. Do not pass them to native code as pointers. Assertions trap without Rust unwinding. Arbitrary union projections, inline assembly and unsupported coroutine operations stay blocked. Automatic `--verify` comparisons cover eligible direct functions only. Use separate native tests for the arena interface.

## Translation contract

The following describes the built-in parser. For structured Rust modules see [Tree-sitter translation](advanced.md).

The local translator parses a standalone Rust file with plain public functions and numeric arguments and results supported by the [bridge](ffi.md). It builds a Blood package with implementations in port.blood, exports, host bindings and translation.json. The parser supports decimal literals, variables, parentheses, unary minus, arithmetic, comparisons, logical operators, immutable let bindings, if/else expressions, calls to functions in the file, block results and final returns. It preserves grouping by emitting explicit parentheses. Use standalone names that are valid identifiers in both languages.

Keep modules, external dependencies, structs, slices, strings, casts, macros, recursion, loops and mutation outside this subset. Unsupported constructs can fail parsing or compilation. Syntax recognition does not type-check the input. The bridge command remains useful for manually porting richer interfaces. No external model or service is called.

Without --verify the package is an uncompiled draft. With --verify the tool builds native Blood libraries, compiles the original Rust with overflow checks, links the generated Rust bindings and executes verify.rs. For each function, generated inputs start with repeated 0, 1, -1 and 2, then use small seeded integers between -10 and 10. Unsigned inputs use absolute values. Floating results use bit equality. Duplicates are possible. A panic, trap, build failure or mismatch aborts publication. Division by zero and inputs outside the function domain can fail this check. Review the error and test application-specific boundaries separately. Include overflow, signed division, floating precision, large values and zero. Matching samples cannot prove equivalence.

The bundled demo translates and checks four functions, then compares a Rust executable with a Python host loading the Blood library through two temporary HTTP servers. It deliberately adds one to the second candidate response. Expect match then mismatch with the original result 49 in both client responses. The host stacks differ, so timings from this demo are unsuitable for language benchmarks.

## Compare two running local services

Start two trusted local servers on distinct loopback ports. Identify side-effect-free paths that can be invoked twice. Use disposable fixtures, separate state and no production credentials. Run the proxy in the foreground.

~~~sh
python3 "$BA" live-http --listen 8090 --original 8000 --candidate 8001 \
  --path /health --path /version --every 1 --workers 4 --timeout 3
~~~

From a second terminal send a request through the proxy.

~~~sh
curl -i http://127.0.0.1:8090/health
~~~

For opt-in synchronous canaries and automatic fallback see [workspace.md](workspace.md). The following describes the default mode.

The listener binds to 127.0.0.1. Use the literal IP and port in Host. Only GET and HEAD on exact approved paths are accepted. The proxy rejects queries, request bodies, authorization, cookies, Origin and upgrades. Client headers are discarded. It reads the original first and schedules a candidate request every Nth accepted request starting at one. Candidate work runs in a bounded thread pool. Busy workers cause a skipped comparison. The client receives the original status, body and selected content metadata even on candidate failure. Original transport failures produce 502. Ctrl+C ends the foreground process.

Each JSON line records a listening port or an event. Correlate by id because events can finish out of order. Outcomes include match, mismatch, busy, skipped, original_error and candidate_error. Comparison fields include status, content type, length and raw body. Logs omit paths, credentials and response bodies. Candidate latency includes local transport. Timeouts apply to socket operations. Keep log consumers draining stdout.

This is a local development tool. It buffers up to 2 MiB per response, requires identity encoding and omits most headers including redirects and cookies. It has no TLS, streaming, WebSocket, authentication or write support. It does not intercept existing traffic automatically. Do not expose it on a public interface. The server is a foreground CLI command so the operator controls its lifetime.
