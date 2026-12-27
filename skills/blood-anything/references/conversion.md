# Native commands and workers

Use Python 3.10+, Blood 0.0.23 and a native linker. From the repository root, install the parsers in a virtual environment and set the launcher path.

```sh
python3 -m pip install -r skills/blood-anything/requirements-ast.txt
BA="$PWD/skills/blood-anything/scripts/ba.py"
```

Choose a fresh output directory. Review sources before comparing them. Comparisons run local programs with your permissions. Append `--json` for machine-readable results.

## Compile a command

Put the following code in `rates.py`.

```python
def charge(count: int, label: str) -> int:
    amount = len(label)
    for step in range(count):
        amount += step
    return amount
```

Create `invoice.py` in the same directory.

```python
import sys
from rates import charge

label = sys.stdin.read()
if label == "":
    print("missing label", file=sys.stderr)
    sys.exit(7)
print(charge(int(sys.argv[1]), label))
```

```sh
echo '{"cases":[{"args":["4"],"stdin":"tea"},{"args":["0"],"stdin":""}]}' > inputs.json
python3 "$BA" app convert invoice.py invoice-port --cases inputs.json
printf tea | invoice-port/run 4
```

The last command prints `9`. Each case supplies string arguments and UTF-8 stdin. The launcher runs the source in its directory with Python or Node.js and compares stdout and stderr byte for byte plus the exit status. A difference rejects the output directory. Omitting `--cases` produces a build with status `BUILT`. A `PASS` covers the supplied cases.

Use `.py`, `.js`, `.mjs`, `.ts` or `.mts` entry files. For JS and TS use Node.js 24+ with named ES module imports and explicit relative filenames. The translator accepts local functions, signed integer arithmetic, strings, comparisons, conditionals, assignments, while loops, Python `range(stop)` and JS counting loops with `i++`. Helpers must be pure and return a value. Recursive imports and recursive calls are rejected.

Read arguments through `sys.argv` or `process.argv` at constant indices. For JS stdin use `import { readFileSync } from "node:fs"` and `readFileSync(0, "utf8")`. Python string length counts Unicode code points and JavaScript counts UTF-16 units. Use decimal integer inputs with intermediate results that fit signed 64-bit integers and, in JavaScript, the safe integer range. Python arbitrary precision, JS floating-point semantics, runtime exceptions and arbitrary package imports are outside the subset.

## Compare scalar functions

For C, install Clang. The planner reads the C11 AST and accepts single return expressions over `int64_t` parameters with an `int64_t` or Boolean result. Use defined inputs that avoid signed overflow.

```sh
cat > limits.c <<'C'
#include <stdint.h>
#include <stdbool.h>
bool inside(int64_t x, int64_t limit) { return x >= 0 && x < limit; }
C
echo '[[0,2],[2,2],[-1,2]]' > pairs.json
python3 "$BA" plan limits.c
python3 "$BA" convert limits.c inside checked --cases pairs.json
python3 "$BA" export checked bundle
```

For Bash, `plan` reads top-level function definitions without sourcing the script. Provide a signature and a Blood function called `port`. The comparison sources the script in a fresh Bash process per row. Boolean predicates use exit codes 0 and 1 and must be silent. Integer functions print one decimal integer and exit successfully.

```sh
echo 'inside() { (( $1 >= 0 && $1 < $2 )); }' > limits.sh
echo 'pub fn port(x: i64, limit: i64) -> bool { x >= 0 && x < limit }' > limits.blood
python3 "$BA" plan limits.sh --function inside
python3 "$BA" convert limits.sh inside checked-shell --types 'i64,i64->bool' --port limits.blood --cases pairs.json
```

## Generate a Ruby or Go function

Use a standalone file of top-level functions, Ruby 3 or Go on a 64-bit host. Planning uses the syntax tree. Conversion runs the original and the generated Blood executable on the same argument rows, then publishes the directory only on agreement.

```sh
echo 'def width(s, n); s.length + n; end' > width.rb
printf 'package size\nfunc Width(s string, n int) int { return len(s) + n }\n' > width.go
echo '[["é", 2], ["🍁", -1], ["", 0]]' > widths.json
python3 "$BA" plan width.rb --function width --types 'str,i64->i64'
python3 "$BA" convert width.rb width ruby-port --types 'str,i64->i64' --cases widths.json
python3 "$BA" plan width.go
python3 "$BA" convert width.go Width go-port --cases widths.json
ruby-port/run é 2  # 3
go-port/run é 2    # 4
```

Ruby defaults to i64 parameters and an inferred result. Supply `--types` for strings, Booleans or a reviewed Ruby `--port`. Go uses the declared int, int64, bool and string types. Supported bodies use scalar locals, arithmetic, comparisons, string concatenation, if/else, Ruby while and Go condition or counting loops. Ruby accepts implicit final expressions and counts UTF-8 code points with length/size. Ruby bytesize and Go len count bytes. Use defined inputs with nonzero divisors, signed 64-bit intermediates and valid UTF-8 strings without NUL. Imports, effects, general method calls, interpolation, shadowing and collections are outside the subset. Inspect manual reasons in the plan.

Integer-only inputs with integer or Boolean output use the persistent worker below. Other signatures use one process per call, take arguments in order and write the result without a trailing newline. These commands don't support session export.

## Call the worker from Node.js

The comparison streams all rows to one Blood process. Export checks the executable digest and packages the executable, report and binding for the same platform. Each session starts `run --serve` once. A request contains space-separated signed decimal integers and a newline. Each reply contains a Boolean or integer followed by a newline.

```js
import { openSession } from "./bundle/index.mjs";

const session = openSession();
try {
  console.log(await session.call(3, 4));
  console.log(await session.batch([[0, 0], [2, 5]]));
} finally {
  await session.close();
}
```

Pass a BigInt for inputs outside the safe JavaScript integer range. Large integer results also use BigInt. Closing the session drains pending calls and rejects new calls.
