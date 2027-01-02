#!/usr/bin/env python3
"""ht1.sh's HT_LATE_DAMAGE: one pack of a backup cut short, and put back.

    late-pack.py damage|repair REPO KEPT RUSTIC PASSWORD_FILE FILE

damage: of the packs of REPO, a restic repository in a directory, the biggest
that holds only contents of FILE (its path in the latest snapshot): so no other
file is damaged, if no other has the same contents.  The whole pack goes into
the directory KEPT first.  repair puts it back.
"""

import json
import os
import shutil
import subprocess
import sys


def damage(repo, kept, ask, path):
    parent, name = os.path.split(path)
    nodes = json.loads(ask("cat", "tree", "latest:" + parent))["nodes"]
    own = {b for n in nodes if n["name"] == name for b in n.get("content") or []}
    size = {}
    for i in os.listdir(os.path.join(repo, "index")):
        for p in json.loads(ask("cat", "index", i))["packs"]:
            if own.issuperset(b["id"] for b in p["blobs"]):
                size[p["id"]] = os.path.getsize(os.path.join(repo, "data", p["id"][:2], p["id"]))
    if not size:
        sys.exit("no pack holds only contents of " + path)
    pack = max(size, key=size.get)
    rel = os.path.join("data", pack[:2], pack)
    # (KEPT only once the copy is whole: a run that is stopped here leaves no half pack to put back.)
    new = kept + ".new"
    shutil.rmtree(new, ignore_errors=True)
    os.makedirs(new)
    shutil.copy2(os.path.join(repo, rel), os.path.join(new, pack))
    os.rename(new, kept)
    os.chmod(os.path.join(repo, rel), 0o644)
    os.truncate(os.path.join(repo, rel), size[pack] // 2)
    return "the backup's %s, only of %s, cut to half its %d bytes" % (rel, path, size[pack])


def repair(repo, kept):
    [pack] = os.listdir(kept)
    rel = os.path.join("data", pack[:2], pack)
    shutil.copy2(os.path.join(kept, pack), os.path.join(repo, rel))
    shutil.rmtree(kept)
    return "the backup's %s is whole again" % rel


def main(argv):
    if len(argv) != 6 or argv[0] not in ("damage", "repair"):
        sys.exit(__doc__)
    how, repo, kept, rustic, password, path = argv
    # (Of a rebuild that ended before its repair.)
    said = repair(repo, kept) if os.path.isdir(kept) and os.listdir(kept) else "nothing to put back"
    if how == "damage":
        said = damage(repo, kept, lambda *a: subprocess.run(
            [rustic, "-r", repo, "--password-file", password, "--no-progress", "--no-cache", *a],
            check=True, stdout=subprocess.PIPE, text=True).stdout, path)
    print(said)


if __name__ == "__main__":
    main(sys.argv[1:])
