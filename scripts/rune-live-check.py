#!/usr/bin/env python3
"""Run Rune's guarded live check with a private cache and a local draft feed."""

import argparse
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import threading
from uuid import uuid4


def main():
    root = Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sign-in", action="store_true", help="open a fresh Microsoft sign-in window")
    parser.add_argument("--test-group", help="exact conversation ID of the approved sentry + ask group")
    args = parser.parse_args()
    if args.test_group and not re.fullmatch(r"19:[A-Za-z0-9_-]+@thread\.v2", args.test_group):
        parser.error("--test-group must be the exact Teams group conversation ID")
    binary = root / "ui-rune/target/canary/teams-rune"
    if not os.access(binary, os.X_OK):
        parser.error(f"guarded release not found at {binary}")

    marker = f"Rune live check {datetime.now(timezone.utc):%Y-%m-%d %H:%M:%S UTC}"
    draft = {"id": uuid4().hex, "conversation": "48:notes", "title": "Guarded Rune test draft", "text": marker}
    drafts = [draft]
    outcomes = []

    class Feed(BaseHTTPRequestHandler):
        def log_message(self, *_args):
            pass

        def do_GET(self):
            if self.path != "/feed":
                self.send_error(404)
                return
            body = json.dumps({"version": 1, "source": "Local Rune test", "drafts": drafts}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_POST(self):
            if self.path != f"/feed/{draft['id']}":
                self.send_error(404)
                return
            try:
                length = int(self.headers.get("Content-Length", "0"))
                if not 0 < length <= 65536:
                    raise ValueError("invalid body length")
                body = json.loads(self.rfile.read(length))
                if not isinstance(body, dict) or body.get("status") not in ("done", "dismissed"):
                    raise ValueError("invalid outcome")
            except ValueError:
                self.send_error(400)
                return
            drafts.clear()
            outcomes.append(body)
            print(f"Local draft feed received {body['status']} for the test draft", flush=True)
            self.send_response(204)
            self.end_headers()

    with tempfile.TemporaryDirectory(prefix="teams-rune-live-check-") as scratch, HTTPServer(("127.0.0.1", 0), Feed) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        env = os.environ.copy()
        for name in ("TEAMS_NO_PERSIST", "TEAMS_OFFLINE", "TEAMS_OBSERVER", "TEAMS_RUNE_SIGN_IN"):
            env.pop(name, None)
        env.update(
            TEAMS_RUNE_LIVE="1",
            TEAMS_RUNE_LIVE_ONLY="48:notes" + (f",{args.test_group}" if args.test_group else ""),
            TEAMS_RUNE_CANARY_STATE=scratch,
            TEAMS_OPEN="48:notes",
            TEAMS_DRAFT_FEED_URL=f"http://127.0.0.1:{server.server_port}/feed",
            TEAMS_DRAFT_FEED_TOKEN="",
        )
        if args.sign_in:
            env["TEAMS_RUNE_SIGN_IN"] = "1"
        print(f"Test draft: {marker}", flush=True)
        try:
            result = subprocess.run([binary], env=env, check=False)
        finally:
            server.shutdown()
            worker.join()
        if result.returncode == 0 and not any(outcome.get("status") == "done" and outcome.get("sent_message_id") for outcome in outcomes):
            print("No successful send was reported to the test draft feed.", flush=True)
        return result.returncode


if __name__ == "__main__":
    raise SystemExit(main())
