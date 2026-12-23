"""Execute one trusted Python script under cProfile, emitting project frames."""

import cProfile
import json
from pathlib import Path
import runpy
import sys

report = Path(sys.argv[1])
sys.argv = sys.argv[2:]
root = Path.cwd()
sys.path[0] = str(Path(sys.argv[0]).resolve().parent)
prof = cProfile.Profile()
try:
    prof.runcall(runpy.run_path, sys.argv[0], run_name="__main__")
finally:
    rows = []
    for entry in prof.getstats():
        code = entry.code
        if isinstance(code, str) or code.co_filename.startswith("<"):
            continue
        path = Path(code.co_filename).resolve()
        if path.is_relative_to(root) and path != Path(__file__).resolve():
            rows.append(
                dict(
                    file=str(path.relative_to(root)),
                    line=code.co_firstlineno,
                    function=code.co_name,
                    calls=entry.callcount,
                    self_s=entry.inlinetime,
                    cumulative_s=entry.totaltime,
                )
            )
    report.write_text(json.dumps(rows))
