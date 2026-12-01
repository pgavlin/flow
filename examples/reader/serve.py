#!/usr/bin/env python3
"""Serve the built demo; never cache its entry page across rebuilds."""

import argparse
import json
from threading import Lock
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import re
from urllib.parse import urlsplit


class TraceCollector:
    """Append bounded JSONL batches outside the served directory."""
    def __init__(self, path, max_bytes):
        self.path = path
        self.max_bytes = max_bytes
        self.lock = Lock()
        path.parent.mkdir(parents=True, exist_ok=True)

    def append(self, batch):
        line = (json.dumps(batch, allow_nan=False, separators=(",", ":")) + "\n").encode()
        with self.lock:
            size = self.path.stat().st_size if self.path.exists() else 0
            if size + len(line) > self.max_bytes:
                return False
            with self.path.open("ab") as output:
                output.write(line)
        return True


class DemoHandler(SimpleHTTPRequestHandler):
    def __init__(self, *args, trace_collector=None, **kwargs):
        self.trace_collector = trace_collector
        super().__init__(*args, **kwargs)

    def do_POST(self):
        if self.path != "/__trace" or self.trace_collector is None:
            self.send_error(404)
            return
        origin = self.headers.get("Origin")
        if origin is not None and origin != "http://" + self.headers.get("Host", ""):
            self.send_error(403)
            return
        if self.headers.get_content_type() != "application/json":
            self.send_error(415)
            return
        try:
            length = int(self.headers.get("Content-Length", "0"))
            if not 0 < length <= 64 * 1024:
                self.send_error(413)
                return
            self.connection.settimeout(5)
            batch = json.loads(self.rfile.read(length))
            if (not isinstance(batch, dict) or not isinstance(batch.get("session"), str)
                    or len(batch["session"]) > 80
                    or not isinstance(batch.get("events"), list)
                    or not 0 < len(batch["events"]) <= 256
                    or any(not isinstance(event, dict) or event.get("ph") not in ("B", "E", "i")
                           or not isinstance(event.get("name"), str)
                           or len(event["name"]) > 160
                           or type(event.get("ts")) not in (int, float)
                           or not 0 <= event["ts"] <= 1e18 for event in batch["events"])):
                self.send_error(400)
                return
            accepted = self.trace_collector.append(batch)
        except (ValueError, UnicodeError):
            self.send_error(400)
            return
        except TimeoutError:
            self.send_error(408)
            return
        except OSError:
            self.send_error(500)
            return
        self.send_response(204 if accepted else 507)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def send_response(self, code, message=None):
        self.response_status = code
        super().send_response(code, message)

    def send_head(self):
        # Always send the entry page, even if two rebuilds share an HTTP-date
        # timestamp. Versioned asset URLs inside it identify the matching pair.
        if urlsplit(self.path).path in ("/", "/index.html"):
            if "If-Modified-Since" in self.headers:
                del self.headers["If-Modified-Since"]
        return super().send_head()

    def end_headers(self):
        path = urlsplit(self.path).path
        if self.response_status in (200, 304) and re.fullmatch(
            r"/pkg/[0-9a-f]{16}/(?:flow_demo_reader(?:_bg)?\.(?:js|wasm)|scroll-sync\.mjs)", path
        ):
            self.send_header("Cache-Control", "public, max-age=31536000, immutable")
        else:
            self.send_header("Cache-Control", "no-store")
        super().end_headers()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bind", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8080)
    parser.add_argument("--directory", type=Path, default=Path(__file__).parent / "target/web")
    parser.add_argument("--trace-file", type=Path, help="collect browser phase batches as JSONL")
    parser.add_argument("--trace-max-bytes", type=int, default=64 * 1024 * 1024)
    args = parser.parse_args()
    if args.trace_max_bytes <= 0:
        parser.error("--trace-max-bytes must be positive")
    if args.trace_file and args.trace_file.resolve().is_relative_to(args.directory.resolve()):
        parser.error("trace file must be outside the served directory")
    if not (args.directory / "index.html").is_file():
        parser.error("web build missing; run cargo build-web first")
    collector = TraceCollector(args.trace_file, args.trace_max_bytes) if args.trace_file else None
    handler = partial(DemoHandler, directory=str(args.directory), trace_collector=collector)
    with ThreadingHTTPServer((args.bind, args.port), handler) as server:
        print(f"Serving http://{args.bind}:{args.port}/", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    main()
