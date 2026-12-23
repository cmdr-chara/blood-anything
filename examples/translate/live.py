"""One real Rust function, one translated Blood function and a local HTTP comparison."""

from contextlib import ExitStack
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import queue
import subprocess
import sys
import tempfile
import threading

HERE = Path(__file__).resolve().parent
S = HERE.parents[1] / "skills/blood-anything/scripts"
sys.path.insert(0, str(S))
from live_http import Server


class Endpoint(BaseHTTPRequestHandler):
    def do_GET(self):
        x, y = map(int, self.path.split("/")[2:])
        data = str(self.server.distance(x, y)).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def demo():
    with tempfile.TemporaryDirectory() as temp, ExitStack() as stack:

        def start(server):
            stack.callback(server.server_close)
            stack.callback(server.shutdown)
            threading.Thread(target=server.serve_forever, daemon=True).start()
            return server

        root = Path(temp)
        pkg = root / "generated"
        subprocess.run(
            [sys.executable, S / "ba.py", "translate", HERE / "math.rs", pkg, "--verify"],
            check=True,
        )
        host = root / "host.rs"
        host.write_text(
            (HERE / "math.rs").read_text()
            + """
fn main() {
    let v: Vec<i32> = std::env::args().skip(1).map(|s| s.parse().unwrap()).collect();
    println!("{}",distance(v[0],v[1]));
}
"""
        )
        binary = root / "host"
        subprocess.run(["rustc", host, "-o", binary], check=True)
        sys.path.insert(0, str(pkg))
        from bindings import Bridge

        lib = Bridge(
            pkg / ("libba_bridge_shared.dylib" if sys.platform == "darwin" else "libba_bridge.so")
        )
        source = start(ThreadingHTTPServer(("127.0.0.1", 0), Endpoint))
        target = start(ThreadingHTTPServer(("127.0.0.1", 0), Endpoint))
        source.distance = lambda x, y: int(subprocess.check_output([binary, str(x), str(y)]))
        target.distance = lib.distance
        path = "/distance/9/2"
        events = queue.Queue()
        proxy = start(Server(0, source.server_port, target.server_port, [path], sink=events.put))
        for expected in ["match", "mismatch"]:
            conn = HTTPConnection("127.0.0.1", proxy.server_port, timeout=5)
            conn.request("GET", path)
            response = conn.getresponse()
            body = response.read()
            conn.close()
            event = events.get(timeout=5)
            print(json.dumps(event))
            if event["result"] != expected or response.status != 200 or body != b"49":
                raise RuntimeError("unexpected HTTP comparison")
            target.distance = lambda x, y: lib.distance(x, y) + 1


if __name__ == "__main__":
    demo()
