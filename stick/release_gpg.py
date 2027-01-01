#!/usr/bin/env python3
"""The GPG signature of a release's .rpm files, and the GPG key (docs/design/distribution.md, "Built (DI6)").

    release_gpg.py header FILE.rpm OUT           the bytes that gpg signs: FILE's main header, a few KB
    release_gpg.py insert FILE.rpm SIG OUT       FILE with SIG, gpg's binary --detach-sign of them, as its signature
    release_gpg.py keyring KEY.asc OUT [OLD.asc] KEY's key or keys, without their armor, for gpgv; with their
                                                 armor, for rpmkeys, if OUT ends in .asc

The user signs on a computer that is offline, and only the header goes there: it holds the digest of
all the rest.  So rpm isn't needed there, and nothing here needs it.

keyring prints each key's fingerprint.  With OLD.asc it takes only the keys that OLD has too; if they
share none it takes all of KEY's, and says so on standard error.

This tool checks no signature: the caller does, with gpgv and rpmkeys.  Exit 0 when OUT is written; 1
when a file can't be read or written; 2 on bad usage or a refusal, and nothing written.
"""

import argparse
import base64
import hashlib
import os
import re
import struct
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from release_manifest import Refused, write  # noqa: E402

LEAD, MAGIC = b"\xed\xab\xee\xdb", b"\x8e\xad\xe8\x01\0\0\0\0"
WIDTH = {1: 1, 2: 1, 3: 2, 4: 4, 5: 8, 7: 1}    # the size of a value, by rpm's number for its type
TEXT = (6, 8, 9)                                # the types that end with a zero byte
REGION, RSAHEADER = 62, 268
RESERVED = (999, 1008)                          # room that rpmbuild leaves for a signature
SIGNATURES = (259, 262, 263, 267, RSAHEADER, 278, 1002, 1005, 1006)
KEY_NAME = b"BackOtter packages"                # backotter-get takes old keys out of rpm by this name
BEGIN, END = ("-----%s PGP PUBLIC KEY BLOCK-----\n" % x for x in ("BEGIN", "END"))
ARMOR = re.compile(BEGIN + r"(?:\w+: [^\n]*\n)*\n([A-Za-z0-9+/=\n]+?)\n=([A-Za-z0-9+/]{4})\n" + END)


def read(path):
    with open(path, "rb") as f:
        return f.read()


# ---- .rpm
def entries(data, at):
    """The rpm header at AT: [(tag, type, count, bytes)], and where it ends."""
    if data[at:at + 8] != MAGIC or len(data) < at + 16:
        raise Refused("it has no rpm header where one should be")
    n, size = struct.unpack_from(">II", data, at + 8)
    store = at + 16 + 16 * n
    end, out = store + size, []
    if end > len(data):
        raise Refused("it ends inside an rpm header")
    for i in range(n):
        tag, kind, off, count = struct.unpack_from(">IIII", data, at + 16 + 16 * i)
        b = store + off
        if kind in TEXT:
            for _ in range(count):
                b = data.find(b"\0", b, end) + 1
                if not b:
                    break
        else:
            b = b + count * WIDTH[kind] if kind in WIDTH else 0
        if not store <= b <= end:
            raise Refused(f"its rpm header's entry {tag} isn't whole")
        out.append((tag, kind, count, data[store + off:b]))
    return out, end


def build(region, es):
    """An rpm header that holds the entries ES, all inside its REGION."""
    index, store = b"", b""
    for tag, kind, count, b in sorted(es):
        store += b"\0" * (-len(store) % WIDTH.get(kind, 1))
        index += struct.pack(">IIII", tag, kind, len(store), count)
        store += b
    n = len(es) + 1
    index = struct.pack(">IIII", region, 7, len(store), 16) + index
    store += struct.pack(">IIiI", region, 7, -16 * n, 16)
    return MAGIC + struct.pack(">II", n, len(store)) + index + store


def parts(data):
    """An .rpm: its signature's entries, where the main header starts, its entries, and where it ends."""
    if data[:4] != LEAD:
        raise Refused("it isn't an .rpm")
    sig, end = entries(data, 96)
    start = end + -end % 8
    main, stop = entries(data, start)
    return sig, start, main, stop


def header(data):
    _, start, _, stop = parts(data)
    return data[start:stop]


