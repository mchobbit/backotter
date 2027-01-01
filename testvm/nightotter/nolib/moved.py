"""Which guests move up: git's side of the picker.

A guest moves up when, since its newest test:
  - its own files changed: the files that its entries in the three specs name (guest/spec.json,
    stic/manifests.json, holt/spec.json) and at most SHARED_MAX guests name, or those entries
    themselves, its limits included; or
  - its newest test failed (TO-CLASS isn't a failure), and a commit since names the guest: a fix
    of bko-holt for it, say.
A change of bko-holt or of a shared tool alone moves no guest: that would be every guest.

"Since" is the commit the test ran from: git's own A..B, so a test of a newer commit isn't "since".
"""

import fnmatch
import json
import re
import subprocess

SPECS = {"guest": "testvm/test2/guest/spec.json", "stic": "testvm/test2/stic/manifests.json",
         "holt": "testvm/test2/holt/spec.json"}
SHARED_MAX = 8
LISTS = ("harness", "judge", "host")
FAILED = ("FAIL", "FLAKY-FAIL")


class Git:
    """The reads of a checkout's history, each once."""

    def __init__(self, checkout):
        self.checkout = checkout
        self._files, self._log, self._json = {}, {}, {}

    def run(self, *args):
        r = subprocess.run(["git", "-C", self.checkout, *args], capture_output=True, text=True)
        return r.stdout if r.returncode == 0 else None

    def files(self, commit):
        """The files HEAD's side changed since COMMIT ({} when COMMIT isn't known here)."""
        if commit not in self._files:
            out = self.run("diff", "--name-only", f"{commit}...HEAD")
            self._files[commit] = frozenset((out or "").split("\n")) - {""}
        return self._files[commit]

    def log(self, commit):
        """[(short, message)] of the commits since COMMIT, merges left out."""
        if commit not in self._log:
            out = self.run("log", "--no-merges", "--format=%h%x01%B%x02", f"{commit}..HEAD")
            self._log[commit] = [tuple(x.strip().split("\x01", 1)) for x in (out or "").split("\x02") if "\x01" in x]
        return self._log[commit]

    def json(self, rev, path):
        if (rev, path) not in self._json:
            out = self.run("show", f"{rev}:{path}")
            try:
                self._json[(rev, path)] = json.loads(out) if out else {}
            except ValueError:
                self._json[(rev, path)] = {}
        return self._json[(rev, path)]


def items(git):
    """{guest: {item}}: what each guest's spec entries name, the items of more than SHARED_MAX guests
    left out.  A part of a file (path#Part) that isn't the guest's own entry names a shared tool."""
    per, count = {}, {}
    for path in SPECS.values():
        for g, e in (git.json("HEAD", path).get("entries") or {}).items():
            for k in LISTS:
                for x in e.get(k) or []:
                    if isinstance(x, str):
                        per.setdefault(g, set()).add(x.lstrip("?"))
    for xs in per.values():
        for x in xs:
            count[x] = count.get(x, 0) + 1
    out = {}
    for g, xs in per.items():
        out[g] = {x for x in xs if count[x] <= SHARED_MAX and "testvm/" in x
                  and ("#" not in x or x.startswith("entry:"))}
    return out


def _entry(doc, name):
    """NAME's entry in a spec or limits file: under entries or guests, else at the top."""
    for k in ("entries", "guests"):
        if isinstance(doc.get(k), dict) and name in doc[k]:
            return doc[k][name]
    return doc.get(name)


def own_change(git, guest, own, commit):
    """What of GUEST's own changed since COMMIT, or None."""
    files = git.files(commit)
    if not files:
        return None
    for x in sorted(own):
        kind, _, rest = x.partition(":") if ":" in x.split("/", 1)[0] else ("", "", x)
        if kind == "entry":
            path, _, name = rest.partition("#")
            if path in files and _entry(git.json(commit, path), name) != _entry(git.json("HEAD", path), name):
                return f"{path.rsplit('/', 1)[-1]}'s entry {name} changed"
            continue
        pat = rest if kind in ("", "tree") else None
        if pat is None:
            continue
        pat = pat.replace("**", "*")
        hit = next((f for f in sorted(files) if f == pat or fnmatch.fnmatchcase(f, pat)), None)
        if hit:
            return f"{hit} changed"
    for path in SPECS.values():
        if path in files and _entry(git.json(commit, path), guest) != _entry(git.json("HEAD", path), guest):
            return f"its entry in {path.split('testvm/test2/')[-1]} changed"
    return None


def names(text, guest):
    """Whether TEXT names GUEST, as a word of its own (freebsd15 isn't named by freebsd15-geli)."""
    return re.search(rf"(?<![\w.-]){re.escape(guest)}(?![\w]|-\w)", text) is not None


def why(git, guest, own, newest, failed):
    """Why GUEST moves up, or None.  NEWEST: the commit of its newest test; FAILED: [(cell, commit)] of
    its cells whose newest result is a failure."""
    if newest:
        ch = own_change(git, guest, own, newest)
        if ch:
            return ch
    for cell, commit in failed:
        if not commit:
            continue
        hit = next((h for h, msg in git.log(commit) if names(msg, guest)), None)
        if hit:
            return f"{cell} failed, and {hit} names it since"
    return None
