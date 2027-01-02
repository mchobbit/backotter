"""bs1-manifest and the metadata of what a boot may change: another mode,
owner, SELinux label, ACL or other attribute of an entry both sides have is
reported wherever it is and whatever else of it moved, also where a boot's own
files come and go (EXPECTED and the systems' lists), but for the few changes
known to be a boot's (META_EXPECTED, with rows of the runs that showed them);
and what a boot may have removed (GONE).  Made-up manifests: no root, no VM."""

import base64
import contextlib
import importlib.machinery
import importlib.util
import io
import json
import os
import shutil
import struct
import tempfile
import unittest
from pathlib import Path
from unittest import mock

if os.geteuid() == 0:
    raise unittest.SkipTest("BackShot1's tests don't run as root")     # as the others' (test_bs1_manifest.py)

BS1 = Path(__file__).resolve().parent.parent.parent / "realworld" / "backshot1"


def load(name, path):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


M = load("bs1_manifest_under_test_meta", BS1 / "bs1-manifest")

LABEL, ACL, DEFAULT = "security.selinux", "system.posix_acl_access", "system.posix_acl_default"
FILE, DIR, LINK = "0o100644", "0o40755", "0o120777"
THEN, LATER = "1790000000000000000", "1790000100000000000"
STEAM = "home/deck/.local/share/Steam/"
# The Steam client's manifest of its packages, and files of the real one
# (steamos-3.9.8-20261215-064141) named for their version or content.
CLIENT = STEAM + "package/steam_client_steamdeck_stable_steamrt64.manifest"
RUNTIME = STEAM + "steamrt64/pv-runtime/steam-runtime-steamrt/"
VERSIONED = [STEAM + p for p in (
    "package/bins_steamrt64.zip.vz.185e588d04da860041cad5d0e88b5cd8712dba9a_42225321", "package/strings_en_all.zip.feda688b91f12c45b6e576c6ca63705793617543",
    "steamui/4135.js", "steamui/css/8624.css", "steamui/chunk~2dcc5aaf7.js", "steamui/css/chunk~1a96cdf59.css", "steamui/libraries/libraries~00299a408.js",
    "bin/hardwareupdater/IBEX_FW_6925D603.fw", "clientui/images/8669e97b288da32670e77181618c3dfb.png", "steamrt64/libavcodec.so.62",
    "ubuntu12_32/video/libavutil.so.59", "ubuntu12_32/libx264.so.142.md5")] + [RUNTIME + p for p in (
        "steamrt3c_platform_3c.0.20261103.268067", "steamrt3c_platform_3c.0.20261103.268067/files/bin/bash",
        "pressure-vessel/metadata/steam-runtime-tools_0.20261103.0.txt", "pressure-vessel/lib/x86_64-linux-gnu/steam-runtime-tools-0/libffi.so.6")]


def label(typ, user="system_u"):
    return f"{user}:object_r:{typ}:s0\x00".encode()


def acl(*ents):
    """An ACL attribute of (tag, permissions[, whose id])."""
    return struct.pack("<I", 2) + b"".join(struct.pack("<HHI", *(e if len(e) == 3 else (*e, 0xFFFFFFFF))) for e in ents)


def group_acl(perm, *gids):
    """What tmpfiles.d's "a+" for the groups GIDS makes of a directory's."""
    return acl((1, 7), (4, perm), *((8, perm, g) for g in gids), (16, perm), (32, 5))


def row(mode=FILE, uid=0, gid=0, size=4, mtime=THEN, extra=None, **attrs):
    """A manifest's fields after the path: a regular file's, unless MODE says
    otherwise.  ATTRS: its attributes."""
    reg = mode.startswith("0o100")
    x = ",".join(f"{k}={base64.b64encode(v).decode()}" for k, v in sorted(attrs.items())) or "-"
    return [mode, str(uid), str(gid), str(size), mtime, extra or ("aa" if reg else "-"), x] + (["-", "0x80000"] if reg else [])


class Case(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)

    def compare(self, old, new, head="", **kw):
        """compare() of two trees' ROWS by path, each with a /etc beside."""
        for name, rows in (("a.tsv", old), ("b.tsv", new)):
            rows = {"etc": row(DIR), "etc/hostname": row(), **rows}
            (self.t / name).write_text(head + "".join("\t".join([p, *r]) + "\n" for p, r in sorted(rows.items())))
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = M.compare(str(self.t / "a.tsv"), str(self.t / "b.tsv"), **kw)
        return rc, out.getvalue()

    def reported(self, rel, a, b, line, **kw):
        rc, out = self.compare({rel: a}, {rel: b}, **kw)
        self.assertEqual(rc, 1, f"{rel}: {out}")
        self.assertIn(f"\n{line}", out)

    def passes(self, rel, a, b, said="", **kw):
        rc, out = self.compare({rel: a}, {rel: b}, **kw)
        self.assertEqual(rc, 0, f"{rel}: {out}")
        self.assertIn(said, out)


class TrustCheck(Case):
    """gpg's trust check of pacman's keyring, due on 2026-12-31 in two backups
    of November, at the first boot of their restores on 2027-01-02 (x13):
    biglinux-20261117-145933, a pubring.gpg, and cachyos-20261116-163026, a
    pubring.kbx.  The rows are those of the backups and of gpg's replay."""
    D = "etc/pacman.d/gnupg/"

    def ring(self, **change):
        rows = {"trustdb.gpg": row(size=15640, extra="t1"), "pubring.gpg": row(size=1463027, extra="k1"),
                "pubring.gpg~": row(size=1463027, extra="k0"), "tofu.db": row(size=49152, extra="f")}
        rows.update(change)
        return {self.D + n: r for n, r in rows.items() if r}

    TRUST = row(size=15640, extra="t2", mtime=LATER)
    DONE = {"trustdb.gpg": TRUST, "pubring.gpg": row(size=1463027, extra="k1", mtime=LATER), "pubring.gpg~": row(size=1463027, extra="k1")}

    def refused(self, old, new, *names):
        """The comparison fails for the keyring's NAMES, and nothing else."""
        rc, out = self.compare(old, new)
        self.assertEqual(rc, 1, out)
        found = [ln.split(" (")[0] for ln in out.splitlines() if ln.startswith(tuple(f"{k}: {self.D}" for k in ("missing", "added", "changed")))]
        self.assertEqual(sorted(ln.rsplit("/", 1)[1] for ln in found), sorted(names), out)

    def test_an_old_keyring(self):
        rc, out = self.compare(self.ring(), self.ring(**self.DONE))
        self.assertEqual(rc, 0, out)
        self.assertIn(f"gpg: a trust check that was due wrote {self.D}trustdb.gpg {self.D}pubring.gpg {self.D}pubring.gpg~ ", out)
        self.assertIn("changed: 3, of which unexpected: 0", out)

    def test_a_keybox(self):
        box = {"pubring.gpg": row(size=0, extra="e"), "pubring.gpg~": None, "pubring.kbx": row(size=9, extra="k"), "pubring.kbx~": row(size=8, extra="j")}
        rc, out = self.compare(self.ring(**box), self.ring(**{**box, "trustdb.gpg": self.TRUST}))
        self.assertEqual(rc, 0, out)
        self.refused(self.ring(**box), self.ring(**{**box, "trustdb.gpg": self.TRUST, "pubring.kbx": row(size=9, extra="K", mtime=LATER)}),
                     "trustdb.gpg", "pubring.kbx")
        self.refused(self.ring(**box), self.ring(**{**box, "trustdb.gpg": self.TRUST, "pubring.kbx": None}), "trustdb.gpg", "pubring.kbx")

    def test_other_keys(self):
        for ring in (row(size=1463027, extra="k2", mtime=LATER), row(size=1463999, extra="k2", mtime=LATER)):
            self.refused(self.ring(), self.ring(**{**self.DONE, "pubring.gpg": ring}), *self.DONE)
        self.refused(self.ring(), self.ring(**{**self.DONE, "pubring.gpg": None}), *self.DONE)
        self.refused(self.ring(), self.ring(**{**self.DONE, "pubring.kbx": row()}), *self.DONE, "pubring.kbx")

    def test_no_keyring_to_tell_by(self):
        for none in ({"pubring.gpg": None, "pubring.gpg~": None}, {"pubring.gpg": row(size=0, extra="e"), "pubring.gpg~": None}):
            self.refused(self.ring(**none), self.ring(**{**none, "trustdb.gpg": self.TRUST}), "trustdb.gpg")

    def test_a_backup_keyring_that_is_not_the_old_one(self):
        self.refused(self.ring(), self.ring(**{**self.DONE, "pubring.gpg~": row(size=1463027, extra="k3")}), "pubring.gpg", "pubring.gpg~")
        self.refused(self.ring(), self.ring(**{**self.DONE, "pubring.gpg~": None}), "pubring.gpg", "pubring.gpg~")

    def test_no_trust_check(self):
        """The keyring written, and not the database."""
        self.refused(self.ring(), self.ring(**{**self.DONE, "trustdb.gpg": row(size=15640, extra="t1")}), "pubring.gpg", "pubring.gpg~")

    def test_the_databases_own_fields(self):
        for trust in (row(size=0, extra="e", mtime=LATER), row(size=15640, extra="t2", mtime="1780000000000000000"),
                      row("0o100600", size=15640, extra="t2", mtime=LATER), row(uid=1000, size=15640, extra="t2", mtime=LATER)):
            with self.subTest(trust=trust):
                self.refused(self.ring(), self.ring(**{"trustdb.gpg": trust}), "trustdb.gpg")
        self.refused(self.ring(), self.ring(**{"trustdb.gpg": None}), "trustdb.gpg")

    def test_the_rest_of_the_keyring(self):
        self.refused(self.ring(), self.ring(**self.DONE, **{"tofu.db": row(size=49152, extra="g", mtime=LATER)}), "tofu.db")


