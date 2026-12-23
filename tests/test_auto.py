import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest

ROOT = Path(__file__).resolve().parents[1]
S = ROOT / "skills/blood-anything/scripts"
sys.path.insert(0, str(S))
from live_http import Server


class Auto(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.src = Path(tmp.name) / "input.rs"
        self.out = self.src.parent / "out"

    def translate(self, *args):
        return subprocess.run(
            [sys.executable, str(S / "ba.py"), "translate", self.src, self.out, *args],
            capture_output=True,
            text=True,
        )

    def test_bad(self):
        for body in [
            "todo!()",
            "loop {}",
            "square(x)",
            "x;",
            "let mut y = x; y",
            "x as i32",
            "x } fn hidden(){ 2",
        ]:
            self.src.write_text("pub fn square(x: i32) -> i32 {" + body + "}")
            result = self.translate()
            self.assertNotEqual(result.returncode, 0, body)
            self.assertFalse(self.out.exists())
            self.assertNotIn("Traceback", result.stderr)

    def test_port(self):
        self.src.write_text("pub fn f(x: i32) -> i32 { let y = x + 3 * x; return y; }")
        result = self.translate()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("(x + (3 * x))", (self.out / "port.blood").read_text())
        self.assertNotEqual(self.translate().returncode, 0)

    @unittest.skipUnless(shutil.which("blood") and shutil.which("rustc"), "native tools required")
    def test_native(self):
        shutil.copy(ROOT / "examples/translate/math.rs", self.src)
        result = self.translate("--verify")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            json.loads((self.out / "translation.json").read_text())["verified_samples"],
            128,
        )


class Upstream(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        s = self.server
        s.calls += 1
        s.wait.wait(3)
        self.send_response(200)
        self.send_header("Content-Type", "text/plain")
        self.send_header("Content-Length", str(len(s.data)))
        self.end_headers()
        if self.command == "GET":
            self.wfile.write(s.data)

    do_HEAD = do_GET


class Live(unittest.TestCase):
    def serve(self, s):
        self.addCleanup(s.server_close)
        self.addCleanup(s.shutdown)
        threading.Thread(
            target=s.serve_forever, kwargs={"poll_interval": 0.02}, daemon=True
        ).start()
        return s

    def setUp(self):
        self.events = queue.Queue()
        self.orig, self.alt = [
            self.serve(ThreadingHTTPServer(("127.0.0.1", 0), Upstream)) for _ in range(2)
        ]
        for s in [self.orig, self.alt]:
            s.calls = 0
            s.wait = threading.Event()
            s.wait.set()
            s.data = b"good"
        self.proxy = self.serve(
            Server(
                0,
                self.orig.server_port,
                self.alt.server_port,
                ["/health"],
                workers=1,
                sink=self.events.put,
            )
        )
        self.addCleanup(self.alt.wait.set)

    def request(self, method="GET", path="/health", **headers):
        conn = http.client.HTTPConnection("127.0.0.1", self.proxy.server_port, timeout=2)
        try:
            conn.request(method, path, headers=headers)
            r = conn.getresponse()
            return r.status, r.read()
        finally:
            conn.close()

    def test_compare(self):
        self.assertEqual(self.request("HEAD"), (200, b""))
        self.assertEqual(self.events.get(timeout=2)["result"], "match")
        self.alt.data = b"evil"
        self.assertEqual(self.request(), (200, b"good"))
        self.assertEqual(self.events.get(timeout=2)["fields"], ["body"])

    def test_reject(self):
        for method, path, h in [
            ("POST", "/health", {}),
            ("GET", "/health?x", {}),
            ("GET", "/other", {}),
            ("GET", "/health", {"Cookie": "id=1"}),
            ("GET", "/health", {"Authorization": "x"}),
        ]:
            self.assertGreaterEqual(self.request(method, path, **h)[0], 400)
        self.assertEqual(self.orig.calls + self.alt.calls, 0)

    def test_busy(self):
        self.alt.wait.clear()
        self.assertEqual(self.request(), (200, b"good"))
        self.assertEqual(self.request(), (200, b"good"))
        self.assertEqual(self.events.get(timeout=2)["result"], "busy")
        self.alt.wait.set()
        self.assertEqual(self.events.get(timeout=2)["result"], "match")

    def test_unavailable(self):
        self.alt.shutdown()
        self.alt.server_close()
        self.assertEqual(self.request(), (200, b"good"))
        # Windows can take over two seconds to report a refused loopback connection.
        self.assertEqual(self.events.get(timeout=10)["result"], "candidate_error")

    def test_canary(self):
        self.proxy.canary_every = 2
        for expected in ["candidate", "original"]:
            self.assertEqual(self.request(), (200, b"good"))
            self.assertEqual(self.events.get(timeout=2)["served"], expected)
        self.alt.data = b"different"
        self.assertEqual(self.request(), (200, b"good"))
        self.assertTrue(self.events.get(timeout=2)["rollback"])
        self.assertEqual(self.request(), (200, b"good"))
        self.assertEqual(self.events.get(timeout=2)["result"], "disabled")
        self.assertEqual(self.alt.calls, 3)

    def test_sample(self):
        self.proxy.every = 2
        for expected in ["match", "skipped", "match"]:
            self.request()
            self.assertEqual(self.events.get(timeout=2)["result"], expected)