def insert(data, signature):
    # DECISION(rpm-signed-two-passes): each .rpm is signed, so the user signs twice in one offline session:
    # the lists of the second signing hold the signed .rpm's sum. Alternative: unsigned .rpm files and one
    # signing, which Fedora 45's rpm, dnf4 and hardened systems refuse. Default, not asked.
    es, start, _, _ = parts(data)
    if any(e[0] in SIGNATURES for e in es):
        raise Refused("it has a signature already")
    p = packets(signature)
    # (Version 4, of a binary file, by an RSA key: no other kind may stand in RSAHEADER.)
    if len(p) != 1 or p[0][0] != 2 or p[0][1][:3] != b"\4\0\1":
        raise Refused("SIG isn't one binary signature by an RSA key")
    h = build(REGION, [e for e in es if e[0] not in (REGION, *RESERVED)] + [(RSAHEADER, 7, len(signature), signature)])
    return data[:96] + h + b"\0" * (-len(h) % 8) + data[start:]


# ---- OpenPGP
def packets(data):
    """OpenPGP data's packets: [(tag, body, the whole packet)].  (Their heads are of the older form, as gpg writes them.)"""
    out, at = [], 0
    while at < len(data):
        first = data[at]
        a = at + 1 + (1 << (first & 3))
        end = a + int.from_bytes(data[at + 1:a], "big")
        if first & 0xc0 != 0x80 or first & 3 == 3 or end > len(data):
            raise Refused("SIG isn't whole")
        out.append((first >> 2 & 15, data[a:end], data[at:end]))
        at = end
    return out


def crc(data):
    """The sum at an armor's end (RFC 4880, 6.1)."""
    c = 0xb704ce
    for b in data:
        c ^= b << 16
        for _ in range(8):
            c = c << 1 ^ (0x1864cfb if c & 0x800000 else 0)
    return base64.b64encode(c.to_bytes(3, "big")).decode()


def keys(path):
    """The public keys of an armored file: {fingerprint: bytes}."""
    text, out = read(path).decode("utf-8", "replace"), {}
    blocks = ARMOR.findall(text)
    if not blocks or ARMOR.sub("", text).strip():
        raise Refused(f"{path} must hold whole armored public keys, and nothing else")
    for body, check in blocks:
        try:
            raw = base64.b64decode(body.replace("\n", ""), validate=True)
            ps = packets(raw)
        except (ValueError, Refused):
            ps = []
        if not ps or crc(raw) != check:
            raise Refused(f"{path}: a key in it is damaged, or gpg didn't write it")
        names, fpr = {}, None
        for tag, b, whole in ps:
            if tag == 6:
                # (rpm takes version 4 alone, and RSAHEADER an RSA key's signature alone.)
                if b[:1] != b"\4" or b[5:6] != b"\1":
                    raise Refused(f"{path}: a key in it isn't an RSA key of version 4")
                fpr = hashlib.sha1(b"\x99" + len(b).to_bytes(2, "big") + b).hexdigest().upper()
                out[fpr], names[fpr] = b"", []
            if not fpr or tag not in (2, 6, 13, 14):    # (a signature, key, name or subkey)
                raise Refused(f"{path} holds something else than public keys")
            out[fpr] += whole
            if tag == 13:
                names[fpr].append(b)
        if any(n != [KEY_NAME] for n in names.values()):
            raise Refused(f"{path}: a key in it has another name than \"{KEY_NAME.decode()}\"")
    return out


def armor(raw):
    b64 = base64.b64encode(raw).decode()
    return "".join([BEGIN, "\n", *(b64[i:i + 64] + "\n" for i in range(0, len(b64), 64)), "=", crc(raw), "\n", END]).encode()


def keyring(key, old):
    """KEY's keys; if OLD is given, those that it has too, or else all."""
    ks = keys(key)
    both = {f: ks[f] for f in keys(old) if f in ks} if old else ks
    if not both:
        print(f"release_gpg: {key} and {old} share no key", file=sys.stderr)
    return both or ks


def main(argv=None):
    ap = argparse.ArgumentParser(description="An .rpm's header out, its signature in; a keyring file.", allow_abbrev=False)
    sub = ap.add_subparsers(dest="word", required=True)
    for word, *names in (("header", "FILE.rpm"), ("insert", "FILE.rpm", "SIG"), ("keyring", "KEY.asc")):
        p = sub.add_parser(word)
        p.add_argument("file", metavar=names[0])
        if names[1:]:
            p.add_argument("sig", metavar="SIG")
        p.add_argument("out", metavar="OUT")
    p.add_argument("old", metavar="OLD.asc", nargs="?")
    a = ap.parse_args(argv)
    try:
        if a.word == "keyring":
            ks = keyring(a.file, a.old)
            raw = b"".join(map(armor, ks.values()) if a.out.endswith(".asc") else ks.values())
            write(a.out, raw)
            print("\n".join(ks))
        else:
            data = read(a.file)
            write(a.out, header(data) if a.word == "header" else insert(data, read(a.sig)))
    except Refused as e:
        for x in e.args:
            print(f"release_gpg: {a.file}: {x}" if a.word != "keyring" else f"release_gpg: {x}", file=sys.stderr)
        return 2
    except OSError as e:
        print(f"release_gpg: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