class FlatpakLists(Case):
    """A newer list of a Flatpak remote's programs, fetched at the login, in
    place of the backup's (biglinux-20261117-145933 on x13, 2027-01-02)."""
    TOP = "var/lib/flatpak/appstream/flathub/x86_64"
    OLD, NEW = "811b46ab" * 8, "0123abcd" * 8

    def lists(self, *commits, active):
        rows = {self.TOP: row(DIR), f"{self.TOP}/.timestamp": row(size=0), f"{self.TOP}/active": row(LINK, extra=active)}
        for c in commits:
            d = f"{self.TOP}/{c}"
            rows |= {d: row(DIR), f"{d}/appstream.xml.gz": row(extra=c[:8]), f"{d}/icons": row(DIR), f"{d}/icons/64x64": row(DIR),
                     f"{d}/icons/64x64/a.png": row(), f"{d}/icons/flatpak": row(DIR), f"{d}/icons/flatpak/64x64": row(LINK, extra="../64x64")}
        return rows

    def missing(self, new, n, old=None):
        rc, out = self.compare(old or self.lists(self.OLD, active=self.OLD), new)
        self.assertEqual(rc, 1 if n else 0, out)
        self.assertIn(f"of which unexpected: {n}\nadded: ", out)
        return out

    def test_replaced(self):
        out = self.missing(self.lists(self.NEW, active=self.NEW), 0)
        self.assertIn(f"flatpak: {self.TOP}/{self.OLD} is gone, and {self.NEW} is the active list in its place", out)
        self.assertIn("missing: 7, of which unexpected: 0", out)

    def test_lost(self):
        """No list in its place, or one that isn't there, isn't the active one
        or is empty."""
        new = self.lists(self.NEW, active=self.NEW)
        xml = f"{self.TOP}/{self.NEW}/appstream.xml.gz"
        self.missing(self.lists(active=self.OLD), 7)
        self.missing(self.lists(active=self.NEW), 7)
        self.missing(self.lists(self.NEW, active=self.OLD), 7)
        self.missing({p: r for p, r in new.items() if p != xml}, 7)
        self.missing({**new, xml: row(size=0)}, 7)
        self.missing({p: r for p, r in new.items() if p != f"{self.TOP}/active"}, 8)

    def test_lost_in_part(self):
        new = self.lists(self.NEW, self.OLD, active=self.NEW)
        del new[f"{self.TOP}/{self.OLD}/icons/64x64/a.png"]
        self.missing(new, 1)

    def test_a_list_that_was_not_the_active_one(self):
        other = "f" * 64
        self.missing(self.lists(self.NEW, active=self.NEW), 7, old=self.lists(self.OLD, other, active=other))

    def test_another_directory(self):
        """A remote's own, and what isn't a list."""
        old = self.lists(self.OLD, active=self.OLD)
        new = self.lists(self.NEW, active=self.NEW)
        for p in ("var/lib/flatpak/appstream/other/x86_64/" + self.OLD, "var/lib/flatpak/app/org.x.Y", f"{self.TOP}/notes"):
            self.missing(new, 1, old={**old, p: row(DIR)})


# Files and directories in what the lists take for a boot's: what a restore
# that lost an owner, a mode or an attribute would leave wrong there.
FILES = ["var/lib/NetworkManager/secret_key", "var/lib/postgresql/17/main/base/1/2", "var/spool/cron/crontabs/m", "var/log/wtmp", "var/cache/man/index.db",
         "home/m/.config/autostart/x.desktop", "home/m/.local/share/keyrings/login.keyring", "root/.config/x", "tmp/x",
         "etc/NetworkManager/system-connections/wifi.nmconnection", "etc/cups/cupsd.conf", "etc/ssh/ssh_host_rsa_key", "boot/grub/grub.cfg", "swap/x"]
DIRS = ["var/lib/private", "var/spool/cron", "var/cache/private", "home/m/.config/dconf", "home/m/.local/share/keyrings", "etc/NetworkManager/system-connections/x"]


# What of a file a boot may write again: nothing, its bytes, its size, its time.
AGAIN = [{}, dict(extra="bb"), dict(size=9, extra="bb"), dict(mtime=LATER)]


