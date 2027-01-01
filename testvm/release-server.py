#!/usr/bin/env python3
"""release-server.py DIR: a release's files over http, for the tests of stick/backotter-get.sh.

    release-server.py DIR [--port N] [--cut NAME:BYTES[:TIMES]] [--no-ranges] [--swap NAME:FILE] [--log FILE]

It listens on 127.0.0.1 only and prints its port as its first line. Script: BACKOTTER_BASE=http://127.0.0.1:PORT/release
(in a guest: http://10.0.2.2:PORT/release). It serves DIR's files, in folders of any depth; each part of a path begins
with a letter or digit, so ".." and hidden files stay out.

--cut        after BYTES of the body the connection is closed, TIMES times (default 1), then no more.
--no-ranges  a request for a part gets the whole file (status 200).
--swap       NAME gets FILE's bytes.
--log        a line for each request: PATH RANGE STATUS SENT (RANGE is - when none was asked, and HEAD for a HEAD
             request, which zypper begins with; SENT in bytes).
--cut and --swap may be given more than once. Stop it by its own process id.
"""

import argparse
import http.server
import os
import re
import sys
import threading

PATH = re.compile(r"(/[A-Za-z0-9][A-Za-z0-9._-]*)+\Z")


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"  # one request a connection, so a close is a cut

    def file(self):
        """The file that is asked for; None: there is none."""
        s = self.server
        file = s.swap.get(self.path.rsplit("/", 1)[-1]) or os.path.join(s.dir, self.path[1:])
        return file if PATH.match(self.path) and os.path.isfile(file) else None

    def do_HEAD(self):
        file = self.file()
        self.send_response(200 if file else 404)
        self.send_header("Content-Length", str(os.path.getsize(file) if file else 0))
        self.end_headers()
        self.server.note(self.path, "HEAD", 200 if file else 404, 0)

    def do_GET(self):
        s = self.server
        name = self.path.rsplit("/", 1)[-1]
        asked = self.headers.get("Range")
        file = self.file()
        if not file:
            self.send_error(404)
            return s.note(self.path, asked, 404, 0)
        with open(file, "rb") as f:
            size = os.fstat(f.fileno()).st_size
            m = re.match(r"bytes=(\d+)-\Z", asked or "")
            start = int(m[1]) if m and s.ranges else 0
            if m and s.ranges and start >= size:
                self.send_response(416)
                self.send_header("Content-Range", f"bytes */{size}")
                self.send_header("Content-Length", "0")
                self.end_headers()
                return s.note(self.path, asked, 416, 0)
            status = 206 if m and s.ranges else 200
            left = size - start
            self.send_response(status)
            self.send_header("Content-Length", str(left))
            if s.ranges:
                self.send_header("Accept-Ranges", "bytes")
            if status == 206:
                self.send_header("Content-Range", f"bytes {start}-{size - 1}/{size}")
            self.end_headers()
            f.seek(start)
            left = min(left, s.take_cut(name, left))
            sent = 0
            while sent < left:
                data = f.read(min(left - sent, 1 << 16))
                try:
                    self.wfile.write(data)
                except OSError:  # the other side has gone
                    break
                sent += len(data)
        s.note(self.path, asked, status, sent)

    def log_message(self, *_):
        pass


class Server(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self, dir, port=0, cuts=(), ranges=True, swap=(), log=None):
        super().__init__(("127.0.0.1", port), Handler)
        self.dir, self.ranges, self.swap, self.log = dir, ranges, dict(swap), log
        self.cuts = {name: [bytes_, times] for name, bytes_, times in cuts}
        self.lines = []
        self.lock = threading.Lock()

    def take_cut(self, name, whole):
        with self.lock:
            cut = self.cuts.get(name)
            if not cut or cut[1] == 0:
                return whole
            cut[1] -= 1
            return cut[0]

    def note(self, path, asked, status, sent):
        line = f"{path} {asked or '-'} {status} {sent}"
        with self.lock:
            self.lines.append(line)
            if self.log:
                with open(self.log, "a") as f:
                    print(line, file=f)


def cut(text):
    m = re.match(r"([^:]+):(\d+)(?::(\d+))?\Z", text)
    if not m:
        raise argparse.ArgumentTypeError("NAME:BYTES[:TIMES]")
    return m[1], int(m[2]), int(m[3] or 1)


def swap(text):
    name, colon, file = text.partition(":")
    if not colon or not os.path.isfile(file):
        raise argparse.ArgumentTypeError("NAME:FILE, and FILE must be there")
    return name, file


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("dir")
    p.add_argument("--port", type=int, default=0)
    p.add_argument("--cut", type=cut, action="append", default=[])
    p.add_argument("--no-ranges", action="store_true")
    p.add_argument("--swap", type=swap, action="append", default=[])
    p.add_argument("--log")
    a = p.parse_args()
    if not os.path.isdir(a.dir):
        p.error(f"{a.dir}: no such folder")
    s = Server(a.dir, a.port, a.cut, not a.no_ranges, a.swap, a.log)
    print(s.server_address[1], flush=True)
    try:
        s.serve_forever()
    except KeyboardInterrupt:
        sys.exit(130)


if __name__ == "__main__":
    main()
