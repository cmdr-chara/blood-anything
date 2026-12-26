"""Translate the bundled Rust example, then check that a one-token bug is caught."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile


EXAMPLE = Path(__file__).resolve().parent
CLI = EXAMPLE.parents[1] / "skills/blood-anything/scripts/ba.py"


def run_demo(work):
    source = EXAMPLE / "math.rs"
    target = work / "verified"
    translate = [sys.executable, CLI, "translate", source, "--count", "32", "--seed", "42"]
    print("Rust\n", source.read_text(), sep="", flush=True)
    subprocess.run([*translate, target, "--verify"], check=True)
    port = (target / "port.blood").read_text()
    result = json.loads((target / "translation.json").read_text())
    if len(result["symbols"]) != 4 or result["verified_samples"] != 128:
        sys.exit("Expected four functions with 32 verified samples each")
    print("\nGenerated Blood\n", port, sep="")
    print(f"{len(result['symbols'])} functions, {result['verified_samples']} matching results")

    # Reuse the same seed and Rust assertions against a separate, faulty copy.
    if port.count("x * x") != 1:
        sys.exit("Expected a single multiplication in square")
    faulty = work / "faulty.blood"
    faulty.write_text(port.replace("x * x", "x + x"))
    print("\nMutation test in square: x * x -> x + x", flush=True)
    trial = subprocess.run(
        [*translate, work / "trial", "--implementation", faulty],
        capture_output=True,
        text=True,
    )
    if trial.returncode == 0:
        sys.exit("The changed function passed verification unexpectedly")
    # Build or runtime errors alone do not demonstrate that the check worked.
    diagnostic = [line.strip() for line in trial.stderr.splitlines()]
    failed_square = any(line.endswith("square sample 1") for line in diagnostic)
    if not failed_square or "left: 1" not in diagnostic or "right: 2" not in diagnostic:
        sys.exit(trial.stdout + trial.stderr)
    print("Caught the change at square(1). Rust returned 1, the edited Blood returned 2.", flush=True)

    subprocess.run(
        [*translate, work / "restored", "--implementation", target / "port.blood"],
        check=True,
    )
    print("Restored the generated Blood. All 128 results match again.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        run_demo(Path(directory))
