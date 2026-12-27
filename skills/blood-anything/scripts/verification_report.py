"""Bind verification receipts to the inputs, tools and verifier that produced them."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET

from ba import digest, read, require, write


def checksum(value):
    return digest(json.dumps(value, sort_keys=True).encode())


def verifier_id():
    here = Path(__file__).resolve().parent
    scripts = [here / name for name in ("ba.py", "workflow.py", "challenge.py")]
    scripts.extend(here.glob("verification*.py"))
    return checksum({path.name: digest(path.read_bytes()) for path in scripts})


def toolchain(executable):
    path = shutil.which(executable)
    require(path, f"compiler unavailable: {executable}")
    binary = Path(path).resolve()
    version = subprocess.check_output([binary, "--version"], text=True, timeout=15).strip()
    require(version.startswith("blood "), "expected a Blood compiler")
    return dict(path=str(binary), version=version, sha256=digest(binary.read_bytes()))


def identity(options, files):
    config = {}
    for key, value in vars(options).items():
        if key not in ("port", "output", "check_report", "against"):
            config[key] = digest(value.read_bytes()) if isinstance(value, Path) else value
    sources = {str(path): digest(code.encode()) for path, code in files.items()}
    compilers = [toolchain("blood")]
    if getattr(options, "against", None):
        second = toolchain(options.against)
        require(not Path(second["path"]).samefile(compilers[0]["path"]), "use a second compiler")
        compilers.append(second)
    tools = dict(python=sys.version, platform=sys.platform, compilers=compilers)
    cc = shutil.which(os.environ.get("BLOOD_CC", "clang"))
    if cc:
        tools["linker"] = subprocess.check_output([cc, "--version"], text=True, timeout=15).strip()
    harness = options.port / "verify.rs"
    if harness.exists() and not options.spec:
        for path in (harness, options.port / "bridge.json", options.port / "translation.json"):
            if path.exists():
                sources[path.name] = digest(path.read_bytes())
        command = ["rustc", "-vV"]
        metadata = options.port / "translation.json"
        if metadata.exists() and read(metadata).get("parser") == "rustc_driver":
            command = ["rustup", "run", read(metadata)["toolchain"], *command]
        tools["rustc"] = subprocess.check_output(command, text=True, timeout=15).strip()
    return dict(verifier=verifier_id(), tools=tools, sources=sources, options=config)


def junit(report):
    root = ET.Element("testsuite", name="Blood verification")

    def clean(value):
        return re.sub(r"[\x00-\x08\x0b-\x0c\x0e-\x1f\ufffe\uffff]", "", value)

    def case(group, name, reason=None, skip=False):
        test = ET.SubElement(root, "testcase", classname=group, name=clean(name))
        if reason:
            ET.SubElement(test, "skipped" if skip else "failure", message=clean(reason))

    for key in ("baseline", "against"):
        if key in report:
            result = report[key]
            if result.get("error"):
                case(key, "execution", result["error"])
            for name in result.get("tests", []):
                case(key, name, result["failures"].get(name))
    for row in report.get("mutants", []):
        label = f"{row['file']}:{row['line']}:{row['column']} {row['before']} -> {row['after']}"
        reason = row["status"] if row["status"] != "detected" else None
        case("mutation", label, reason, not report["options"]["strict"])
    if "induced" in report:
        case("calibration", "induced error", "fault missed" if report["status"] != "PASS" else None)
    if report["status"] != "PASS" and not root.findall(".//failure"):
        case("verification", "verdict", report.get("error", "verification failed"))
    root.set("tests", str(len(root)))
    root.set("failures", str(len(root.findall(".//failure"))))
    root.set("skipped", str(len(root.findall(".//skipped"))))
    ET.indent(root)
    return ET.tostring(root, encoding="utf-8", xml_declaration=True)


def badge(report):
    passed = report["status"] == "PASS"
    color, label = ("#166534", "pass") if passed else ("#991b1b", "fail")
    return f"""<svg xmlns="http://www.w3.org/2000/svg" width="154" height="24"
    role="img" aria-label="Verification: {label}">
  <rect width="154" height="24" rx="4" fill="#334155"/>
  <path d="M100 0 H150 Q154 0 154 4 V20 Q154 24 150 24 H100 Z" fill="{color}"/>
  <g font-family="sans-serif" font-size="12" text-anchor="middle" fill="white">
    <text x="50" y="16">verification</text>
    <text x="127" y="16">{label}</text>
  </g>
</svg>
"""


def publish(target, report):
    with tempfile.TemporaryDirectory(dir=target.parent) as tmp:
        stage = Path(tmp) / "receipt"
        write(stage / "report.json", report)
        (stage / "junit.xml").write_bytes(junit(report))
        (stage / "badge.svg").write_text(badge(report), encoding="utf-8")
        require(not os.path.lexists(target), "report directory exists")
        stage.rename(target)


def check(path, current):
    report = read(path / "report.json")
    saved = report.pop("checksum")
    require(saved == checksum(report), "modified report")
    require(all(report.get(key) == value for key, value in current.items()), "stale verification")
    require(report["status"] == "PASS", "failed verification")
    require(
        (path / "junit.xml").read_bytes() == junit(report)
        and (path / "badge.svg").read_text(encoding="utf-8") == badge(report),
        "changed report outputs",
    )
    return dict(status="CURRENT", checksum=saved, verifier=current["verifier"])
