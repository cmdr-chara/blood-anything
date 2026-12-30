"""Convert a small stateful React component to Blood desktop and WebAssembly."""

import argparse
import base64
import html
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
from ba import BLOOD_VERSION, package_manifest, require, write, digest
from syntax_tree import parser, field, text


def match(pattern, node):
    m = re.fullmatch(pattern, text(node), re.S)
    require(m, f"line {node.start_point[0] + 1}: unsupported {node.type}")
    return m.groups()


def inspect(source):
    tree = parser("tsx").parse(source).root_node
    require(not tree.has_error, "invalid JSX")
    items = list(tree.named_children)
    if items and items[0].type == "import_statement":
        match(
            r"""import\s+(?:React\s*,\s*)?\{\s*useState\s*\}\s*from\s*["']react["'];?""",
            items.pop(0),
        )
    require(
        len(items) == 1 and items[0].type == "export_statement", "expected one default component"
    )
    fn = field(items[0], "declaration")
    require(
        fn
        and fn.type == "function_declaration"
        and re.match(r"export\s+default\s+function\s+", text(items[0]))
        and text(field(fn, "parameters")) == "()",
        "expected a default function without props",
    )
    statements = field(fn, "body").named_children
    require(
        len(statements) >= 2 and statements[-1].type == "return_statement",
        "expected state and return",
    )
    fields = {}
    setters = {}
    for n in statements[:-1]:
        name, setter, initial = match(
            r"const\s+\[\s*([a-z]\w*)\s*,\s*([a-zA-Z]\w*)\s*\]\s*=\s*useState\(\s*(-?[0-9]{1,8})\s*\)\s*;?",
            n,
        )
        require(
            name != setter and all(x not in fields and x not in setters for x in (name, setter)),
            "duplicate binding",
        )
        fields[name] = int(initial)
        setters[setter] = name
    require(len(statements[-1].named_children) == 1, "expected JSX after return")
    body = statements[-1].named_children[0]
    while body.type == "parenthesized_expression":
        body = body.named_children[0]
    actions = []
    flat = []

    def visit(n, depth):
        require(
            n.type == "jsx_element" and depth < 16 and len(flat) < 256,
            "unsupported JSX or layout too deep",
        )
        first, *kids, last = n.named_children
        tag = text(field(first, "name"))
        require(
            tag == text(field(last, "name"))
            and tag in ("main", "section", "div", "h1", "h2", "p", "span", "output", "button"),
            "unsupported element " + tag,
        )
        attrs = first.named_children[1:]
        item = dict(id=len(flat), tag=tag, children=[])
        flat.append(item)
        if tag in ("main", "section", "div"):
            require(
                not attrs
                or len(attrs) == 1
                and text(attrs[0]) in ('className="row"', 'className="column"'),
                "expected row or column",
            )
            item["axis"] = "row" if attrs and text(attrs[0]) == 'className="row"' else "col"
            item["children"] = [visit(c, depth + 1) for c in kids if text(c).strip()]
            require(item["children"], "empty container")
        else:
            if tag == "button":
                require(len(attrs) == 1, "button requires one click handler")
                setter, expr = match(
                    r"onClick\s*=\s*\{\s*\(\s*\)\s*=>\s*([A-Za-z]\w*)\(\s*([^()]+?)\s*\)\s*\}",
                    attrs[0],
                )
                require(setter in setters, "unknown state setter")
                key = setters[setter]
                m = re.fullmatch(re.escape(key) + r"\s*([+-])\s*(\d{1,8})", expr)
                require(
                    m or re.fullmatch(r"-?\d{1,8}", expr), "expected integer reset or increment"
                )
                action = dict(field=key, delta=bool(m), value=int(m[1] + m[2] if m else expr))
                item["action"] = len(actions)
                actions.append(action)
            else:
                require(not attrs, "unsupported attribute")
            parts = []
            for child in kids:
                if child.type == "jsx_expression":
                    (key,) = match(r"\{\s*([a-z]\w*)\s*\}", child)
                    require(key in fields and tag != "button", "unsupported interpolation")
                    parts.append(dict(field=key))
                else:
                    value = text(child)
                    require(
                        child.type == "jsx_text"
                        and value.isprintable()
                        and not any(c in value for c in '$\\"&'),
                        "expected plain single-line text",
                    )
                    parts.append(dict(literal=value))
            require(parts, "empty label")
            item["parts"] = parts
        return item

    view = visit(body, 0)
    require(actions and "axis" in view, "expected a container with interactive buttons")
    return dict(fields=fields, actions=actions, view=view)


def transitions(model, web):
    chunks = ["namespace counter"]
    for i, a in enumerate(model["actions"]):
        value = a["value"]
        expr = str(value)
        if a["delta"]:
            expr = "current " + ("+" if value >= 0 else "-") + " " + str(abs(value))
        if web:
            chunks.append(f'@export("step{i}")')
        chunks.append(f"pub fn step{i}(current: i32) -> i32 {{ {expr} }}")
    return "\n".join(chunks) + "\n"


