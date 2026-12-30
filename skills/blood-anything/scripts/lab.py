"""Local migration diagnostics, static UI inventory, screenshot checks and native memory tests."""

import argparse
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
from ba import package_manifest, require, write

SKILL = Path(__file__).resolve().parents[1]
PINS = {
    "crypt": (
        "87cb15e29036aca5d4b78054a9c40f095af74fae",
        ["client/feed", "client/keys"],
    ),
    "casket": ("ab444a57ded3265a553c52e5222f91f27db15c7e", ["lib/plan", "lib/run"]),
    "bpack": (
        "a4d2b79290c24c6a9cd91a9be79a07276f36d039",
        ["apps/assembly/plan", "apps/assembly/main"],
    ),
}


def reference(a):
    rows = []
    for project, (rev, paths) in PINS.items():
        for path in paths:
            src = subprocess.check_output(
                [
                    "git",
                    "-C",
                    str(a.root / project),
                    "show",
                    rev + ":" + path + ".blood",
                ],
                timeout=20,
            ).decode()
            for line, item in enumerate(src.splitlines(), 1):
                hit = re.match(r"^(?:pub )?(?:fn|struct|enum|const) (\w+)", item)
                if hit and a.query.lower() in (project + "/" + path + "/" + hit[1]).lower():
                    rows.append(
                        dict(
                            name=hit[1],
                            url=f"https://github.com/anomalyco/{project}/blob/{rev}/{path}.blood#L{line}",
                        )
                    )
    return dict(matches=rows[: a.limit], total=len(rows))


def ui(a):
    require(a.source.stat().st_size <= 1024**2, "expected source up to 1 MiB")
    text = a.source.read_text(encoding="utf-8")
    patterns = {
        "react": r"<(?:Text|span|p|h[1-6]|button)\b[^>]*>\s*([^<>{}\n]+?)\s*</",
        "flutter": r"""\bText\(\s*['"]([^'"\n]+)['"]""",
        "compose": r'\bText\(\s*(?:text\s*=\s*)?"([^"\n]+)"',
        "rune": r'\b(?:Text::new|text|label)\(\s*"([^"\n]+)"',
    }
    labels = []
    for m in re.finditer(patterns[a.framework], text):
        value = m[1].strip()
        require(
            value and not any(c in value for c in '$"\\') and value.isprintable(),
            "review dynamic or escaped text",
        )
        labels.append(dict(line=1 + text.count("\n", 0, m.start()), text=value))
    require(labels, "no supported static labels")
    require(not a.output.exists() and not a.output.is_symlink(), "target exists")
    a.output.mkdir()
    literals = ", ".join(json.dumps(item["text"], ensure_ascii=False) for item in labels)
    code = "namespace viewmodel\n\npub fn labels() -> Vec<str> {\n    [" + literals + "]\n}\n"
    (a.output / "package.blood").write_text(package_manifest("viewmodel"))
    (a.output / "labels.blood").write_text(code, encoding="utf-8")
    (a.output / "labels_tests.blood").write_text(
        'namespace viewmodel\n\ntest "inventory" { assert labels().len() == '
        + str(len(labels))
        + " }\n"
    )
    report = dict(
        framework=a.framework,
        labels=labels,
        scope="literal text candidates only, review comments and interpolation",
    )
    write(a.output / "labels.json", report)
    return report


def visual(a):
    from PIL import Image, ImageChops

    require(0 <= a.tolerance <= 255 and 0 <= a.fraction <= 1, "invalid tolerance")

    def load(path):
        with Image.open(path) as im:
            require(
                im.width * im.height <= 16000000 and not getattr(im, "is_animated", False),
                "expected a still under 16 MP",
            )
            return im.convert("RGBA")

    left, right = load(a.before), load(a.after)
    require(left.size == right.size, "screenshot size mismatch")
    diff = ImageChops.difference(left, right)
    bands = diff.split()
    mask = bands[0]
    for b in bands[1:]:
        mask = ImageChops.lighter(mask, b)
    count = sum(mask.histogram()[a.tolerance + 1 :])
    if a.output:
        with a.output.open("xb") as f:
            mask.save(f, "PNG")
    fraction = count / (left.width * left.height)
    return dict(
        changed_pixels=count,
        fraction=fraction,
        maximum=mask.getextrema()[1],
        ok=fraction <= a.fraction,
    )


def mobile(a):
    require(shutil.which(a.platform == "android" and "adb" or "xcrun"), "missing device CLI")
    if a.platform == "android":
        cmd = ["adb", "-s", a.device, "exec-out", "screencap", "-p"]
        data = subprocess.check_output(cmd, timeout=30)
    else:
        require(not a.device.startswith("-"), "invalid simulator id")
        with tempfile.TemporaryDirectory() as tmp:
            image = Path(tmp) / "screenshot.png"
            subprocess.run(
                ["xcrun", "simctl", "io", a.device, "screenshot", "--type=png", image],
                check=True,
                timeout=30,
            )
            data = image.read_bytes()
    require(data.startswith(b"\x89PNG\r\n\x1a\n"), "device did not return a PNG")
    with a.output.open("xb") as f:
        f.write(data)
    return dict(file=str(a.output), bytes=len(data))


