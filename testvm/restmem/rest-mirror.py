#!/usr/bin/env python3
"""restmem.sh fetch's copier: a restic REST repository, read only, into a directory.

Usage: rest-mirror.py URL PASSWORD_FILE DEST [--jobs N]

URL is the repository's, rest:http://USER@HOST:PORT/PATH or http://USER@HOST:PORT/PATH,
the user in it and no password: the password is the first line of PASSWORD_FILE (as
BackShot1's keys/rest-password), read here and sent in a header, never in an argument.
Every request is a GET (rest-server's API v2: a directory's listing, then each file), so
the server's repository is only read, never locked, written or pruned.  DEST must not
exist; it is made with the repository's local layout (config, keys/, index/,
snapshots/, data/XX/NAME), which rustic-bko and restic-bko open as a local repository.
Each file is checked as it lands: its size against the listing, and, every file but
config, its SHA-256 against its name (a restic repository names its files so).  Prints
the files and bytes copied.
"""

import base64
import concurrent.futures
import hashlib
import json
import os
import sys
import urllib.parse
import urllib.request

V2 = "application/vnd.x.restic.rest.v2"
DIRS = ("keys", "index", "snapshots", "data")


def main():
    args = sys.argv[1:]
    jobs = 4
    if "--jobs" in args:
        i = args.index("--jobs")
        jobs = int(args[i + 1])
        del args[i:i + 2]
    if len(args) != 3:
        sys.exit(__doc__)
    url, pwfile, dest = args
    if url.startswith("rest:"):
        url = url[len("rest:"):]
    u = urllib.parse.urlsplit(url)
    if u.scheme not in ("http", "https") or not u.username or u.password:
        sys.exit("rest-mirror: URL must be http(s)://USER@HOST/PATH, with no password")
    with open(pwfile, encoding="ascii") as f:
        pw = f.readline().rstrip("\n")
    auth = "Basic " + base64.b64encode(f"{urllib.parse.unquote(u.username)}:{pw}".encode()).decode()
    host = u.hostname + (f":{u.port}" if u.port else "")
    base = f"{u.scheme}://{host}{u.path.rstrip('/')}"
    if os.path.exists(dest):
        sys.exit(f"rest-mirror: {dest} is there already")

    def get(path, accept=None):
        req = urllib.request.Request(base + path, method="GET")
        req.add_header("Authorization", auth)
        if accept:
            req.add_header("Accept", accept)
        return urllib.request.urlopen(req, timeout=120)

    os.makedirs(dest)
    with get("/config") as r:
        config = r.read()
    with open(os.path.join(dest, "config"), "wb") as f:
        f.write(config)
    todo = []
    for d in DIRS:
        os.makedirs(os.path.join(dest, d), exist_ok=True)
        with get(f"/{d}/", V2) as r:
            for e in json.load(r):
                todo.append((d, e["name"], int(e["size"])))

    def fetch(item):
        d, name, size = item
        sub = os.path.join(dest, d, name[:2]) if d == "data" else os.path.join(dest, d)
        os.makedirs(sub, exist_ok=True)
        out = os.path.join(sub, name)
        h = hashlib.sha256()
        n = 0
        with get(f"/{d}/{name}") as r, open(out + ".part", "wb") as f:
            while True:
                b = r.read(1 << 20)
                if not b:
                    break
                h.update(b)
                f.write(b)
                n += len(b)
        if n != size:
            raise RuntimeError(f"{d}/{name}: {n} bytes, the listing says {size}")
        if h.hexdigest() != name:
            raise RuntimeError(f"{d}/{name}: its SHA-256 is {h.hexdigest()}")
        os.rename(out + ".part", out)
        return n

    total = 0
    with concurrent.futures.ThreadPoolExecutor(jobs) as ex:
        for n in ex.map(fetch, todo):
            total += n
    print(json.dumps({"files": len(todo) + 1, "bytes": total + len(config)}))


if __name__ == "__main__":
    main()