def desktop(model):
    names = {k: f"n{i}" for i, k in enumerate(model["fields"])}
    state = "\n".join(f"    {names[k]}: i32 = {v}" for k, v in model["fields"].items())
    variants = []
    arms = []
    for i, a in enumerate(model["actions"]):
        variants.append(f"Tap{i}")
        key = "s." + names[a["field"]]
        arms.append(f"        Msg.Tap{i} => {key} = step{i}({key})")

    def draw(item, indent):
        k = '"node' + str(item["id"]) + '"'
        if "axis" in item:
            children = "\n".join(draw(c, indent + "    ") for c in item["children"])
            style = ", style: panel" if item["id"] == 0 else ""
            return (
                indent
                + f"v.{item['axis']}({k}, ui.Box {{ gap: 12.0{style} }}) {{ mut v =>\n"
                + children
                + "\n"
                + indent
                + "}"
            )
        label = "".join(
            p["literal"] if "literal" in p else "$" + "{s." + names[p["field"]] + "}"
            for p in item["parts"]
        )
        if "action" in item:
            return indent + f'v.button({k}, "{label}", Msg.Tap{item["action"]})'
        size = {"h1": 26, "h2": 20, "output": 36}.get(item["tag"], 16)
        return (
            indent
            + f'v.text({k}, "{label}", v.style(ui.Style {{ font: ui.Font.sized({size}.0, ui.FACE_SEMIBOLD) }}))'
        )

    return (
        transitions(model, False)
        + """
@derive(Copy, Eq) pub enum Msg { """
        + ", ".join(variants)
        + """ }
@derive(Copy) pub struct State {
"""
        + state
        + """
}
fn draw(s: State, mut v: ui.View<Msg>) {
    let panel = v.style(ui.Style { pad: ui.Insets.all(24.0) })
"""
        + draw(model["view"], "    ")
        + """
}
fn on(mut s: State, move msg: Msg, mut _cmds: ui.Cmds<Msg>) {
    match move msg {
"""
        + ",\n".join(arms)
        + """
    }
}
pub fn main() -> u8 {
    provide { ui.WindowHost } {
        ui.app.run("Workspace", 480.0, 620.0, State {}, draw, on)
    }
}
"""
    )


def page(model, wasm):
    def element(item):
        tag = item["tag"]
        if "axis" in item:
            body = "".join(map(element, item["children"]))
            attr = f' class="{item["axis"]}"'
        else:
            body = "".join(
                html.escape(p["literal"])
                if "literal" in p
                else f'<span data-state="{p["field"]}"></span>'
                for p in item["parts"]
            )
            attr = f' data-step="{item["action"]}"' if "action" in item else ""
        return f"<{tag}{attr}>{body}</{tag}>"

    return (
        """<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Workspace</title><style>
*{box-sizing:border-box}body{margin:0;min-height:100vh;display:grid;place-items:center;background:#111119;color:#faf7f5;font:17px system-ui;padding:20px}
.col,.row{display:flex;gap:14px}.col{flex-direction:column}.row{flex-wrap:wrap}
body>main,body>div,body>section{width:min(100%,450px);padding:26px;border:1px solid #433543;border-radius:22px;background:#1f1b25}
section{padding:18px 0;border-top:1px solid #433543}h1,h2,p{margin:0}h1{font-size:30px;letter-spacing:-1px}h2{font-size:19px}p{color:#d8b8b8}output{font-size:46px;font-weight:650;font-variant-numeric:tabular-nums}
button{color:#241014;background:#ff958c;border:0;border-radius:12px;min-height:48px;flex:auto;padding:10px 16px;font:inherit;font-weight:650;cursor:pointer}button:active{background:#ffb6a8}button:focus-visible{outline:3px solid white}
</style><body>"""
        + element(model["view"])
        + """
<script>
const values="""
        + json.dumps(model["fields"])
        + """;
const keys="""
        + json.dumps([a["field"] for a in model["actions"]])
        + """;
const bytes=Uint8Array.from(atob('"""
        + base64.b64encode(wasm).decode()
        + """'),c=>c.charCodeAt(0));
function paint(){for(const el of document.querySelectorAll('[data-state]'))el.textContent=values[el.dataset.state]}
WebAssembly.instantiate(bytes,{}).then(({instance})=>{
 const api=instance.exports;
 if(api.__wasm_call_ctors)api.__wasm_call_ctors();
 for(const button of document.querySelectorAll('button')){
  const index=button.dataset.step,key=keys[index];
  button.onclick=()=>{values[key]=api['step'+index](values[key]);paint()};
 }
 paint();document.body.dataset.ready="yes";
}).catch(e=>{document.body.dataset.ready="failed";throw e});
</script></body></html>"""
    )