class Reported(Case):
    def test_a_files_metadata(self):
        a = dict(mode="0o100600", uid=1000, gid=1000, **{LABEL: label("var_t"), ACL: acl((1, 6), (4, 0), (32, 0)), "user.x": b"1"})
        for rel in FILES:
            for change, line in ((dict(mode="0o100644"), "changed: {} (mode 0o100600 -> 0o100644)"), (dict(uid=0), "changed: {} (uid 1000 -> 0)"),
                                 (dict(gid=65534), "changed: {} (gid 1000 -> 65534)"), (dict(uid=0, gid=0), "changed: {} (uid 1000 -> 0, gid 1000 -> 0)"),
                                 ({LABEL: label("unlabeled_t")}, "xattrs: {} (security.selinux: "), ({ACL: acl((1, 6), (4, 4), (32, 4))}, "xattrs: {} (" + ACL),
                                 ({"user.x": b"2"}, "xattrs: {} (user.x: b'1' -> b'2')")):
                for then in AGAIN:
                    with self.subTest(rel=rel, change=change, then=then):
                        self.reported(rel, row(**a), row(**{**a, **change, **then}), line.format(rel))
            for lost in (LABEL, ACL, "user.x"):
                for then in AGAIN:
                    with self.subTest(rel=rel, lost=lost, then=then):
                        self.reported(rel, row(**a), row(**{**{k: v for k, v in a.items() if k != lost}, **then}), f"xattrs: {rel} ({lost}: ")

    def test_a_directorys_metadata(self):
        # With a new mtime too: what is in it came and went.
        a = dict(mode="0o40700", uid=26, gid=26, size="-", **{LABEL: label("var_lib_t"), DEFAULT: group_acl(5, 4)})
        for rel in DIRS:
            for change, line in ((dict(mode=DIR), "changed: {} (mode 0o40700 -> 0o40755)"), (dict(uid=0, gid=0), "changed: {} (uid 26 -> 0, gid 26 -> 0)"),
                                 ({LABEL: label("var_t")}, "xattrs: {} (security.selinux: ")):
                for mtime in (THEN, LATER):
                    with self.subTest(rel=rel, change=change, mtime=mtime):
                        self.reported(rel, row(**a), row(**{**a, **change, "mtime": mtime}), line.format(rel))
            with self.subTest(rel=rel, lost=DEFAULT):
                self.reported(rel, row(**a), row(**{k: v for k, v in a.items() if k != DEFAULT}), f"xattrs: {rel} ({DEFAULT}: ")

    def test_a_links_owner(self):
        a = dict(mode=LINK, uid=1000, gid=1000, extra="../x")
        for then in ({}, dict(extra="../y", mtime=LATER)):
            self.reported("home/m/.config/x", row(**a), row(**{**a, "uid": 0, **then}), "changed: home/m/.config/x (uid 1000 -> 0)")

    def test_a_boots_own_is_still_expected(self):
        """Written again (other bytes, another size, a new time), or new, and
        with any type: the lists' to excuse, whatever a new one's mode is."""
        a = dict(mode="0o100600", uid=1000, gid=1000, **{LABEL: label("var_t"), ACL: acl((1, 6), (4, 0), (32, 0))})
        for rel in FILES:
            with self.subTest(rel=rel):
                for then in AGAIN[1:]:
                    self.passes(rel, row(**a), row(**{**a, **then}), "changed: 1, of which unexpected: 0")
                rc, out = self.compare({}, {rel: row(**a)})
                self.assertEqual(rc, 0, out)
                self.passes(rel, row(**a), row(LINK, extra="../x"), "xattrs: 1, of which unexpected: 0")
        self.passes("home/m/.config/x", row(LINK, extra="../x"), row(LINK, extra="../y", mtime=LATER))

    def test_no_list_excuses_more_than_what_is_written_again(self):
        """Its mode is a boot's, its bytes aren't, or the reverse: the one
        doesn't excuse the other."""
        # accounts-daemon's 0600, outside and inside the lists.
        rel = "var/lib/AccountsService/users/m"
        self.passes(rel, row(), row("0o100600", extra="bb", size=9, mtime=LATER), "accounts-daemon made its users' files 0600 (1): expected")
        self.reported(M.FWUPD_CONF, row(), row("0o100640", extra="bb"), f"changed: {M.FWUPD_CONF}")
        self.reported("usr/bin/x", row(), row("0o100755", extra="bb"), "changed: usr/bin/x (mode 0o100644 -> 0o100755)")
        rc, out = self.compare({"var/log/x": row(size=9)}, {"var/log/x": row(uid=3, size=10, mtime=LATER)})
        self.assertIn("\nchanged: 1, of which unexpected: 1\n", "\n" + out)

    def test_a_held_boot_file(self):
        # rEFInd's (KEPT): its bytes, and its metadata.
        rel = "boot/efi/EFI/refind/refind_x64.efi"
        self.reported(rel, row("0o100755"), row("0o100700"), f"changed: {rel} (mode 0o100755 -> 0o100700)")
        self.reported(rel, row("0o100755"), row("0o100700", mtime=LATER), f"changed: {rel} (mode 0o100755 -> 0o100700)")
        self.passes(rel, row("0o100755"), row("0o100755", mtime=LATER))

    def test_a_systems_own_lists(self):
        """FreeBSD's var/run and PCLinuxOS's, on their disks."""
        for source, rel in (("boot/kernel/kernel", "var/run/x"), ("etc/pclinuxos-release", "var/run/x"), ("etc/pclinuxos-release", "var/run/user/0")):
            a = row(DIR, size="-") if rel.endswith("0") else row()
            b = ["0o40700" if rel.endswith("0") else "0o100600", *a[1:]]
            with self.subTest(source=source, rel=rel):
                rc, out = self.compare({source: row(), rel: a}, {source: row(), rel: b})
                self.assertEqual(rc, 1, out)
                self.assertIn(f"\nchanged: {rel} (mode ", out)


