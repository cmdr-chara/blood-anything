"""Reproduce the external function comparison from local Git clones."""

import argparse
import json
from pathlib import Path
import platform
import subprocess
import sys
import tempfile

S = Path(__file__).resolve().parents[1] / "skills/blood-anything/scripts"
sys.path.insert(0, str(S))
from syntax_tree import parser, field, text

PROJECTS = [
    (
        "TheAlgorithms/Rust",
        "976f1cdcdab3fab85301c38b28c28e6c5c503e9a",
        {
            "src/math/square_pyramidal_numbers.rs": ["square_pyramidal_number"],
            "src/math/lucas_series.rs": ["dynamic_lucas_number"],
            "src/math/signum.rs": ["signum"],
        },
    ),
    (
        "image-rs/imageproc",
        "f28465ed1dcf35c55f9a7ebf2b22033bed168354",
        {"src/haar.rs": ["number_of_haar_features", "num_features"]},
    ),
]


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("algorithms", type=Path)
    p.add_argument("imageproc", type=Path)
    p.add_argument("--ryu", type=Path)
    p.add_argument("output", type=Path)
    args = p.parse_args()
    data = {
        "system": platform.system(),
        "arch": platform.machine(),
        "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip(),
        "blood": subprocess.check_output(["blood", "--version"], text=True).strip(),
        "projects": [],
    }
    with tempfile.TemporaryDirectory() as tmp:
        projects = PROJECTS.copy()
        if args.ryu:
            projects.append(
                (
                    "dtolnay/ryu",
                    "75f9e707e77c89717ffb9c2a01fe2c28a016cc82",
                    {"src/d2s_intrinsics.rs": ["div5", "div10", "div100"]},
                )
            )
        for i, (repo, rev, files) in enumerate(projects):
            root = [args.algorithms, args.imageproc, args.ryu][i]
            bodies = []
            for path, names in files.items():
                source = subprocess.check_output(["git", "-C", root, "show", rev + ":" + path])
                tree = parser("rust").parse(source)
                for name in names:
                    matches = [
                        node
                        for node in tree.root_node.named_children
                        if node.type == "function_item" and text(field(node, "name")) == name
                    ]
                    if len(matches) != 1:
                        raise ValueError(f"{repo}: expected one {name}")
                    bodies.append(text(matches[0]))
            src = Path(tmp) / f"source{i}.rs"
            src.write_text("\n".join(bodies), encoding="utf-8")
            pkg = Path(tmp) / f"port{i}"
            subprocess.run(
                [
                    sys.executable,
                    S / "ba.py",
                    "translate",
                    src,
                    pkg,
                    "--ast",
                    "--bench",
                    "--count",
                    "128",
                    *(["--edges"] if repo == "dtolnay/ryu" else []),
                    "--seed",
                    "42",
                ],
                check=True,
            )
            data["projects"].append(
                dict(
                    repo=repo,
                    commit=rev,
                    files=files,
                    seed=42,
                    edges=repo == "dtolnay/ryu",
                    samples_per_export=128,
                    **json.loads((pkg / "timings.json").read_text()),
                )
            )
    with args.output.open("x", encoding="utf-8") as f:
        json.dump(data, f, indent=2)
        f.write("\n")


if __name__ == "__main__":
    main()
