import importlib.util
import json
import shutil
import os
import sys
from pathlib import Path
import tempfile
import unittest
from contextlib import asynccontextmanager

try:
    from mcp import ClientSession, StdioServerParameters
    from mcp.client.stdio import stdio_client
except ImportError:
    ClientSession = None

BA = Path(__file__).resolve().parents[1] / "skills/blood-anything/scripts/ba.py"


@unittest.skipIf(ClientSession is None, "optional MCP SDK missing")
class MCP(unittest.IsolatedAsyncioTestCase):
    @asynccontextmanager
    async def session(self, *flags):
        with tempfile.TemporaryDirectory() as name:
            cmd = StdioServerParameters(
                command=sys.executable,
                env={
                    k: os.environ[k]
                    for k in ("PATH", "LD_LIBRARY_PATH", "BLOOD_CC", "BLOOD_NO_VERDICT_CACHE")
                    if k in os.environ
                },
                args=[str(BA), "mcp", name, *flags],
            )
            async with stdio_client(cmd) as pipes, ClientSession(*pipes) as session:
                await session.initialize()
                yield session, Path(name)

    async def test_default(self):
        async with self.session() as (s, root):
            (root / "main.blood").touch()
            self.assertEqual(
                {t.name for t in (await s.list_tools()).tools},
                {
                    "scan",
                    "plan",
                    "analyze",
                    "projects",
                    "doctor",
                    "workspace_plan",
                    "function_plan",
                    "map",
                    "obligations",
                    "cases",
                    "log",
                    "report",
                    "contract",
                    "worth_it",
                    "app_inspect",
                },
            )
            self.assertEqual((await s.call_tool("scan")).structuredContent, {"blood": 1})
            self.assertTrue((await s.call_tool("function_plan", {"source": "file.c"})).isError)
            self.assertEqual((await s.call_tool("analyze")).structuredContent["count"], 1)
            self.assertTrue((await s.call_tool("gate")).isError)
            self.assertGreater(len((await s.list_resources()).resources), 10)
            r = await s.read_resource("skill://blood-anything/SKILL.md")
            self.assertIn("Blood Anything", r.contents[0].text)
            uri = "skill://blood-anything/references/idioms.md"
            guide = (await s.read_resource(uri)).contents[0].text
            for project in ("crypt", "casket", "bpack"):
                self.assertIn(f"github.com/anomalyco/{project}/blob/", guide)
            prompt = await s.get_prompt("migrate", {"unit": "parser"})
            self.assertIn(uri, prompt.messages[0].content.text)

    async def test_write_only(self):
        async with self.session("--allow-write") as (s, root):
            self.assertNotIn("record", {t.name for t in (await s.list_tools()).tools})
            (root / "f.rs").write_text("pub fn twice(a: i32) -> i32 { a * 2 }")
            for bad in ["../bad", "/tmp/bad", ".git/config"]:
                self.assertTrue(
                    (await s.call_tool("bridge", {"source": "f.rs", "target": bad})).isError
                )
            ret = await s.call_tool("bridge", {"source": "f.rs", "target": "port"})
            self.assertTrue(ret.structuredContent["needs_port"])
            self.assertTrue((root / "port/bindings.rs").is_file())
            result = await s.call_tool("translate", {"source": "f.rs", "target": "auto"})
            self.assertFalse(result.isError, result)
            self.assertNotIn("TODO", (root / "auto/port.blood").read_text())

    async def test_replay(self):
        async with self.session("--allow-write", "--allow-run") as (s, root):
            self.assertTrue(
                {
                    "translate_verify",
                    "verify_port",
                    "seal_verification",
                    "app_build",
                    "workspace_build",
                }
                <= {t.name for t in (await s.list_tools()).tools}
            )
            self.assertFalse((await s.call_tool("init")).isError)
            self.assertEqual((await s.call_tool("plan")).structuredContent["units"], {"example": 2})
            plan = root / ".blood-anything/plan.json"
            data = json.loads(plan.read_text())
            for key in ["original", "blood"]:
                data["units"]["example"][key] = [sys.executable, key + ".py"]
                (root / (key + ".py")).write_text("print(42)")
            plan.write_text(json.dumps(data))
            for tool in ["record", "diff", "bench", "gate"]:
                result = await s.call_tool(tool, {"runs": 2} if tool == "bench" else {})
                self.assertFalse(result.isError, result)
            for tool in ["contract", "drift", "enable", "disable", "fuzz"]:
                result = await s.call_tool(
                    tool,
                    {"unit": "example", **({"count": 2} if tool == "fuzz" else {})},
                )
                self.assertFalse(result.isError, result)
            measured = await s.call_tool("hotspots", {"unit": "example"})
            self.assertFalse(measured.isError, measured)
            (root / "blood.py").write_text("print(43)")
            self.assertTrue((await s.call_tool("gate")).isError)

    @unittest.skipUnless(
        shutil.which("blood") and sys.platform == "linux", "requires Blood on Linux"
    )
    async def test_native_mcp(self):
        async with self.session("--allow-write", "--allow-run") as (s, root):
            (root / "calc.blood").write_text("namespace calc\npub fn answer() -> u64 { 42 }\n")
            ret = await s.call_tool("bridge", {"source": "calc.blood", "target": "output"})
            self.assertFalse(ret.isError, ret)
            (root / "output/BloodBridge.cs").unlink()
            ret = await s.call_tool("bridge_regenerate", {"target": "output"})
            self.assertFalse(ret.isError, ret)
            self.assertTrue((root / "output/BloodBridge.cs").is_file())
            ret = await s.call_tool("bridge_build", {"target": "output"})
            self.assertFalse(ret.isError, ret)
            for path in ["bridge.h", "libba_bridge.a", "libba_bridge.so"]:
                self.assertTrue((root / "output" / path).is_file())

    @unittest.skipUnless(shutil.which("blood") and shutil.which("ruby")
                         and importlib.util.find_spec("tree_sitter_ruby")
                         and importlib.util.find_spec("tree_sitter_python"), "Ruby, Blood, grammars")
    async def test_function_port(self):
        async with self.session("--allow-write", "--allow-run") as (s, root):
            (root / "size.rb").write_text("def width(s, n); s.length + n; end\n")
            (root / "rows").write_text('[["é",2],["🍁",3]]')
            original = "def width(s, n): return len(s) + n\n"
            (root / "caller.py").write_text(original)
            source = {"source": "size.rb", "function": "width", "types": "str,i64->i64"}
            result = await s.call_tool("function_plan", source)
            self.assertFalse(result.isError, result)
            self.assertEqual(result.structuredContent["functions"][0]["decision"], "automatic")
            result = await s.call_tool("function_convert", {**source, "cases": "rows", "target": "out"})
            self.assertFalse(result.isError, result)
            self.assertEqual(result.structuredContent["matched"], 2)
            caller = {"source": "caller.py", "function": "width", "cases": "rows"}
            result = await s.call_tool("function_compare", {**caller, "against": "out"})
            self.assertFalse(result.isError, result)
            result = await s.call_tool("caller_activate", {**caller, "worker": "out", "shadow": True})
            self.assertFalse(result.isError, result)
            self.assertIn("_ba_worker", (root / "caller.py").read_text())
            result = await s.call_tool("caller_restore", {"source": "caller.py"})
            self.assertFalse(result.isError, result)
            self.assertEqual((root / "caller.py").read_text(), original)
            self.assertTrue((await s.call_tool("caller_restore", {"source": "../bad.py"})).isError)

    @unittest.skipUnless(shutil.which("blood") and shutil.which("rustc"), "native tools required")
    async def test_translation(self):
        async with self.session("--allow-write", "--allow-run") as (s, root):
            (root / "calc.rs").write_text("pub fn twice(x: i32) -> i32 { x + x }")
            ret = await s.call_tool(
                "translate_verify",
                {"source": "calc.rs", "target": "verified", "count": 8},
            )
            self.assertFalse(ret.isError, ret)
            self.assertEqual(ret.structuredContent["verified_samples"], 8)
            result = await s.call_tool(
                "verify_port", {"port": "verified", "action": "infer", "output": "draft.json"}
            )
            self.assertFalse(result.isError, result)
            seal = await s.call_tool(
                "seal_verification",
                {
                    "action": "approve",
                    "source": "draft.json",
                    "sha256": result.structuredContent["sha256"],
                    "target": "approved.lock",
                },
            )
            self.assertFalse(seal.isError, seal)
            result = await s.call_tool(
                "verify_port",
                {"port": "verified", "contracts": "approved.lock", "output": "evidence"},
            )
            self.assertFalse(result.isError, result)
            self.assertEqual(result.structuredContent["baseline"]["executed"], 1)
            self.assertTrue((root / "evidence/junit.xml").exists())
            self.assertTrue((await s.call_tool("verify_port", {"port": "../outside"})).isError)

    @unittest.skipUnless(shutil.which("blood") and shutil.which("rustc"), "native tools required")
    async def test_migrate_unit(self):
        async with self.session("--allow-write", "--allow-run") as (s, root):
            (root / "scale.rs").write_text("pub fn twice(x: i32) -> i32 { x + x }")
            result = await s.call_tool("migrate_unit", {"source": "scale.rs", "target": "verified"})
            self.assertFalse(result.isError, result)
            self.assertEqual(result.structuredContent["verified_samples"], 64)