def build_linux_ui(native, run):
    # In 0.0.23 the Linux UI emits inline assembly for its optional libraries,
    # which Clang rejects in external packages (anomalyco/blood#6534).
    # Build the example in the official release workspace with its local UI.
    release = "c3b7430d145ebedb7248e0b92a86780d14c8c211"
    root = native.parent.parent / "blood-src"
    subprocess.run(
        ["git", "clone", "--quiet", "--depth=1", "--branch", f"v{BLOOD_VERSION}",
         "--no-checkout", "https://github.com/anomalyco/blood.git", root],
        check=True, timeout=180,
    )
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True)
    require(head.strip() == release, "unexpected Blood release commit")
    subprocess.run(["git", "checkout", "--quiet", "--detach", release],
                   cwd=root, check=True, timeout=120)
    example = root / "apps" / "counter"
    example.mkdir()
    shutil.copyfile(native / "app.blood", example / "app.blood")
    # Toolchain selection belongs to the workspace. Callback grants apply
    # only to external packages.
    (example / "package.blood").write_text("""Package {
    name: "counter"
    entry: "counter.main"
    deps: [
        Dep { name: "ui", allow_ffi: true },
        Dep { name: "ui.app", allow_ffi: true }
    ]
}
""")
    run(root, "build", "counter.main", "--release", "-o", native / "app")


def generate(source, target, build_desktop, build_web, mobile=False):
    require(source.is_file() and source.stat().st_size <= 262144, "expected JSX up to 256 KiB")
    require(not target.exists() and not target.is_symlink(), "target exists")
    raw = source.read_bytes()
    model = inspect(raw)
    # Keep compiler caches outside the checkout, even when output is staged
    # alongside a relative target inside the repository.
    with (tempfile.TemporaryDirectory(dir=target.parent) as tmp,
          tempfile.TemporaryDirectory(prefix="ba-app-db-") as db):
        stage = Path(tmp).resolve() / "app"
        native = stage / "desktop"
        native.mkdir(parents=True)
        web = stage / "web"
        web.mkdir()
        desktop_fields = """    entry: "counter.main"
    deps: [
        Dep { name: "ui", source: .Blood, allow_ffi: true, allow_callbacks: ["blood_ui_live_relayout_cb"] },
        Dep { name: "ui.app", source: .Blood, allow_ffi: true }
    ]
"""
        (native / "package.blood").write_text(package_manifest("counter", desktop_fields))
        (native / "app.blood").write_text(desktop(model), encoding="utf-8")
        symbols = json.dumps(["step" + str(i) for i in range(len(model["actions"]))])
        (web / "package.blood").write_text(
            package_manifest("counter", f"    ffi: .Some {{ value: Ffi {{ symbols: {symbols} }} }}\n")
        )
        (web / "logic.blood").write_text(transitions(model, True))

        def run(folder, *cmd):
            # Blood 0.0.23 otherwise keeps a global store per temporary package.
            result = subprocess.run(
                ["blood", *cmd], cwd=folder, capture_output=True, timeout=420,
                env={**os.environ, "BLOOD_DB": str(Path(db).resolve() / (folder.name + ".db"))},
            )
            require(
                result.returncode == 0,
                (result.stdout + result.stderr).decode(errors="replace")[-2400:],
            )

        if build_web:
            run(
                web,
                "build",
                "counter",
                "--target",
                "wasm32-unknown-unknown",
                "--release",
                "--emit",
                "cdylib",
                "-o",
                "logic.wasm",
            )
            (web / "index.html").write_text(
                page(model, (web / "logic.wasm").read_bytes()), encoding="utf-8"
            )
        if mobile:
            for platform in ("android", "ios"):
                app = stage / platform
                shutil.copytree(Path(__file__).parent / "mobile" / platform, app)
                dest = app / "assets" if platform == "android" else app
                dest.mkdir(exist_ok=True)
                shutil.copyfile(web / "index.html", dest / "index.html")
                (app / ".gitignore").write_text("build/\n")
        if build_desktop:
            run(native, "pkg", "lock")
            run(native, "check")
            try:
                run(native, "build", "--release", "-o", "app")
            except ValueError as error:
                if (sys.platform != "linux" or "UI_LINUX_DEP_LIB" not in str(error)
                        or "GNU-style inline assembly is disabled" not in str(error)):
                    raise
                build_linux_ui(native, run)
        for d in (native, web):
            if (d / ".blood").is_dir():
                shutil.rmtree(d / ".blood")
        info = dict(
            mobile_hosts=mobile,
            source_sha256=digest(raw),
            desktop_built=build_desktop,
            web_built=build_web,
            model=model,
        )
        write(stage / "app.json", info)
        require(not target.exists() and not target.is_symlink(), "target changed")
        stage.rename(target)
    return info


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("source", type=Path)
    p.add_argument("target", type=Path)
    p.add_argument("--desktop", action="store_true")
    p.add_argument("--web", action="store_true")
    p.add_argument("--mobile", action="store_true")
    a = p.parse_args()
    info = generate(a.source, a.target, a.desktop, a.web or a.mobile, a.mobile)
    del info["model"]
    print(json.dumps(info))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, RecursionError, subprocess.SubprocessError) as e:
        sys.exit(f"FAIL: {e}")