class Known(Case):
    """META_EXPECTED: each change as a run showed it, and none beside it."""

    GDM = "gdm gave its greeter's files to the greeter's user and nobody's group (1): expected"

    def test_gdms_greeter(self):
        # fedora-45-20261120-053419, vanilla-3.0-20261201-162746 (gdm3).
        a = dict(mode="0o100600", uid=60578, gid=42)
        for rel in ("var/lib/gdm/seat0/config/pulse/cookie", "var/lib/gdm3/seat0/state/wireplumber/stream-properties"):
            self.passes(rel, row(**a), row(**{**a, "gid": 65534}), self.GDM)
            self.passes(rel, row(**a), row(**{**a, "uid": 60579, "gid": 65534}), self.GDM)
            for change in (dict(gid=0), dict(mode=FILE, gid=65534), dict(uid=0, gid=65534), dict(uid=60578, gid=60578)):
                with self.subTest(rel=rel, change=change):
                    self.reported(rel, row(**a), row(**{**a, **change}), f"changed: {rel} (")
        self.passes("var/lib/gdm/seat0/config/ibus", row("0o40700", 60578, 42, "-"), row("0o40700", 60578, 65534, "-", LATER), self.GDM)
        self.reported("var/lib/gdm/seat0/config/ibus", row(uid=120, gid=120), row(uid=120, gid=65534), "changed: ")
        for rel in ("var/lib/gdm/.config/x", "var/lib/gdm/seat0/other/x", "var/lib/x/gdm/seat0/config/x"):
            self.reported(rel, row(**a), row(**{**a, "gid": 65534}), f"changed: {rel} (gid 42 -> 65534)")

    def test_accounts_daemon(self):
        rel = "var/lib/AccountsService/users/m"
        self.passes(rel, row(), row("0o100600"), "accounts-daemon made its users' files 0600 (1): expected")
        self.reported(rel, row("0o100600"), row(), f"changed: {rel} (mode 0o100600 -> 0o100644)")
        self.reported(rel, row(), row("0o100600", 1000), f"changed: {rel} (mode 0o100644 -> 0o100600, uid 0 -> 1000)")
        self.reported("var/lib/AccountsService/icons/m", row(), row("0o100600"), "changed: ")

    def test_plocates_database(self):
        # kde-linux-202611270255-20270101-082523: tmpfiles.d's 0750 at each
        # boot, 0640 from updatedb (Arch's package, group 21).
        rel, daily, boot = "var/lib/plocate/plocate.db", dict(mode="0o100640", gid=21), dict(mode="0o100750", gid=21)
        self.passes(rel, row(**daily), row(**boot), "metadata: systemd-tmpfiles made plocate's database 0750 at the boot (1): expected")
        self.again(rel, boot, daily, "updatedb made plocate's database anew, 0640")
        for now in ({**boot, "mode": "0o100755"}, {**boot, "mode": "0o100600"}, {**boot, "uid": 1000}, {**boot, "gid": 0}):
            with self.subTest(now=now):
                self.reported(rel, row(**daily), row(**now), f"changed: {rel} (")
        # Another group's: Debian's package has no such line.
        self.reported(rel, row("0o100640", gid=108), row("0o100750", gid=108), f"changed: {rel} (mode ")
        self.reported("var/lib/plocate/x.db", row(**daily), row(**boot), "changed: var/lib/plocate/x.db (mode ")

    def test_cupsd(self):
        d = lambda mode: row(mode, 0, 9, "-")
        self.passes("var/cache/cups", d("0o40750"), d("0o40770"), "cupsd made its cache directory 0770 (1): expected")
        self.passes("var/cache/cups/rss", d("0o40750"), d("0o40775"), "cupsd made its RSS directory 0775 (1): expected")
        self.reported("var/cache/cups", d("0o40770"), d("0o40750"), "changed: var/cache/cups (mode 0o40770 -> 0o40750)")
        self.reported("var/cache/cups/rss", d("0o40750"), d("0o40777"), "changed: ")
        self.reported("var/spool/cups", d("0o40710"), d("0o40770"), "changed: ")

    def test_plasmalogins_home(self):
        # bazzite-44-20261117-175231: the user of the label alone.
        rel, was = "var/lib/plasmalogin/.cache/kwin", {LABEL: label("xdm_var_lib_t", "unconfined_u")}
        self.passes(rel, row("0o40700", 967, 967, **was), row("0o40700", 967, 967, **{LABEL: label("xdm_var_lib_t")}),
                    "the greeter's home was relabelled, the SELinux user alone (1): expected")
        for now in ({LABEL: label("var_lib_t")}, {}, {LABEL: label("xdm_var_lib_t", "staff_u")}, {LABEL: b"system_u"}, {LABEL: label("xdm_var_lib_t"), "user.x": b"1"}):
            with self.subTest(now=now):
                self.reported(rel, row(**was), row(**now), f"xattrs: {rel} (")
        self.reported("var/lib/sddm/x", row(**was), row(**{LABEL: label("xdm_var_lib_t")}), "xattrs: ")

    def test_tmpfiles_acls(self):
        # q40-ubuntu26-raid (stick-stacks 20261210b): never booted before.
        journal = {ACL: group_acl(5, 4), DEFAULT: group_acl(5, 4)}
        store = {DEFAULT: group_acl(7, 985)}
        d = lambda **x: row("0o42755", 0, 999, "-", **x)
        for rel in ("var/log/journal", "var/log/journal/32984b89bf5845c38eff22b4f43d5b3c"):
            self.passes(rel, d(), d(**journal), "systemd-tmpfiles gave the journal's directory its groups' ACLs (1): expected")
            self.passes(rel, d(), d(**{k: group_acl(5, 4, 10) for k in journal}))
        self.passes("var/lib/tpm2-tss/system/keystore", d(), d(**store), "systemd-tmpfiles gave tpm2-tss's keystore its group's default ACL (1): expected")
        for rel, a, b in (("var/log/journal", journal, {}), ("var/log/journal", {}, {ACL: journal[ACL]}), ("var/log/journal", {}, {**journal, ACL: group_acl(7, 4)}),
                          ("var/log/journal", {}, {**journal, ACL: acl((1, 7), (2, 5, 1000), (4, 5), (16, 5), (32, 5))}), ("var/log/journal", {}, {**journal, ACL: b"x"}),
                          ("var/log/journal", {**journal, ACL: group_acl(5, 10)}, journal), ("var/log/journal/x", {}, journal), ("var/log/audit", {}, journal),
                          ("var/lib/tpm2-tss/system/keystore", {}, {DEFAULT: group_acl(5, 985)}), ("var/lib/tpm2-tss/system", {}, store)):
            with self.subTest(rel=rel, a=a, b=b):
                self.reported(rel, d(**a), d(**b), f"xattrs: {rel} (")

    def again(self, rel, a, b, who):
        """The change from A to B of REL is WHO's, where REL was written again."""
        for then in AGAIN[1:]:
            self.passes(rel, row(**a), row(**{**b, **then}), f"metadata: {who} (1): expected")
        self.reported(rel, row(**a), row(**b), "changed: " if {k: a.get(k) for k in ("mode", "uid", "gid")} != {k: b.get(k) for k in ("mode", "uid", "gid")} else "xattrs: ")

    def test_journald(self):
        # aerynos-2026.11-20261118-165316 (its groups' ACL too), and as ever.
        d = "var/log/journal/32984b89bf5845c38eff22b4f43d5b3c"
        rights = lambda wheel, mask=4, *more: acl((1, 6), (4, wheel), (8, wheel, 16), (8, 4, 28), *more, (16, mask), (32, 0))
        base = dict(mode="0o100640", gid=999, **{LABEL: label("var_log_t")})
        was = {**base, M.CRTIME: b"\1" * 8, ACL: rights(4)}
        anew = {**was, M.CRTIME: b"\2" * 8}
        for rel in (f"{d}/system.journal", f"{d}/user-1000.journal"):
            self.again(rel, was, anew, "journald made its journal anew")
            self.again(rel, was, {**anew, ACL: rights(5)}, "journald made its journal anew")
            self.again(rel, {**was, M.XFS_ACL: b"x"}, {**anew, ACL: rights(5), M.XFS_ACL: b"y"}, "journald made its journal anew")
        rel = f"{d}/system.journal"
        for b in ({**anew, "mode": "0o100600"}, {**anew, "uid": 1000}, {**anew, "gid": 0}, {**anew, LABEL: label("var_t")}, {**anew, "user.x": b"1"},
                  {**anew, ACL: rights(4, 6)}, {**anew, ACL: rights(5, 5)}, {**anew, ACL: rights(4, 4, (8, 4, 1000))}, {**anew, M.XFS_ACL: b"x"},
                  {k: v for k, v in anew.items() if k != ACL}, {k: v for k, v in was.items() if k != M.CRTIME}, {**was, ACL: rights(5)}):
            with self.subTest(b=b):
                rc, out = self.compare({rel: row(**was)}, {rel: row(**{**b, "extra": "bb"})})
                self.assertEqual(rc, 1, out)
        for rel in (f"{d}/x.journal", f"{d}/system@1.journal", "var/log/system.journal", "var/lib/x/system.journal"):
            self.reported(rel, row(**was), row(**{**anew, "extra": "bb"}), f"xattrs: {rel} ({M.CRTIME}: ")

    def test_a_containers_journald(self):
        # vanilla-3.0-20261117-132713 (x13, 2026-12-31): Vanilla OS's VSO.
        d = f"home/m/.local/share/containers/storage/overlay/{'18ac' * 16}/diff/var/log/journal/5c08b5d81f3249c3b700848de83d3054"
        was, now = {M.CRTIME: b"\1" * 8}, {M.CRTIME: b"\2" * 8}
        for rel in (f"{d}/system.journal", f"{d}/user-1000.journal", f"{d}/system.journal".replace("/diff/", "/diff1/")):
            self.again(rel, was, now, "journald in a user's container made its journal anew")
        for rel in (f"{d}/x.journal", f"{d}/system.journal".replace("/diff/", "/work/"), f"srv/{d}/system.journal"):
            self.reported(rel, row(**was), row(**{**now, "extra": "bb"}), f"xattrs: {rel} ({M.CRTIME}: ")
        self.reported(f"{d}/system.journal", row(**was), row(**{**now, "uid": 1000, "extra": "bb"}), "changed: ")

    def test_gnome_softwares_icons(self):
        # The same run.
        d = "home/m/.cache/gnome-software/icons"
        rel, was, now = f"{d}/2f0a0258-org.gnome.Connections.png", {M.ETAG: b'"6aed9737-3cc0"'}, {M.ETAG: b'"6af4bc32-3cc0"'}
        self.again(rel, was, now, "GNOME Software fetched its icons again")
        for a, b in ((was, {}), ({}, now), (was, {**now, "user.x": b"1"})):
            self.reported(rel, row(**a), row(**{**b, "extra": "bb"}), f"xattrs: {rel} (")
        self.reported("home/m/x.png", row(**was), row(**{**now, "extra": "bb"}), "xattrs: home/m/x.png (")

    def test_dnf5s_log(self):
        # fedora-45-20261120-053419.
        was, now = {LABEL: label("var_log_t")}, {LABEL: label("rpm_log_t")}
        for rel in ("var/log/dnf5.log", "var/log/dnf5.log.1"):
            self.again(rel, was, now, "dnf5 made its log anew, with the policy's label")
            self.reported(rel, row(**now), row(**{**was, "extra": "bb"}), f"xattrs: {rel} (")
            self.reported(rel, row(**was), row(extra="bb"), f"xattrs: {rel} (")
        self.reported("var/log/x.log", row(**was), row(**{**now, "extra": "bb"}), "xattrs: var/log/x.log (")

    def test_cupsds_printers(self):
        # easyos-7.5.3-20261212-192358's upper, as / there.
        for rel in ("etc/cups/printers.conf", "etc/cups/printers.conf.O"):
            self.again(rel, {M.OVL_ORIGIN: b"lower"}, {}, "cupsd made its printers.conf anew, copied up from no lower layer")
            for a, b in (({}, {M.OVL_ORIGIN: b"x"}), ({M.OVL_ORIGIN: b"x"}, {M.OVL_ORIGIN: b"y"}), ({M.OVL_ORIGIN: b"x", "user.x": b"1"}, {})):
                self.reported(rel, row(**a), row(**{**b, "extra": "bb"}), f"xattrs: {rel} (")
        self.reported("etc/cups/cupsd.conf", row(**{M.OVL_ORIGIN: b"x"}), row(extra="bb"), "xattrs: ")

    def test_loads_boot_stage(self):
        # gentoo-2.18-20261201-135939.
        rel, was, now = "boot/initramfs-6.18.40-gentoo-dist.img", FILE, "0o100600"
        self.again(rel, dict(mode=was), dict(mode=now), "load's dracut made the initramfs again, 0600")
        for a, b in ((row(now), row(was, extra="bb")), (row(was), row(now, uid=5, extra="bb")), (row(was), row("0o100666", extra="bb"))):
            self.reported(rel, a, b, f"changed: {rel} (")
        # What grub-install and update-grub make anew has the source's mode
        # (bko-holt grub-meta; 0664 in zorin-18-20261116-181641 and MX): a
        # new content passes, another mode doesn't.
        for rel in [f"boot/grub/x86_64-efi/{f}" for f in ("core.efi", "grub.efi", "load.cfg", "normal.mod")] + [
                "boot/grub/i386-pc/core.img", "boot/grub/grub.cfg"]:
            rc, out = self.compare({rel: row("0o100664")}, {rel: row("0o100664", extra="bb")})
            self.assertEqual(rc, 0, out)
            self.reported(rel, row("0o100664"), row(extra="bb"), f"changed: {rel} (mode ")
        self.reported("boot/vmlinuz-6.18", row("0o100664"), row(extra="bb"), "changed: boot/vmlinuz-6.18 (mode ")

    def test_loads_own_log(self):
        # aerynos-2026.11-20261118-165316: the source was itself restored, by a
        # bko-holt whose log was 0755 and 0644.
        d, f, d0700, f0600 = "var/log/bko-holt", "var/log/bko-holt/load.log", "0o40700", "0o100600"
        made, replaced = "load's log-copy made its log's directory 0700 (1): expected", "load's log-copy replaced an older bko-holt's log, 0600 (1): expected"
        rc, out = self.compare({d: row(DIR), f: row()}, {d: row(d0700, mtime=LATER), f: row(f0600, mtime=LATER, extra="bb")})
        self.assertEqual(rc, 0, out)
        self.assertIn(made, out)
        self.assertIn(replaced, out)
        # Nothing copied, the other way round, another mode or owner, another label.
        for a, b in ((row(DIR), row(d0700)), (row(d0700), row(DIR, mtime=LATER)), (row(DIR), row("0o40777", mtime=LATER)), (row(DIR), row(d0700, 5, mtime=LATER))):
            self.reported(d, a, b, f"changed: {d} (")
        for a, b in ((row(), row(f0600)), (row(f0600), row(extra="bb")), (row(), row("0o100666", extra="bb")), (row(), row(f0600, 5, extra="bb"))):
            self.reported(f, a, b, f"changed: {f} (")
        self.reported(f, row(**{LABEL: label("var_log_t")}), row(f0600, extra="bb", **{LABEL: label("unlabeled_t")}), f"xattrs: {f} (")
        # No other log, nor another file beside it.
        for rel in ("var/log/x.log", "var/log/bko-holt/x", "var/log/bko-holt/sub/load.log", "home/m/var/log/bko-holt/load.log"):
            self.reported(rel, row(), row(f0600, extra="bb"), f"changed: {rel} (mode 0o100644 -> 0o100600)")
        self.reported("var/log/x", row(DIR), row(d0700, mtime=LATER), "changed: var/log/x (mode ")

    def test_as_the_running_system_has_it(self):
        # deepin's var is persistent/var: accounts-daemon's file is there.
        head = f"{M.DEEPIN_DEFAULT}\t{json.dumps({'ext': 'x', 'etc': [], 'usr': [], 'opt': []})}\n"
        rel = "persistent/var/lib/AccountsService/users/m"
        self.passes(rel, row(), row("0o100600"), "accounts-daemon", head=head)
        self.reported("persistent/var/lib/x", row(), row("0o100600"), "changed: persistent/var/lib/x (mode ", head=head)

    def test_a_relabelling_boot(self):
        """The baseline's /.autorelabel, gone since: the labels are that
        boot's, anywhere, and nothing else is."""
        mark = {M.RELABEL_MARK: row()}
        a = {p: row(**{LABEL: label("unlabeled_t")}) for p in ("usr/bin/x", "var/lib/x")}
        b = {p: row(**{LABEL: label("bin_t")}) for p in a}
        rc, out = self.compare({**a, **mark}, b)
        self.assertEqual(rc, 0, out)
        self.assertIn("SELinux: the baseline has .autorelabel", out)
        for old, new, lines in ((a, b, ["xattrs: usr/bin/x (", "xattrs: var/lib/x ("]), ({**a, **mark}, {**b, **mark}, ["xattrs: usr/bin/x ("]),
                                ({**a, **mark}, {p: row() for p in a}, ["xattrs: usr/bin/x (", "xattrs: var/lib/x ("]),
                                ({**a, **mark}, {**b, "var/lib/x": row("0o100600", **{LABEL: label("bin_t")})}, ["changed: var/lib/x (mode "]),
                                ({**a, **mark}, {**b, "var/lib/x": row(**{LABEL: label("bin_t"), "user.x": b"1"})}, ["xattrs: var/lib/x ("])):
            with self.subTest(old=old, new=new):
                rc, out = self.compare(old, new)
                self.assertEqual(rc, 1, out)
                for line in lines:
                    self.assertIn(f"\n{line}", out)

    def test_the_labels_a_relabelling_boot_leaves(self):
        """The policy's types: never none or unlabeled_t, on no path, and under
        /boot, where they are known, no other than those."""
        def relabelled(rel, was, now):
            return self.compare({rel: was, M.RELABEL_MARK: row()}, {rel: now})
        rows = lambda **types: {k: row(**({LABEL: label(t)} if t else {})) for k, t in types.items()}
        r = rows(bare="", lost="unlabeled_t", boot="boot_t", usr="usr_t", shadow="etc_shadow_t", map="system_map_t", fat="dosfs_t", found="lost_found_t")
        k, m, esp, found = "boot/vmlinuz-6", "boot/System.map-6", "boot/efi/EFI/fedora/shimx64.efi", "boot/lost+found"
        for rel, was, now in (("usr/bin/x", "bare", "usr"), ("usr/bin/x", "lost", "usr"), ("etc/shadow", "usr", "shadow"), (k, "bare", "boot"), (k, "lost", "boot"),
                              (k, "usr", "boot"), (m, "bare", "map"), (esp, "bare", "fat"), (found, "bare", "found"), (found, "lost", "found")):
            with self.subTest(rel=rel, was=was, now=now):
                rc, out = relabelled(rel, r[was], r[now])
                self.assertEqual(rc, 0, out)
                self.assertIn("xattrs: 1, of which unexpected: 0\n", out)
        for rel, was, now in (("usr/bin/x", "usr", "lost"), ("usr/bin/x", "bare", "lost"), ("usr/bin/x", "usr", "bare"), ("var/lib/x", "usr", "lost"),
                              (k, "boot", "lost"), (k, "bare", "lost"), (k, "boot", "bare"), (k, "boot", "shadow"), (k, "bare", "shadow"), (k, "boot", "fat"),
                              (k, "bare", "found"), (esp, "fat", "lost"), (esp, "fat", "bare")):
            with self.subTest(rel=rel, was=was, now=now):
                rc, out = relabelled(rel, r[was], r[now])
                self.assertEqual(rc, 1, out)
                self.assertIn(f"\nxattrs: {rel} (", out)
        user = row(**{LABEL: label("unlabeled_t", "unconfined_u")})
        self.assertEqual(relabelled("usr/bin/x", r["lost"], user)[0], 1)
        self.assertEqual(relabelled("usr/bin/x", r["usr"], row(**{LABEL: b"usr_t"}))[0], 1)

    def test_what_a_relabelling_boot_leaves_without_a_label(self):
        """The policy's <<none>> paths, as the installer's leftovers of
        nobara-44-20261221-070911: the kernel lists no label there, so they
        are as they were.  An unlabeled_t it does list is a stored one."""
        lost = label("unlabeled_t")
        for listed, want in (([], "-"), (["user.x"], "user.x=" + base64.b64encode(b"1").decode())):
            with mock.patch.object(M.os, "listxattr", lambda p, follow_symlinks: listed, create=True), \
                    mock.patch.object(M.os, "getxattr", lambda p, n, follow_symlinks: lost if n == LABEL else b"1", create=True):
                self.assertEqual(M.xattrs("mnt/sysroot/var"), want)
        left = {"mnt/sysroot/var": row(DIR), "mnt/sysroot/var/lib/dnf/system-repo.lock": row(), "media/m/x": row()}
        rc, out = self.compare({**left, "mnt/sysroot": row(DIR), M.RELABEL_MARK: row()}, {**left, "mnt/sysroot": row(DIR, **{LABEL: label("mnt_t")})})
        self.assertEqual(rc, 0, out)
        self.assertIn("xattrs: 1, of which unexpected: 0\n", out)
        for rel in left:
            for was, now in ((row(), row(**{LABEL: lost})), (row(**{LABEL: label("mnt_t")}), row(**{LABEL: lost})), (row(**{LABEL: label("mnt_t")}), row())):
                with self.subTest(rel=rel, was=was, now=now):
                    rc, out = self.compare({rel: was, M.RELABEL_MARK: row()}, {rel: now})
                    self.assertEqual(rc, 1, out)
                    self.assertIn(f"\nxattrs: {rel} (", out)

    def test_the_other_metadata_rules(self):
        """load's setfiles under /boot, btrfs's compression property and
        fwupd's 0640 go on being expected."""
        a, b = row(), row(**{M.BTRFS_COMPRESSION: b"zstd"})
        a[8] = b[8] = "0x4"
        self.passes("usr/bin/x", a, b, "btrfs: 1 regular files")
        self.passes(M.FWUPD_CONF, row(), row("0o100640"), "fwupd: its start made")

    def test_the_labels_of_boot(self):
        """The policy's, or the source's type with another user; not none,
        unlabeled_t or another type, nor another attribute with it, nor any
        label where the source had none."""
        k, m = "boot/vmlinuz-6.12", "boot/System.map-6.12"
        bare, usr = row(), row(**{LABEL: label("usr_t")})
        boot, other = row(**{LABEL: label("boot_t")}), row(**{LABEL: label("boot_t", "unconfined_u")})
        lost = row(**{LABEL: label("unlabeled_t")})
        for rel, a, b in ((k, usr, boot), (k, lost, boot), (k, boot, other), (m, usr, row(**{LABEL: label("system_map_t")})),
                          (k, usr, row(**{LABEL: label("usr_t", "unconfined_u")})), ("boot", row(DIR, **{LABEL: label("default_t")}), row(DIR, **{LABEL: label("boot_t")}))):
            with self.subTest(rel=rel, a=a, b=b):
                self.passes(rel, a, b, "xattrs: 1, of which unexpected: 0\n")
        for a, b in ((boot, bare), (usr, bare), (bare, boot), (boot, lost), (bare, lost), (boot, usr), (lost, row(**{LABEL: label("unlabeled_t", "unconfined_u")})),
                     (boot, row(**{LABEL: b"boot_t"})), (usr, row(**{LABEL: label("boot_t"), "user.x": b"1"}))):
            with self.subTest(a=a, b=b):
                self.reported(k, a, b, f"xattrs: {k} (")
        self.reported("usr/bin/x", usr, boot, "xattrs: usr/bin/x (")