def heap(a):
    import os

    cmd = a.command
    if cmd[:1] == ["--"]:
        cmd = cmd[1:]
    require(sys.platform == "linux" and cmd, "expected a trusted Linux command after --")
    require(0 < a.timeout <= 600, "invalid timeout")
    if a.engine == "jemalloc":
        env = dict(
            os.environ,
            LD_PRELOAD="libjemalloc.so.2",
            MALLOC_CONF="stats_print:true,stats_print_opts:J,tcache:false",
        )
        proc = subprocess.run(cmd, env=env, capture_output=True, timeout=a.timeout)
        raw = proc.stderr.decode(errors="replace")
        offset = raw.rfind('{"jemalloc":')
        require(
            offset >= 0,
            "missing jemalloc stats, check libjemalloc.so.2 and dynamic linking",
        )
        data = json.JSONDecoder().raw_decode(raw[offset:])[0]["jemalloc"]
        stats = data["stats"]
        arenas = data["stats.arenas"]
        groups = (
            [arenas["merged"]]
            if "merged" in arenas
            else [v for k, v in arenas.items() if k.isdecimal()]
        )
        return dict(
            ok=proc.returncode == 0,
            exit=proc.returncode,
            allocated_bytes=stats["allocated"],
            resident_bytes=stats["resident"],
            requests=sum(arena[k]["nrequests"] for arena in groups for k in ("small", "large")),
        )
    library = subprocess.check_output(
        ["cc", "-print-file-name=liblsan.so"], text=True, timeout=10
    ).strip()
    require(Path(library).is_absolute() and Path(library).is_file(), "missing liblsan")
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp) / "leaks"
        env = dict(
            os.environ,
            LD_PRELOAD=library,
            LSAN_OPTIONS=f"exitcode=97:log_path={base}:detect_leaks=1",
        )
        proc = subprocess.run(cmd, env=env, capture_output=True, timeout=a.timeout)
        logs = "\n".join(f.read_text(errors="replace") for f in Path(tmp).glob("leaks.*"))
        matches = re.findall(
            r"SUMMARY: (?:Leak|Address)Sanitizer: (\d+) byte\(s\) leaked in (\d+)", logs
        )
        return dict(
            exit=proc.returncode,
            reported_bytes=sum(int(b) for b, n in matches),
            reported_allocations=sum(int(n) for b, n in matches),
            diagnostic=logs[-1600:],
            stderr=proc.stderr.decode(errors="replace")[-512:],
            ok=not logs and not proc.returncode,
        )


def compat(a):
    try:
        import tomllib
    except ImportError:  # Python 3.10
        import tomli as tomllib

    installed = subprocess.check_output(["blood", "--version"], text=True, timeout=10).strip()
    actual = re.search(r"\d+\.\d+\.\d+", installed)
    require(actual, "cannot identify Blood version")
    mapping = {
        "serde_json": "std.json",
        "libc": "std.ffi",
        "anyhow": "typed fails and catch",
        "thiserror": "typed failures",
        "tokio": "review scheduling and I/O manually",
        "clap": "std.os.args plus explicit validation",
        "hashbrown": "Map / Set",
    }
    cargo = a.root / "Cargo.toml"
    deps = {}
    if cargo.exists():
        require(not cargo.is_symlink(), "linked manifest")
        for key, d in (
            tomllib.loads(cargo.read_text(encoding="utf-8")).get("dependencies", {}).items()
        ):
            package = d.get("package", key) if isinstance(d, dict) else key
            deps[key] = mapping.get(package, "manual review")
    return dict(
        compiler=installed,
        expected=a.version,
        ok=not a.version or actual[0] == a.version,
        candidates=deps,
        scope="direct Cargo dependencies, suggestions only",
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    p = sub.add_parser("reference")
    p.add_argument("root", type=Path)
    p.add_argument("query")
    p.add_argument("--limit", type=int, default=12, choices=range(1, 101), metavar="1..100")
    p = sub.add_parser("ui")
    p.add_argument("framework", choices=["react", "flutter", "compose", "rune"])
    p.add_argument("source", type=Path)
    p.add_argument("output", type=Path)
    p = sub.add_parser("visual")
    p.add_argument("before", type=Path)
    p.add_argument("after", type=Path)
    p.add_argument("--output", type=Path)
    p.add_argument("--fraction", type=float, default=0)
    p.add_argument("--tolerance", type=int, default=0)
    p = sub.add_parser("mobile")
    p.add_argument("platform", choices=["android", "ios"])
    p.add_argument("device")
    p.add_argument("output", type=Path)
    p = sub.add_parser("heap")
    p.add_argument("--engine", choices=["jemalloc", "lsan"], default="jemalloc")
    p.add_argument("--timeout", type=float, default=30)
    p.add_argument("command", nargs=argparse.REMAINDER)
    p = sub.add_parser("compat")
    p.add_argument("root", type=Path)
    p.add_argument("--version")
    a = parser.parse_args()
    result = {
        "compat": compat,
        "heap": heap,
        "ui": ui,
        "mobile": mobile,
        "visual": visual,
        "reference": reference,
    }[a.action](a)
    print(json.dumps(result, ensure_ascii=False))
    if not result.get("ok", True):
        sys.exit(1)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, ImportError, subprocess.SubprocessError) as e:
        sys.exit(f"FAIL: {e}")
