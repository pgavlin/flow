"""Run with python3 -B -m unittest discover -s examples/reader/tests -p test_serve.py."""

from functools import partial
from http.client import HTTPConnection
from http.server import ThreadingHTTPServer
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from threading import Thread
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from serve import DemoHandler, TraceCollector
import json


class QuietHandler(DemoHandler):
    def log_message(self, *args):
        pass


class CollectorTests(unittest.TestCase):
    def test_collection_validation_and_quota(self):
        with TemporaryDirectory() as directory:
            path = Path(directory) / "trace.jsonl"
            collector = TraceCollector(path, 1024)
            server = ThreadingHTTPServer(("127.0.0.1", 0), partial(
                QuietHandler, directory=directory, trace_collector=collector))
            thread = Thread(target=server.serve_forever, daemon=True)
            thread.start()
            client = HTTPConnection(*server.server_address, timeout=5)
            batch = {"session": "test", "events": [{"ph": "B", "name": "flow.reader.paint", "ts": 12}]}
            def post(body, headers=None):
                client.request("POST", "/__trace", body, headers or {"Content-Type": "application/json"})
                response = client.getresponse()
                response.read()
                return response.status
            try:
                self.assertEqual(post(json.dumps(batch)), 204)
                self.assertEqual(json.loads(path.read_text()), batch)
                self.assertEqual(post("{}"), 400)
                self.assertEqual(post("{"), 400)
                self.assertEqual(post("x" * 65537), 413)
                self.assertEqual(post(json.dumps(batch), {"Content-Type": "text/plain"}), 415)
                self.assertEqual(post(json.dumps(batch), {"Content-Type": "application/json", "Origin": "https://other.test"}), 403)
                collector.max_bytes = path.stat().st_size
                self.assertEqual(post(json.dumps(batch)), 507)
                self.assertEqual(len(path.read_text().splitlines()), 1)
            finally:
                client.close()
                server.shutdown()
                server.server_close()
                thread.join()


class CacheTests(unittest.TestCase):
    def test_entry_reloads_but_versioned_assets_remain_cacheable(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "index.html").write_text("first build")
            assets = root / "pkg/0123456789abcdef"
            assets.mkdir(parents=True)
            (assets / "flow_demo_reader.js").write_text("bindings")
            (assets / "scroll-sync.mjs").write_text("policy")
            server = ThreadingHTTPServer(
                ("127.0.0.1", 0), partial(QuietHandler, directory=directory)
            )
            thread = Thread(target=server.serve_forever, daemon=True)
            thread.start()
            client = HTTPConnection(*server.server_address, timeout=5)
            try:
                for path in ("/", "/index.html", "/?build=old"):
                    client.request("GET", path, headers={
                        "If-Modified-Since": "Wed, 01 Jan 2031 00:00:00 GMT"
                    })
                    response = client.getresponse()
                    self.assertEqual(response.status, 200)
                    self.assertEqual(response.getheader("Cache-Control"), "no-store")
                    self.assertEqual(response.read(), b"first build")
                (root / "index.html").write_text("next build")
                client.request("GET", "/")
                response = client.getresponse()
                self.assertEqual(response.read(), b"next build")
                client.request("HEAD", "/pkg/0123456789abcdef/flow_demo_reader.js")
                response = client.getresponse()
                self.assertEqual(response.status, 200)
                self.assertIn("immutable", response.getheader("Cache-Control"))
                response.read()
                client.request("GET", "/pkg/0123456789abcdef/scroll-sync.mjs")
                response = client.getresponse()
                self.assertEqual(response.status, 200)
                self.assertIn("immutable", response.getheader("Cache-Control"))
                self.assertEqual(response.read(), b"policy")
                client.request("GET", "/pkg/0123456789abcdef/flow_demo_reader_bg.wasm")
                response = client.getresponse()
                self.assertEqual(response.status, 404)
                self.assertEqual(response.getheader("Cache-Control"), "no-store")
                response.read()
            finally:
                client.close()
                server.shutdown()
                server.server_close()
                thread.join()
