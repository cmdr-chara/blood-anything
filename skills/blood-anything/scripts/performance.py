"""Per-export native timing and trusted Python adapter profiling."""

import json
from pathlib import Path
import statistics
import subprocess
import tempfile
from ba import execute, read, require, verify, write


def measure(pkg, source, functions, prefix, vectors, workspace=False, edition="2024", compiler=("rustc",)):
    code = [
        "mod bindings;",
        "mod original {\n" + source + "\n}",
        "use std::hint::black_box;",
        "fn main() {",
    ]
    if workspace:
        code.insert(0, "pub use original::*;")
    for name, fn in functions.items():
        variables = ", ".join(f"x{i}" for i in range(len(fn["args"])))
        data = ", ".join("(" + v + ",)" if v else "()" for v in vectors[name])
        pattern = "(" + variables + ",)" if variables else "()"
        code.append(f'''
    let cases=[{data}];
    for round in 0..13 {{
        for side in 0..2 {{
            let rust = (side+round)%2==0;
            let start=std::time::Instant::now();
            if rust {{
                for i in 0..20000 {{
                    let {pattern}=black_box(cases[i%cases.len()]);
                    black_box(original::{prefix}{name}({variables}));
                }}
            }} else {{
                for i in 0..20000 {{
                    let {pattern}=black_box(cases[i%cases.len()]);
                    black_box(bindings::{name}({variables}).unwrap());
                }}
            }}
            let elapsed=start.elapsed().as_nanos();
            if round>=2 {{ println!("{name} {{}} {{}}",if rust {{"rust"}} else {{"blood_ffi"}},elapsed); }}
        }}
    }}''')
        if name in read(pkg / "bridge.json").get("batch", []):
            code.append(f"""
    let values=[{",".join(vectors[name])}];
    let input:Vec<_>=(0..20000).map(|i|values[i%values.len()]).collect();
    let mut dst=vec![0{fn["result"]};20000];
    for round in 0..13 {{
        for side in 0..2 {{
            let rust=(round+side)%2==0;
            let start=std::time::Instant::now();
            if rust {{
                for (x,y) in black_box(&input).iter().zip(&mut dst) {{ *y=original::{prefix}{name}(*x); }}
            }} else {{
                bindings::{name}_batch(black_box(&input),&mut dst).unwrap();
            }}
            black_box(&dst);
            let elapsed=start.elapsed().as_nanos();
            if round>=2 {{ println!("{name} {{}} {{}}",if rust {{"rust_batch"}} else {{"blood_batch"}},elapsed); }}
        }}
    }}""")
    code.append("}")
    (pkg / "timing.rs").write_text("\n".join(code) + "\n")
    with tempfile.TemporaryDirectory() as tmp:
        binary = str(Path(tmp) / "timing")
        subprocess.run(
            [
                *compiler,
                "--edition",
                edition,
                "-O",
                "-C",
                "overflow-checks=yes",
                "timing.rs",
                "-L",
                ".",
                "-o",
                binary,
            ],
            cwd=pkg,
            timeout=120,
            check=True,
        )
        output = subprocess.check_output([binary], cwd=pkg, timeout=60, text=True)
    stats = {name: {"rust": [], "blood_ffi": []} for name in functions}
    for line in output.splitlines():
        name, side, elapsed = line.split()
        stats[name].setdefault(side, []).append(int(elapsed) / 20000)
    for name, times in stats.items():
        require(all(len(s) == 11 for s in times.values()), "missing timing samples")
        times["median_ns"] = {k: statistics.median(v) for k, v in times.items()}
        print(name, times["median_ns"])
    advice = {}
    for name, row in stats.items():
        med = row["median_ns"]
        if "blood_batch" in med:
            advice[name] = dict(
                fastest_bulk=min(("blood_batch", "rust_batch"), key=med.get),
                ffi_scalar_over_batch=med["blood_ffi"] / med["blood_batch"]
                if med["blood_batch"]
                else None,
            )
    write(
        pkg / "timings.json",
        dict(advice=advice, iterations=20000, warmups=2, unit="ns/call", functions=stats),
    )


def hotspots(root, state, name, unit, timeout):
    cmd = unit["original"]
    require(
        len(cmd) >= 2 and Path(cmd[0]).name.lower().startswith("python") and cmd[1].endswith(".py"),
        "hotspots expects a Python original adapter, python file.py [args]",
    )
    totals = {}
    baseline = read(state / (name + ".record.json"))["results"]
    with tempfile.TemporaryDirectory() as tmp:
        report = Path(tmp) / "stats.json"
        for case in unit["cases"]:
            report.unlink(missing_ok=True)
            out, _ = execute(
                root,
                [
                    cmd[0],
                    str(Path(__file__).with_name("profile_python.py")),
                    str(report),
                    *cmd[1:],
                ],
                case,
                timeout,
            )
            verify(out, baseline[case["id"]], f"{name}: profiled output drift")
            for row in read(report):
                key = (row["file"], row["line"], row["function"])
                item = totals.setdefault(
                    key,
                    dict(
                        file=key[0],
                        line=key[1],
                        function=key[2],
                        calls=0,
                        self_s=0.0,
                        cumulative_s=0.0,
                    ),
                )
                for k in ("calls", "self_s", "cumulative_s"):
                    item[k] += row[k]
    require(totals, "no project functions measured")
    result = sorted(totals.values(), key=lambda x: -x["self_s"])[:50]
    write(state / (name + ".hotspots.json"), result)
    print(json.dumps({name: result}, indent=2))
