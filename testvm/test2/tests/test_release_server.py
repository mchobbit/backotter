"""testvm/release-server.py: what it serves of a site (docs/design/distribution.md), on 127.0.0.1.

Its options (--cut, --swap, ranges) are tested in test_backotter_get.py.
"""

import http.client
import os
import subprocess
import sys
import tempfile
import unittest

SERVER = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))), "release-server.py")
SITE = ["sh", "release/latest.json", "release/0.9.1/latest.json", "deb/dists/stable/InRelease",
        "deb/dists/stable/main/binary-amd64/by-hash/SHA256/" + "a1" * 32, "deb/pool/backotter_0.9.1_amd64.deb",
        "rpm/x86_64/repodata/repomd.xml.asc", "rpm/x86_64/backotter-0.9.1-1.x86_64.rpm"]


class Paths(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.t = t.name
        for f in [f"0.9.1/{p}" for p in SITE] + ["0.9.1/.lock", "0.9.1/deb/.hidden/a", "0.9.1/deb/-a", "outside"]:
            os.makedirs(os.path.dirname(f"{self.t}/{f}"), exist_ok=True)
            with open(f"{self.t}/{f}", "w") as h:
                h.write(f.removeprefix("0.9.1/"))
        os.symlink("0.9.1", f"{self.t}/live")
        p = subprocess.Popen([sys.executable, SERVER, f"{self.t}/live", "--log", f"{self.t}/log"], stdout=subprocess.PIPE, text=True)
        self.addCleanup(lambda: (p.terminate(), p.wait(), p.stdout.close()))
        self.port = int(p.stdout.readline())

    def get(self, path, method="GET"):
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        self.addCleanup(c.close)
        c.request(method, path)
        with c.sock.dup() as s:  # (getresponse() lets go of c's own)
            r = c.getresponse()
            self.length = r.getheader("Content-Length")
            body = r.read().decode()
            # The server logs a request after its answer and then closes the connection: once it is closed, the line is there.
            self.assertEqual(s.recv(1), b"", f"{method} {path}: more than the answer")
        return r.status, body

    def test_every_depth(self):
        for p in SITE:
            self.assertEqual(self.get("/" + p), (200, p))

    def test_nothing_else(self):
        for p in ("/", "/deb", "/deb/", "/deb/none", "/release//latest.json", "/sh/", "/../outside", "/deb/../../outside",
                  "/deb/..", "/deb/pool/../../sh", "/%2e%2e/outside", "/./sh", "/.lock", "/deb/.hidden/a", "/deb/-a", "/sh?a", "/sh%0a"):
            self.assertEqual(self.get(p)[0], 404, p)

    def test_head(self):
        """zypper begins with one, and takes a source whose server can't answer it for a bad one."""
        for p in SITE:
            self.assertEqual((self.get("/" + p, "HEAD"), self.length), ((200, ""), str(len(p))))
        for p in ("/deb/none", "/deb", "/deb/../../outside"):
            self.assertEqual(self.get(p, "HEAD"), (404, ""), p)
        self.get("/sh")
        with open(f"{self.t}/log") as f:
            self.assertEqual([x for x in f.read().splitlines() if x.startswith(("/sh ", "/deb/none "))],
                             ["/sh HEAD 200 0", "/deb/none HEAD 404 0", "/sh - 200 2"])

    def test_a_link_turned_to_another_site(self):
        """The guests' proof turns DIR from one release's site to the next while it is served."""
        os.makedirs(f"{self.t}/0.9.2/deb")
        with open(f"{self.t}/0.9.2/deb/new", "w") as f:
            f.write("new")
        self.assertEqual(self.get("/deb/new")[0], 404)
        os.symlink("0.9.2", f"{self.t}/next")
        os.replace(f"{self.t}/next", f"{self.t}/live")
        self.assertEqual(self.get("/deb/new"), (200, "new"))


if __name__ == "__main__":
    unittest.main()
