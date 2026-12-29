#!/bin/sh
# Makes the files beside it, for the tests of `bko-backup verify-release`
# (src/release/, tests/release_whole.rs).
#
# FOR TESTS ONLY.  It makes three throwaway key pairs without a password and
# deletes their secret halves at its end: they sign nothing else, ever, and
# no BackOtter accepts them (src/release/keys.rs has a test for that).  The
# real keys are made by the user alone, offline: docs/release-keys.md.
#
# Usage: sh make.sh      (needs minisign 0.11 or 0.12, and python3)
set -eu
umask 022
cd "$(dirname "$0")"
K=$(mktemp -d)
trap 'rm -rf "$K"' EXIT
for k in main spare stranger; do
    minisign -G -W -p "$K/$k.pub" -s "$K/$k.key" >/dev/null
done
cp "$K/main.pub" TEST-ONLY-main.pub
cp "$K/spare.pub" TEST-ONLY-spare.pub

# Each released file holds its own name and a newline: a test can write it.
python3 -I - <<'END'
import hashlib, json

keys = ["%s %s" % (k, open("TEST-ONLY-%s.pub" % k).read().split("\n")[1]) for k in ("main", "spare")]


def write(out, number, version, date, arches, fmt="backotter-release"):
    v, files = version, []
    names = [("tar", a, "backotter-backup-%s-linux-%s.tar" % (v, a)) for a in arches]
    names += [("deb", a, "backotter_%s_%s.deb" % (v, a)) for a in arches]
    names += [("rpm", a, "backotter-%s-1.%s.rpm" % (v, {"amd64": "x86_64", "arm64": "aarch64"}[a])) for a in arches]
    names += [("image", "amd64", "backotter-live-linux-%s-amd64.img" % v)]
    for kind, arch, name in names:
        data = (name + "\n").encode()
        base = "https://github.com/mchobbit/backotter/releases/download/v" if kind == "image" else "https://kotter.dev/release/"
        files.append({"kind": kind, "platform": "linux", "arch": arch, "version": v, "name": name, "size": len(data),
                      "sha256": hashlib.sha256(data).hexdigest(), "url": base + v + "/" + name})
    doc = {"format": fmt, "schema": 1, "number": number, "version": v, "date": date, "files": files,
           "no_image": [a for a in arches if a != "amd64"], "keys": keys}
    open(out, "w").write(json.dumps(doc, indent=1) + "\n")


write("r7.json", 7, "0.2.0", "2027-01-01T10:00:00Z", ["amd64"])
write("r8.json", 8, "0.3.0", "2027-01-15T10:00:00Z", ["amd64", "arm64"])
write("other.json", 9, "0.4.0", "2027-02-01T10:00:00Z", ["amd64"], "backotter-other")
END

# sign KEY FILE SIGNATURE [OPTION]
sign() {
    minisign -S ${4+"$4"} -s "$K/$1.key" -m "$2" -x "$3" -t "TEST ONLY, $2" >/dev/null
}
sign main r7.json r7.json.minisig
sign main r8.json r8.json.minisig
sign spare r8.json r8.spare.minisig
sign stranger r8.json r8.stranger.minisig
sign main r8.json r8.legacy.minisig -l
sign main other.json other.json.minisig
