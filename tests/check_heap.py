"""Linux CI integration using a known allocation that survives the helper."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile

BA = Path(__file__).resolve().parents[1] / "skills/blood-anything/scripts/ba.py"
with tempfile.TemporaryDirectory() as tmp:
    exe = Path(tmp) / "probe"
    subprocess.run(
        ["cc", "-O0", "-x", "c", "-", "-o", exe],
        input=b"""
#include <stdlib.h>
static void allocate(void) {
    char *p = malloc(3145728);
    if (!p) abort();
    p[0] = 1;
}
int main(void) { allocate(); return 0; }
""",
        check=True,
    )
    for engine in ["jemalloc", "lsan"]:
        result = subprocess.run(
            [sys.executable, BA, "lab", "heap", "--engine", engine, "--", exe],
            capture_output=True,
            text=True,
            timeout=60,
        )
        print(engine, result.stdout, result.stderr)
        details = json.loads(result.stdout)
        if engine == "jemalloc":
            if result.returncode or details["allocated_bytes"] < 3145728:
                raise RuntimeError("allocation missing")
        elif result.returncode != 1 or details["exit"] != 97 or details["reported_bytes"] < 3145728:
            raise RuntimeError("expected a detected leak")