class Gone(Case):
    """What the restored system lacks: GONE's, not all that EXPECTED takes."""

    def lacks(self, rel, rc, r=None, others=None):
        got, out = self.compare({**(others or {}), rel: r or row()}, others or {})
        self.assertEqual(got, rc, f"{rel}: {out}")
        self.assertIn(f"missing: 1, of which unexpected: {rc}\n", out)

    def test_what_never_came_back(self):
        for rel in ("var/lib/NetworkManager", "var/lib/NetworkManager/secret_key", "var/lib/selinux/targeted/active/policy.kern", "var/lib/AccountsService/users/m",
                    "var/lib/bluetooth/00:11/settings", "var/lib/fwupd/pending.db", "var/lib/snapd/state.json", "var/spool/cron/crontabs/m", "var/spool/cron", "var/log/wtmp", "var/log/journal",
                    "var/log/journal/32984b89bf5845c38eff22b4f43d5b3c/system.journal", "var/log/dpkg.log", "var/backups/dpkg.status", "home/m/.config/autostart/x.desktop",
                    "home/m/.local/share/keyrings/login.keyring", "home/m/.local/share/flatpak/app/org.x/current", "home/m/.bash_history", "root/.config/x", "root/.ssh/known_hosts",
                    "etc/NetworkManager/system-connections/wifi.nmconnection", "etc/cups/printers.conf", "etc/ssh/ssh_host_rsa_key", "etc/resolv.conf", "etc/selinux/x/active/y",
                    "boot/grub/grub.cfg", "boot/grub/x86_64-efi/core.efi", "boot/initramfs-6.18.40.img", "boot/loader/entries/x.conf", "boot/efi/EFI/debian/shimx64.efi",
                    # What else Steam has there, its container's runtime too.
                    STEAM + "steam.sh", STEAM + "userdata/1/config/localconfig.vdf", STEAM + "config/htmlcache/Default/Cookies", STEAM + "steamapps/common/game/x",
                    STEAM + "steamrt64/pv-runtime/steam-runtime-steamrt/var", STEAM + "steamrt64/pv-runtime/steam-runtime-steamrt/var/.ref",
                    "swapfile", "var/snap/x/1/y", "usr/bin/x"):
            with self.subTest(rel=rel):
                self.lacks(rel, 1)

    def test_what_boots_removed(self):
        """Of the kept runs, by the run or the program."""
        for rel in ("tmp/systemd-private-620465e52bf34d8fa9846747f1d715c7-colord.service-1I70uy/tmp", "var/tmp/flatpak-cache-X", "var/cache/apt/archives/partial",
                    "root/.cache/keyring-4B2S01", "home/m/.cache/x", "var/lib/lightdm/.cache/x", "home/m/.local/share/gvfs-metadata/root-be827500.log",
                    "var/lib/lightdm/.local/share/gvfs-metadata/root-1be0d2a1.log", "home/default/.config/pearOS NiceC0re Installer/blob_storage/9ab6140f",
                    "home/m/.local/share/flatpak/repo/tmp/staging-e8e23e72/x", "home/m/.local/share/gnome-shell/notifications", "var/lib/chrony/192.0.2.1.nts",
                    "var/lib/snapd/maintenance.json", "var/lib/sudo/ts/1000", "var/vlogs/x", "boot/grub/grub-btrfs.cfg", "boot/grub/locale/en_AU.mo", "boot/grub2/i386-pc/pkcs1_v15.mod",
                    STEAM + "steamrt64/pv-runtime/steam-runtime-steamrt/var/tmp-FWNC03", STEAM + "steamrt64/pv-runtime/steam-runtime-steamrt/var/tmp-FWNC03/usr/bin/x",
                    STEAM + "config/htmlcache/Default/blob_storage/e21819ab-b720-439e-835d-066a619730e3",
                    STEAM + "appcache/httpcache/3f/3f1c0e5b_0", STEAM + "config/htmlcache/Default/Code Cache/js/b0236e0ed9ec20d2_0",
                    STEAM + "config/htmlcache/Default/Cache/Cache_Data/4d83a13063b5ccd8_0", STEAM + "config/htmlcache/GrShaderCache/f_000001",
                    # Not seen, but surely removed.
                    STEAM + "steamapps/common/SteamLinuxRuntime_sniper/var/tmp-ABCDEF/x", "var/lib/x/db.sqlite-wal", "home/m/.config/x/y.db-journal", "usr/lib/sysimage/rpm/rpmdb.sqlite-shm", "var/log/syslog.7", "var/log/apt/term.log.12.gz",
                    "var/log/dnf.log-20261101", "var/log/journal/32984b89bf5845c38eff22b4f43d5b3c/system@00065a.journal", "var/log/journal/32984b89/user-1000@1-2.journal~",
                    "var/crash/_usr_bin_x.0.crash", "var/spool/cups/d00001-001", "etc/cups/ppd/HP.ppd", "var/backups/dpkg.status.6.gz", "boot/efi/loader/entries/x+3.conf", "swapfile/2"):
            with self.subTest(rel=rel):
                self.lacks(rel, 0)

    def test_the_menu_of_snapshots_that_came_back(self):
        """grub-btrfs's goes only with the snapshots."""
        menu, slot = "boot/grub/grub-btrfs.cfg", {".snapshots/1/snapshot": row(DIR)}
        self.lacks(menu, 1, others=slot)
        rc, out = self.compare({menu: row(), **slot}, {})
        self.assertNotIn(menu, [x.removeprefix("missing: ") for x in out.splitlines()])

    def test_a_users_journal_archived(self):
        """aeon-20261121-20261123-134515 (a100, 2027-01-01): gone only when
        its archive, the same journal by its CRTIME, is there instead."""
        d = "var/log/journal/53f215921c464e728effbc5427ffc73b"
        rel, offline, odd = f"{d}/user-1000.journal", f"{d}/user-1000@{'5c' * 16}-00000000000012ab-000660f152ef46b3.journal", f"{d}/user-1000@000660f152ef46b3-c3c2062008f47781.journal~"
        was = dict(mode="0o100640", gid=475, size=8388608, **{LABEL: label("var_log_t"), ACL: acl((1, 6), (4, 4, 1000), (4, 5), (16, 4), (32, 0)), M.CRTIME: b"\1" * 8})
        now = {**was, "extra": "bb", "mtime": LATER}
        for name in (offline, odd):
            for b in (now, {**now, M.BTRFS_COMPRESSION: b"zstd"}, {**now, "size": 4194304}):
                rc, out = self.compare({rel: row(**was)}, {name: row(**b)})
                self.assertEqual(rc, 0, out)
                self.assertIn("missing: 1, of which unexpected: 0\n", out)
                self.assertIn(f"journald: {rel} is gone under that name, archived as {os.path.basename(name)} ", out)
        lost = {"no archive": {},
                "another journal's": {offline: row(**{**now, M.CRTIME: b"\2" * 8})},
                "no creation time": {offline: row(**{k: v for k, v in now.items() if k != M.CRTIME})},
                "another user's": {offline.replace("user-1000", "user-1001"): row(**now)},
                "the system's": {offline.replace("user-1000", "system"): row(**now)},
                "another machine's": {offline.replace("53f2", "53f3"): row(**now)},
                "another name": {f"{d}/user-1000@x.journal": row(**now)},
                "empty": {offline: row(**{**now, "size": 0})},
                "another mode": {offline: row(**{**now, "mode": "0o100600"})},
                "another owner": {offline: row(**{**now, "uid": 1000})},
                "another group": {offline: row(**{**now, "gid": 0})},
                "another label": {offline: row(**{**now, LABEL: label("var_t")})},
                "no ACL": {offline: row(**{k: v for k, v in now.items() if k != ACL})}}
        for why, new in lost.items():
            with self.subTest(why=why):
                rc, out = self.compare({rel: row(**was)}, new)
                self.assertEqual(rc, 1, out)
                self.assertIn(f"\nmissing: {rel}\n", out)
        # An archive the baseline had already isn't this one's.
        rc, out = self.compare({rel: row(**was), offline: row(**now)}, {offline: row(**now)})
        self.assertEqual(rc, 1, out)
        # A baseline's journal without a creation time can't be told, and the
        # system's, which journald always makes again, has no such rule.
        none = {k: v for k, v in was.items() if k != M.CRTIME}
        self.assertEqual(self.compare({rel: row(**none)}, {offline: row(**none)})[0], 1)
        self.assertEqual(self.compare({f"{d}/system.journal": row(**was)}, {offline.replace("user-1000", "system"): row(**now)})[0], 1)

    def test_a_steam_client_that_updated_itself(self):
        """What the update removes, and only of a client that did: its
        package/ has another manifest, or one of another channel."""
        gone = {p: row("0o100755", 1000, 1000) for p in VERSIONED}
        for now in ({CLIENT: row(extra="bb", mtime=LATER)}, {CLIENT: row(), CLIENT.replace("stable", "publicbeta"): row()}):
            with self.subTest(now=list(now)):
                rc, out = self.compare({**gone, CLIENT: row()}, now)
                self.assertEqual(rc, 0, out)
                self.assertIn(f"Steam: the client in {STEAM[:-1]} has updated itself since the backup (package/ has another manifest), so {len(gone)} files gone", out)
        # The same client (its manifest at most written again), no manifest,
        # another user's client that updated itself.
        other = CLIENT.replace("deck", "m", 1)
        for was, now in (({CLIENT: row()}, {CLIENT: row()}), ({CLIENT: row()}, {CLIENT: row(mtime=LATER)}), ({CLIENT: row()}, {}), ({}, {}),
                         ({CLIENT: row(), other: row()}, {CLIENT: row(), other: row(extra="bb")})):
            with self.subTest(was=list(was), now=list(now)):
                rc, out = self.compare({**gone, **was}, now)
                self.assertEqual(rc, 1, out)
                for p in gone:
                    self.assertIn(f"\nmissing: {p}\n", out)

    def test_what_an_updated_steam_client_keeps(self):
        """A user's files, the settings, the games, and what of the client's
        isn't named for a version."""
        for rel in [STEAM + p for p in (
                "steam.sh", "userdata/1/config/localconfig.vdf", "userdata/1/760/remote/20261215064141_1.jpg", "config/config.vdf", "config/loginusers.vdf",
                "config/htmlcache/Default/Cookies", "config/htmlcache/Default/Local Storage/leveldb/000003.log", "steamapps/appmanifest_620.acf",
                "steamapps/common/game/libavcodec.so.62", "steamapps/common/game/1234.js", "compatibilitytools.d/GE-Proton9-1/files/lib/libx.so.1",
                "steamui/library.js", "steamui/skins/1234.js", "steamui/css/library.custom.css", "steamui/index.html", "steamrt64/steam", "steamrt64/libcef.so",
                "package/beta", "package/x.zip", "package/steam_client_steamdeck_stable_ubuntu12.installed", "controller_base/templates/mine_1.vdf")] + [
                RUNTIME + "run", RUNTIME + "var/.ref", RUNTIME + "pressure-vessel/metadata/packages.txt", "home/deck/steamui/4135.js",
                "home/deck/Documents/libx.so.1", "usr/lib/libavcodec.so.62"]:
            with self.subTest(rel=rel):
                rc, out = self.compare({rel: row(), CLIENT: row()}, {CLIENT: row(extra="bb")})
                self.assertEqual(rc, 1, out)
                self.assertIn("missing: 1, of which unexpected: 1\n", out)

    def test_what_an_updated_steam_client_wrote(self):
        """New files and other bytes, as ever; and 0755, where Valve's image
        had 0700, on a file the update brought back, whatever its name.  No
        other metadata, and nothing of a user's."""
        was, now = {CLIENT: row()}, {CLIENT: row(extra="bb")}
        own = dict(uid=1000, gid=1000)
        chunk, image = STEAM + "steamui/4006.js", row("0o100700", **own)
        for rel in (STEAM + "steamrt64/steam", STEAM + "steam.sh", chunk):
            rc, out = self.compare({**was, rel: row("0o100755", **own)}, {**now, rel: row("0o100755", size=9, mtime=LATER, extra="bb", **own), rel + ".new": row(**own)})
            self.assertEqual(rc, 0, out)
        plain = [STEAM + p for p in ("steamui/library.js", "steamui/steamaudio.js", "steam/cached/windowscompat.res", "steamrt64/steam", "steam.sh")]
        for rel in [chunk, *plain]:
            for b in (row("0o100755", **own), row("0o100755", size=9, mtime=LATER, extra="bb", **own)):
                with self.subTest(rel=rel, b=b):
                    rc, out = self.compare({**was, rel: image}, {**now, rel: b})
                    self.assertEqual(rc, 0, out)
        lib, user = plain[0], ["config/config.vdf", "userdata/1/config/x", "steamapps/common/game/run.sh", "compatibilitytools.d/GE-Proton9-1/proton"]
        for rel, a, b, n in (*((STEAM + p, image, row("0o100755", **own), now) for p in user), (lib, image, row("0o100755", **own), was),
                             (lib, image, row("0o100777", **own), now), (lib, image, row("0o100755"), now), (lib, row("0o100600", **own), row("0o100755", **own), now),
                             (lib.replace("deck", "m", 1), image, row("0o100755", **own), now), ("home/deck/.local/share/x", image, row("0o100755", **own), now),
                             (chunk, image, row("0o100755", **own), was), (chunk, image, row("0o100777", **own), now), (chunk, image, row("0o100755"), now),
                             (chunk, row("0o100755", **own), image, now)):
            with self.subTest(rel=rel, a=a, b=b, n=n):
                rc, out = self.compare({**was, rel: a}, {**n, rel: b})
                self.assertEqual(rc, 1, out)
                self.assertIn(f"\nchanged: {rel} (", out)

    def test_a_systems_own_list_goes_on(self):
        self.lacks("nix/var/nix/temproots/1714", 0, others={"etc/NIXOS": row()})
        self.lacks("var/run/bs1-cron/6415", 0, others={M.FREEBSD_SOURCE: row()})
        self.lacks("var/lib/x", 1, others={"etc/NIXOS": row()})

    def test_udisks_mount_points(self):
        """zorin-18-20261116-181641 on x13, 2027-01-02: backed up with one
        drive and stick in, verified with others."""
        head = f"{M.PASSWD_USERS}\t" + json.dumps({"root": 0, "m": 1000}) + "\n"
        user = row("0o40750", size=4096, **{ACL: acl((1, 7), (2, 5, 1000), (4, 5), (16, 5), (32, 0))})
        point = row("0o40700", size=4096)
        state, gone, new = M.UDISKS_STATE, "media/m/mybig512", "media/m/Ubuntu-Server 26.10 amd64"
        was = {"media/m": user, state: row(), gone: point, "media/m/BACKOTTER": point}
        now = {"media/m": user, state: row(extra="bb"), new: point, "media/m/BACKOTTER": point}
        rc, out = self.compare(was, now, head=head)
        self.assertEqual(rc, 0, out)
        self.assertIn("missing: 1, of which unexpected: 0\n", out)
        self.assertIn("added: 1, of which unexpected: 0\n", out)
        self.assertIn(f"udisks: {gone}, an empty mount point of udisksd's, is gone", out)
        self.assertIn(f"udisks: {new}, an empty mount point of udisksd's, is new", out)

        def but(d, *without, **rows):
            return {**{k: v for k, v in d.items() if k not in without}, **rows.get("more", {})}
        other = row("0o40750", size=4096, **{ACL: acl((1, 7), (2, 5, 1001), (4, 5), (16, 5), (32, 0))})
        for why, a, b, line in (
                ("held a file", but(was, more={gone + "/x": row()}), now, f"missing: {gone}"),
                ("has a file", was, but(now, more={new + "/x": row()}), f"added: {new}"),
                ("mode, gone", but(was, more={gone: row(DIR)}), now, f"missing: {gone}"),
                ("mode, new", was, but(now, more={new: row(DIR)}), f"added: {new}"),
                ("owner, gone", but(was, more={gone: row("0o40700", uid=1000)}), now, f"missing: {gone}"),
                ("owner, new", was, but(now, more={new: row("0o40700", uid=1000)}), f"added: {new}"),
                ("attributes", but(was, more={gone: row("0o40700", **{"user.x": b"1"})}), now, f"missing: {gone}"),
                ("a file", but(was, more={gone: row("0o100700")}), now, f"missing: {gone}"),
                ("another's directory", but(was, more={"media/m": other}), but(now, more={"media/m": other}), f"missing: {gone}"),
                ("no record before", but(was, state), now, f"missing: {gone}"),
                ("the record as it was", was, but(now, more={state: row()}), f"missing: {gone}"),
                ("the record lost", was, but(now, state), f"missing: {gone}"),
                ("no record now", was, but(now, state), f"added: {new}"),
                ("elsewhere", but(was, more={"mnt/m/x": point}), now, "missing: mnt/m/x"),
                ("deeper", but(was, more={"media/m/a/b": point}), now, "missing: media/m/a/b")):
            with self.subTest(why=why):
                rc, out = self.compare(a, b, head=head)
                self.assertEqual(rc, 1, out)
                self.assertIn(f"\n{line}\n", out)

    def test_by_the_path_the_running_system_has(self):
        # deepin's var and homes.
        head = f"{M.DEEPIN_DEFAULT}\t{json.dumps({'ext': 'x', 'etc': [], 'usr': [], 'opt': []})}\n"
        for rel, rc in (("persistent/var/lib/sudo/ts/1000", 0), ("persistent/var/lib/x", 1)):
            got, out = self.compare({rel: row()}, {}, head=head)
            self.assertEqual(got, rc, out)


if __name__ == "__main__":
    unittest.main()
