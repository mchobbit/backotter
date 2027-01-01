#!/usr/bin/env python3
"""Put a release's list in the script backotter-get (docs/design/distribution.md, "Built (DI4)").

    release_script.py --manifest latest.json --out FILE

On a first install no program is there that could check the manifest's signature, so the script of
the site (https://kotter.dev/sh) holds the release's versions, sizes and SHA-256 itself.  This reads
the manifest, and writes a copy of stick/backotter-get.sh with the list in its one marked block:

    # RELEASE LINES: begin (...)
    release_lines() {
        cat <<'END_RELEASE'
    release NUMBER VERSION DATE
    file KIND PLATFORM ARCH VERSION SIZE SHA256 NAME URL
    no-image ARCH
    END_RELEASE
    }
    # RELEASE LINES: end

The lines are those of `bko-backup verify-release --list` (for_scripts in backup/src/release/mod.rs),
so the script reads both the same way.  The copy in the bundle and in the packages has none: its own
sums can't be in it, and where it is installed, the installed bko-backup checks the signature.

This tool can't check that signature: the caller (DI6's release.sh) does so first, and publishes FILE
as /sh and as release/VERSION/sh, last of all.  The same manifest and script give the same bytes.

Exit 0 when FILE is written, with its SHA-256; 1 when a file can't be read or written; 2 on bad usage
or a refusal, with every reason, and nothing written.
"""

import argparse
import hashlib
import json
import os
import re
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import release_manifest as RM  # noqa: E402

# DECISION(script-of-each-version): the site keeps each version's script too, as release/V/sh, for a
# first install of an older version. Alternative: only the newest one's. Default, not asked.
SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "backotter-get.sh")
OPEN, CLOSE = "release_lines() {\n    cat <<'END_RELEASE'\n", "END_RELEASE\n}\n# RELEASE LINES: end\n"
BLOCK = re.compile(r"^(# RELEASE LINES: begin[^\n]*\n" + re.escape(OPEN) + ")" + re.escape(CLOSE), re.MULTILINE)


def lines(data):
    """The list of the manifest DATA, or Refused.  Each field is held to a form with no space, quote or
    line break in it: the script is a program, and this puts text in it."""
    try:
        doc = json.loads(data)
        if doc["format"] != RM.FORMAT or doc["schema"] != RM.SCHEMA:
            raise ValueError
        number, ver, date, files, no_image = (doc[k] for k in ("number", "version", "date", "files", "no_image"))
        fields = [tuple(f[k] for k in ("kind", "platform", "arch", "version", "size", "sha256", "name", "url")) for f in files]
    except (ValueError, KeyError, TypeError):
        raise RM.Refused(f"this isn't a {RM.FORMAT} manifest of schema {RM.SCHEMA}") from None
    why = []
    if type(number) is not int or number < 1:
        why.append(f"its number is {number!r}")
    if not isinstance(ver, str) or not RM.version(ver):
        why.append(f"its version is {ver!r}, not X.Y.Z")
    if not isinstance(date, str) or not RM.is_time(date):
        why.append(f"its date is {date!r}")
    if not fields:
        why.append("it lists no file")
    out, names = [f"release {number} {ver} {date}"], set()
    for kind, platform, arch, v, size, digest, name, url in fields:
        is_what = RM.what(name) if isinstance(name, str) else None
        if is_what is None or is_what != (kind, platform, arch, v) or (kind in RM.BUNDLE and v != ver):
            why.append(f"{name!r} isn't the name of its {kind!r} file for {platform!r} {arch!r}, version {v!r}")
            continue
        if name in names:
            why.append(f"{name} is listed twice")
        names.add(name)
        if url != RM.url(kind, v, name):
            why.append(f"{name}'s address is {url!r}, not {RM.url(kind, v, name)}")
        if type(size) is not int or not 0 < size < RM.TOO_BIG:
            why.append(f"{name}'s size is {size!r}")
        if not isinstance(digest, str) or not re.fullmatch("[0-9a-f]{64}", digest):
            why.append(f"{name}'s sum is {digest!r}, not a SHA-256")
        out.append(f"file {kind} {platform} {arch} {v} {size} {digest} {name} {url}")
    if not isinstance(no_image, list) or any(a not in RM.ARCHES for a in no_image):
        why.append(f"its no_image is {no_image!r}")
    else:
        out += [f"no-image {a}" for a in no_image]
    if why:
        raise RM.Refused(*why)
    return "\n".join(out) + "\n"


def filled(script, text):
    """SCRIPT with TEXT in its block, or Refused."""
    if len(BLOCK.findall(script)) != 1 or script.count("# RELEASE LINES:") != 2:
        raise RM.Refused(f"{SCRIPT} must have one block of release lines, with nothing in it")
    return BLOCK.sub(lambda m: m[1] + text + CLOSE, script)


def main(argv=None):
    ap = argparse.ArgumentParser(description="Put a release's list in the script backotter-get.", allow_abbrev=False)
    ap.add_argument("--manifest", required=True, metavar="FILE")
    ap.add_argument("--out", required=True, metavar="FILE")
    a = ap.parse_args(argv)
    try:
        with open(a.manifest, "rb") as f:
            text = lines(f.read())
        with open(SCRIPT, encoding="utf-8", newline="") as f:
            data = filled(f.read(), text).encode()
        RM.write(a.out, data)
    except RM.Refused as e:
        for x in e.args:
            print(f"release_script: {x}", file=sys.stderr)
        return 2
    except OSError as e:
        print(f"release_script: {e}", file=sys.stderr)
        return 1
    print(f"{a.out}: {hashlib.sha256(data).hexdigest()}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
