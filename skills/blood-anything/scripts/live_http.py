"""Loopback HTTP differential proxy for explicitly approved side-effect-free reads."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from http.client import HTTPConnection, HTTPException
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import itertools
import json
import re
import threading
import time

MAX_BYTES = 2 * 1024 * 1024


@dataclass
class Reply:
    status: int
    content_type: str
    body: bytes
    length: str
    ms: float


def fetch(port, method, path, timeout):
    conn = HTTPConnection("127.0.0.1", port, timeout=timeout)
    start = time.monotonic()
    try:
        conn.request(method, path, headers={"Connection": "close", "Accept": "*/*"})
        resp = conn.getresponse()
        size = resp.getheader("Content-Length")
        if size is not None and (not size.isdecimal() or len(size) > 12):
            raise ValueError("invalid length")
        if resp.getheader("Content-Encoding", "identity") != "identity":
            raise ValueError("encoded responses unsupported")
        content_type = resp.getheader("Content-Type", "")
        if not content_type.isprintable():
            raise ValueError("invalid Content-Type")
        body = resp.read(MAX_BYTES + 1)
        if len(body) > MAX_BYTES or (
            method == "GET" and size and resp.status not in (204, 304) and len(body) != int(size)
        ):
            raise ValueError("oversize or incomplete response")
        return Reply(
            resp.status,
            content_type,
            body,
            size if method == "HEAD" else str(len(body)),
            round((time.monotonic() - start) * 1000, 3),
        )
    finally:
        conn.close()


class Server(ThreadingHTTPServer):
    daemon_threads = False

    def __init__(
        self,
        listen,
        original,
        candidate,
        paths,
        every=1,
        timeout=3.0,
        workers=4,
        sink=None,
        canary_every=0,
    ):
        if not (
            0 <= listen <= 65535
            and 1 <= original <= 65535
            and 1 <= candidate <= 65535
            and len({listen, original, candidate}) == 3
        ):
            raise ValueError("choose distinct loopback ports")
        if not paths or any(not re.fullmatch(r"/[a-zA-Z0-9_/-]*", x) or "//" in x for x in paths):
            raise ValueError("supply exact plain paths without queries or traversal")
        if not (1 <= workers <= 32 and every >= 1 and 0.01 <= timeout <= 60):
            raise ValueError("invalid limits")
        if canary_every < 0 or (canary_every and every != 1):
            raise ValueError("canary requires every=1 and a positive interval")
        self.canary_every = canary_every
        self.rolled_back = threading.Event()
        self.original = original
        self.candidate = candidate
        self.paths = set(paths)
        self.every = every
        self.deadline = timeout
        self.sink = sink or (lambda event: print(json.dumps(event), flush=True))
        self.sequence = itertools.count(1)
        self.slots = threading.BoundedSemaphore(workers)
        self.pool = ThreadPoolExecutor(max_workers=workers)
        super().__init__(("127.0.0.1", listen), Handler)
        if self.server_port in (original, candidate):
            self.server_close()
            raise ValueError("loopback port collision")

    def compare(self, event, method, path, original):
        try:
            candidate = fetch(self.candidate, method, path, self.deadline)
            fields = [
                k
                for k in ("status", "body", "content_type", "length")
                if getattr(original, k) != getattr(candidate, k)
            ]
            event.update(
                result="mismatch" if fields else "match",
                fields=fields,
                candidate_ms=candidate.ms,
                candidate_status=candidate.status,
            )
        except (HTTPException, OSError, ValueError) as e:
            event.update(result="candidate_error", error=type(e).__name__)
        finally:
            self.slots.release()
        if self.canary_every:
            if event["result"] != "match":
                self.rolled_back.set()
            event["rollback"] = self.rolled_back.is_set()
            serve = not event["rollback"] and (event["id"] - 1) % self.canary_every == 0
            event["served"] = "candidate" if serve else "original"
            self.sink(event)
            return candidate if serve else original
        self.sink(event)

    def server_close(self):
        super().server_close()
        self.pool.shutdown(wait=True)


class Handler(BaseHTTPRequestHandler):
    def setup(self):
        super().setup()
        self.connection.settimeout(5)

    def log_message(self, *args):
        pass

    def do_GET(self):
        s = self.server
        if self.headers.get_all("Host") != [f"127.0.0.1:{s.server_port}"]:
            return self.send_error(403)
        if self.path not in s.paths or self.requestline.split()[1] != self.path:
            return self.send_error(404)
        if any(
            k in self.headers
            for k in (
                "Cookie",
                "Authorization",
                "Proxy-Authorization",
                "Transfer-Encoding",
                "Content-Length",
                "Origin",
                "Upgrade",
            )
        ):
            return self.send_error(400)
        seq = next(s.sequence)
        event = dict(id=seq, method=self.command)
        try:
            original = fetch(s.original, self.command, self.path, s.deadline)
        except (OSError, ValueError, HTTPException) as e:
            s.sink(dict(event, result="original_error", error=type(e).__name__))
            return self.send_error(502)
        event.update(original_status=original.status, original_ms=original.ms)
        if s.canary_every:
            if s.rolled_back.is_set():
                s.sink(dict(event, result="disabled", served="original", rollback=True))
            elif s.slots.acquire(blocking=False):
                original = s.compare(event, self.command, self.path, original)
            else:
                s.sink(dict(event, result="busy", served="original"))
        elif (seq - 1) % s.every:
            s.sink(dict(event, result="skipped"))
        elif s.slots.acquire(blocking=False):
            s.pool.submit(s.compare, event, self.command, self.path, original)
        else:
            s.sink(dict(event, result="busy"))
        self.send_response(original.status)
        if original.content_type:
            self.send_header("Content-Type", original.content_type)
        if original.length is not None and original.status not in (204, 304):
            self.send_header("Content-Length", original.length)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Security-Policy", "default-src 'none'; sandbox")
        self.end_headers()
        if self.command == "GET":
            self.wfile.write(original.body)

    do_HEAD = do_GET

    def reject(self):
        self.send_error(405)

    do_POST = do_DELETE = do_PATCH = do_PUT = do_OPTIONS = reject


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--listen", type=int, default=8090)
    p.add_argument("--original", type=int, required=True)
    p.add_argument("--candidate", type=int, required=True)
    p.add_argument("--path", action="append", required=True)
    p.add_argument("--canary-every", type=int, default=0)
    p.add_argument("--every", type=int, default=1)
    p.add_argument("--timeout", type=float, default=3)
    p.add_argument("--workers", type=int, default=4)
    a = p.parse_args()
    try:
        with Server(
            a.listen,
            a.original,
            a.candidate,
            a.path,
            a.every,
            a.timeout,
            a.workers,
            canary_every=a.canary_every,
        ) as server:
            print(json.dumps({"listening": server.server_port}), flush=True)
            server.serve_forever()
    except KeyboardInterrupt:
        pass
    except (OSError, ValueError) as e:
        p.error(str(e))


if __name__ == "__main__":
    main()
