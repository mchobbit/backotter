#!/bin/sh
# Makes the files beside it, for the tests of `bko-backup verify-release`
# and `bko-backup stick write` (src/release/, tests/release_whole.rs,
# tests/stick_image.rs).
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


def listed(kind, platform, arch, v, name, data):
    base = "https://github.com/mchobbit/backotter/releases/download/v" if kind == "image" else "https://kotter.dev/release/"
    return {"kind": kind, "platform": platform, "arch": arch, "version": v, "name": name, "size": len(data),
            "sha256": hashlib.sha256(data).hexdigest(), "url": base + v + "/" + name}


def save(out, number, v, date, files, no_image, fmt="backotter-release"):
    doc = {"format": fmt, "schema": 1, "number": number, "version": v, "date": date, "files": files,
           "no_image": no_image, "keys": keys}
    open(out, "w").write(json.dumps(doc, indent=1) + "\n")


def write(out, number, version, date, arches, fmt="backotter-release"):
    v = version
    names = [("tar", a, "backotter-backup-%s-linux-%s.tar" % (v, a)) for a in arches]
    names += [("deb", a, "backotter_%s_%s.deb" % (v, a)) for a in arches]
    names += [("rpm", a, "backotter-%s-1.%s.rpm" % (v, {"amd64": "x86_64", "arm64": "aarch64"}[a])) for a in arches]
    names += [("image", "amd64", "backotter-live-linux-%s-amd64.img" % v)]
    files = [listed(kind, "linux", arch, v, name, (name + "\n").encode()) for kind, arch, name in names]
    save(out, number, v, date, files, [a for a in arches if a != "amd64"], fmt)


write("r7.json", 7, "0.2.0", "2027-01-01T10:00:00Z", ["amd64"])
write("r8.json", 8, "0.3.0", "2027-01-15T10:00:00Z", ["amd64", "arm64"])
write("other.json", 9, "0.4.0", "2027-02-01T10:00:00Z", ["amd64"], "backotter-other")

# Of a size to write to a stick: 3 MiB of numbers that a test makes too.  And two files that are no
# image for a Linux computer.
image = b"".join(((i + 1) * 0x9E3779B97F4A7C15 % 2**64).to_bytes(8, "little") for i in range(3 << 17))
live = "backotter-live-%s-0.4.0-%s.img"
save("r10.json", 10, "0.4.0", "2027-03-01T10:00:00Z", [
    listed("image", platform, arch, "0.4.0", live % (platform, arch), image)
    for platform, arch in (("linux", "amd64"), ("linux", "arm64"), ("freebsd", "amd64"))
] + [listed("deb", "linux", "amd64", "0.4.0", "backotter_0.4.0_amd64.deb", b"a package\n")], [])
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
sign main r10.json r10.json.minisig
