"""The families registry (bs2lib/families/__init__.py; docs/design/bs2-all.md,
"The family interface (A1)"): discovery, one family per corpus dump, each
Linux guest's family and traits, PLANNED for the rest, the conflicts it
refuses; then the golden case hashes.  (test_family_smoke.py: the smoke run
over every Linux corpus dump.)"""

import fcntl
import glob
import json
import os
import tempfile
import unittest
from unittest import mock

import corpus_cases as K
from bs2lib import case as C, dumpx, edits as E, families as F, rules, tables
from bs2lib.families import Family, Quirk, Trait
from bs2lib.families.base import Module

# What each Linux corpus guest is: its family, then its traits (sorted by name).
EXPECTED = {
    "aerynos": ("linux", ["systemd-boot"]),
    "alpine324": ("alpine", []),
    "anduinos2": ("linux", ["dracut"]),
    "arch": ("linux", ["mkinitcpio"]),
    "artix-dinit": ("linux", ["mkinitcpio"]),
    "artix-s6": ("linux", ["mkinitcpio"]),
    "biglinux": ("linux", ["grub_upstream", "mkinitcpio"]),
    "cachyos": ("linux", ["mkinitcpio"]),
    "cachyos-zfs": ("linux", ["limine", "mkinitcpio"]),
    "chimera": ("linux", ["initramfs-tools"]),
    "chimera-uefi": ("linux", ["initramfs-tools", "systemd-boot"]),
    "chimera-zfs": ("linux", ["grub_upstream", "initramfs-tools"]),
    "debian12": ("linux", ["initramfs-tools"]),
    "debian13": ("linux", ["initramfs-tools"]),
    "debian13-stack": ("linux", ["initramfs-tools"]),
    "debian13-zfs": ("linux", ["initramfs-tools"]),
    # deepin 25: no --reformat (the deepin trait); its initramfs-tools is its base's.
    "deepin25": ("linux", ["deepin", "initramfs-tools"]),
    "devuan6": ("linux", ["initramfs-tools"]),
    "elementary8": ("linux", ["initramfs-tools"]),
    "elementary8-luks": ("linux", ["initramfs-tools"]),
    "endeavouros": ("linux", ["dracut", "systemd-boot"]),
    "endeavouros-grub": ("linux", ["dracut", "grub_upstream"]),
    "fedora44": ("linux", ["dracut", "systemd-boot"]),
    "fedora44-raid": ("linux", ["dracut", "systemd-boot"]),
    "fedora44-uefi": ("linux", ["dracut", "systemd-boot"]),
    "garuda": ("linux", ["dracut", "grub_upstream", "snapper"]),
    "gentoo": ("linux", ["dracut", "grub_upstream"]),
    "gentoo-systemd": ("linux", ["dracut", "grub_upstream"]),
    "kali": ("linux", ["initramfs-tools"]),
    "kinoite44": ("linux", ["ostree"]),
    "manjaro": ("linux", ["grub_upstream", "mkinitcpio"]),
    "mint22": ("linux", ["initramfs-tools"]),
    "mx25": ("linux", ["initramfs-tools"]),
    "neon24": ("linux", ["initramfs-tools"]),
    "nixos2605": ("nixos", []),
    "omarchy": ("linux", ["limine", "mkinitcpio", "snapper"]),
    "pikaos4": ("linux", ["booster", "refind"]),
    "pikaos4-luks": ("linux", ["booster", "refind"]),
    "pop24": ("linux", ["initramfs-tools", "systemd-boot"]),
    "proxmox9": ("linux", ["initramfs-tools", "proxmox-boot", "systemd-boot"]),
    "proxmox9-mirror": ("linux", ["initramfs-tools", "proxmox-boot", "systemd-boot"]),
    "rocky10": ("linux", ["dracut", "systemd-boot"]),
    "rocky10-lvm": ("linux", ["dracut", "systemd-boot"]),
    "rocky10-raid5": ("linux", ["dracut", "systemd-boot"]),
    # clr-boot-manager's systemd-boot entries; its initrds are prebuilt (no generator trait).
    "solus49": ("linux", ["systemd-boot"]),
    "tumbleweed": ("linux", ["dracut", "snapper"]),
    "ubuntu24": ("linux", ["initramfs-tools"]),
    "ubuntu26-luks": ("linux", ["dracut"]),
    "ubuntu26-raid": ("linux", ["dracut"]),
    "ubuntu26-uefi": ("linux", ["dracut"]),
    "ubuntu26-zfs": ("linux", ["dracut"]),
    "ubuntu26-zfsmirror": ("linux", ["dracut"]),
    "vanilla3": ("linux", ["abroot", "initramfs-tools", "lvm-thin"]),
    "void-musl": ("linux", ["dracut"]),
    "zorin18": ("linux", ["initramfs-tools"]),
}

# The non-Linux corpus guests: no family yet, SKIPPED with the piece that builds it.
PLANNED_GUESTS = {
    "alpinebsd": "A4", "dragonfly6": "A4", "freebsd14": "A4", "freebsd15": "A4", "freebsd15-geli": "A4",
    "freebsd15-mirror": "A4", "ghostbsd26": "A4", "ghostbsd26-zfs": "A4", "hardenedbsd15": "A4",
    "hardenedbsd15-zfs": "A4",
    "netbsd11": "A4", "openbsd8": "A4", "omnios58": "A5", "omnios58-mirror": "A5",
    "omnios60": "A5", "omnios60-mirror": "A5",
    "haiku6": "A6", "redox": "A6",
}

# The non-Linux corpus guests with a family: it, and its traits.
BUILT_GUESTS = {"sculpt2610": ("sculpt", [])}
# Since 2026-12-17 (A4-A6) every other one too, each by its os.family (PLANNED_GUESTS' pieces).
FAMILY_OF = {"freebsd": "freebsd", "ghostbsd": "freebsd", "hardenedbsd": "freebsd", "alpinebsd": "netbsd",
             "netbsd": "netbsd", "openbsd": "openbsd", "dragonfly": "dragonfly", "omnios": "illumos", "oi": "illumos",
             "haiku": "haiku", "redox": "redox"}
for _g in sorted(set(PLANNED_GUESTS) | {g for g in K.guests() if F.os_key(K.dump(g)) not in ("linux", "genode")}):
    BUILT_GUESTS[_g] = (next(v for k, v in FAMILY_OF.items() if _g.startswith(k)), [])


class Fake:
    """A module, as discover() hands them to build()."""
    def __init__(self, family=None, traits=()):
        self.FAMILY = family
        self.TRAITS = list(traits)


class TestRegistry(unittest.TestCase):
    def test_discovery_takes_every_module(self):
        here = os.path.dirname(F.__file__)
        files = sorted(f[:-3] for f in os.listdir(here) if f.endswith(".py") and f not in ("__init__.py", "base.py") and not f.startswith("_"))
        self.assertEqual([n for n, _ in F.discover()], files)
        names = [m.name for m in F.REGISTRY.families + F.REGISTRY.traits]
        self.assertEqual(len(names), len(set(names)))
        self.assertIn("alpine", names)
        self.assertEqual([f.name for f in F.REGISTRY.families if f.priority == min(x.priority for x in F.REGISTRY.families)], ["linux"])
        for m in F.REGISTRY.families + F.REGISTRY.traits:
            self.assertTrue(m.piece, m.name)

    def test_one_family_per_corpus_dump(self):
        # family_of raises when two families match at the top priority.
        for g in K.guests():
            d = K.dump(g)
            fam = F.family_of(g, d)
            if F.os_key(d) == "linux":
                self.assertIsNotNone(fam, g)
            elif g in BUILT_GUESTS:
                self.assertEqual((fam.name, [t.name for t in F.traits_of(g, d)]), BUILT_GUESTS[g], g)
            else:
                self.assertIsNone(fam, g)

    def test_each_linux_guest(self):
        # Guests other sessions add to the corpus join the table when it's
        # next edited; until then test_one_family_per_corpus_dump covers them.
        here = set(K.linux_guests())
        got = {g: (F.family_of(g, K.dump(g)).name, sorted(t.name for t in F.traits_of(g, K.dump(g)))) for g in sorted(here & set(EXPECTED))}
        self.assertEqual(got, {g: v for g, v in EXPECTED.items() if g in here})
        self.assertGreaterEqual(len(got), 40)

    def test_planned_for_the_rest(self):
        # Nothing is planned since A4-A6's families (2026-12-17): each guest's family is the
        # piece PLANNED_GUESTS named, and a dump of an OS with none would be "unplanned".
        self.assertEqual(F.PLANNED, {})
        for g, piece in PLANNED_GUESTS.items():
            if g in K.guests():
                self.assertEqual(F.family_of(g, K.dump(g)).piece, piece, g)
        for g in K.linux_guests() + sorted(BUILT_GUESTS):
            self.assertIsNone(F.skipped(g, K.dump(g)))
        x = dict(K.dump("haiku6"), os={"family": "plan9"})
        self.assertEqual(F.skipped("plan9", x), "unplanned")

    def test_refuses_two_modules_of_a_name(self):
        with self.assertRaisesRegex(F.RegistryError, "two modules named 'x'"):
            F.build([("a", Fake(Family("x"))), ("b", Fake(None, [Trait("x")]))], set())

    def test_refuses_the_wrong_kind(self):
        with self.assertRaisesRegex(F.RegistryError, "wrong list"):
            F.build([("a", Fake(Trait("x")))], set())
        with self.assertRaisesRegex(F.RegistryError, "wrong list"):
            F.build([("a", Fake(None, [Family("x")]))], set())

    def test_refuses_an_op_taken_twice(self):
        op = E.OPS["resize"]
        with self.assertRaisesRegex(F.RegistryError, "taken twice"):
            F.build([("a", Fake(None, [Trait("t1", edits={"zz": op})])), ("b", Fake(None, [Trait("t2", edits={"zz": op})]))], set())
        with self.assertRaisesRegex(F.RegistryError, "already edits.OPS"):
            F.build([("a", Fake(None, [Trait("t1", edits={"resize": op})]))])
        with self.assertRaisesRegex(F.RegistryError, "no EditOp"):
            F.build([("a", Fake(None, [Trait("t1", draws={"zz": (None, 1, "fs")})]))], set())

    def test_refuses_table_conflicts(self):
        row = [("e2fsprogs", "1.0", {"block_size": [4096]})]
        with self.assertRaisesRegex(F.RegistryError, "in two traits"):
            F.build([("a", Fake(None, [Trait("t1", tables=row), Trait("t2", tables=row)]))], set())
        with self.assertRaisesRegex(F.RegistryError, "trait t1 and family f"):
            F.build([("a", Fake(Family("f", tables=row), [Trait("t1", tables=row)]))], set())
        # Two families may: a source has one.
        F.build([("a", Fake(Family("f", tables=row))), ("b", Fake(Family("g", tables=row)))], set())

    def test_two_families_at_one_priority(self):
        always = lambda s, d: True  # noqa: E731
        reg = F.build([("a", Fake(Family("f", matches=always, priority=5))), ("b", Fake(Family("g", matches=always, priority=5)))], set())
        with self.assertRaisesRegex(F.RegistryError, "all match at priority 5"):
            F.family_of("s", K.dump("debian13"), reg)
        reg = F.build([("a", Fake(Family("f", matches=always, priority=5))), ("b", Fake(Family("g", matches=always, priority=6)))], set())
        self.assertEqual(F.family_of("s", K.dump("debian13"), reg).name, "g")

    def test_a_familys_tables_packages_and_versions(self):
        d = K.dump("debian13")
        rows = [("e2fsprogs", "1.0", {"block_size": [2048]}), ("e2fsprogs", "1.47", {"block_size": [1024]})]
        fam = Family("f", matches=lambda s, x: True, tables=rows, packages={"xfsprogs": ("xfsprogs-core",)},
                     versions=lambda x: {"btrfs-progs": "4.0"})
        reg = F.build([("a", Fake(fam))], set())
        h = F.hooks("s", d, reg)
        self.assertEqual(tables.allowed(d, "e2fsprogs", "block_size", h), [1024])   # 1.47.2 here: the newer row
        self.assertEqual(tables.allowed(d, "e2fsprogs", "block_size"), [1024, 2048, 4096])   # the generic rows
        self.assertEqual(h.packages["xfsprogs"], ("xfsprogs", "xfsprogs-core"))
        self.assertEqual(tables.version(d, "btrfs-progs", h), "4.0")
        self.assertIsNone(tables.check(d, "btrfs-progs", "node_size", 4096, h))

    def test_hooks_merge_in_order(self):
        seen = []
        q1 = Quirk("q1", "", lambda s, d, e: seen.append("q1") or [(3, "one")])
        q2 = Quirk("q2", "", lambda s, d, e: seen.append("q2") or [])
        fam = Family("f", matches=lambda s, x: True, quirks=[q1], steer=lambda d, dr, e, o: o + ["--a"],
                     config_texts=lambda x: ["root=/dev/vda9"])
        tr = Trait("t", matches=lambda s, x: True, quirks=[q2], steer=lambda d, dr, e, o: o + ["--b"],
                   number_patterns=lambda x, dk, p: [rf"slot{p['number']}"], names_by_number=lambda x, dk, p: ["by magic"])
        reg = F.build([("a", Fake(fam, [tr]))], set())
        d = K.dump("debian13")
        h = F.hooks("s", d, reg)
        self.assertEqual(h.names, ["f", "t"])
        self.assertEqual(h.quirk_check(d, d, []), [(3, "one")])
        self.assertEqual(seen, ["q1", "q2"])
        self.assertEqual(h.steer(d, d, [], []), ["--a", "--b"])
        self.assertIn("root=/dev/vda9", dumpx.config_texts(d, h))
        dk = dumpx.disk(d)
        self.assertIn("by magic", dumpx.names_by_number(d, dk, dumpx.part(dk, 1), h))
        self.assertFalse(any("vda9" in x for x in dumpx.config_texts(d)))

    def test_a_familys_own_edit_replays(self):
        """A module's edit op: drawn through its draw, checked by its rule2_pairs, replayed by edits.apply."""
        class Nudge(E.Op):
            name = "bs2_test_nudge"

            def apply(self, d, e):
                dumpx.disk(d)["bs2_test"] = e["v"]

            def build(self, d, params):
                return {"op": self.name, "v": params["v"]}

            def rule2_pairs(self, e):
                return [("e2fsprogs", "block_size", e["v"])]

        nudge = Nudge()
        tr = Trait("nudger", matches=lambda s, x: True, edits={nudge.name: nudge},
                   ops=lambda d, w: {k: v for k, v in w.items() if k == nudge.name},
                   draws={nudge.name: (lambda rng, d, h: [(nudge.name, {"v": rng.choice([1024, 3])})], 100, "fs")})
        reg = F.build([("a", Fake(None, [tr]))], set())
        d = K.dump("debian13")
        h = F.hooks("s", d, reg)
        self.assertEqual(rules.rule2(d, [{"op": nudge.name, "v": 3}], h)[0][0], 2)
        self.assertEqual(rules.rule2(d, [{"op": nudge.name, "v": 1024}], h), [])
        old = F.REGISTRY
        try:
            F.REGISTRY = reg
            self.assertEqual(dumpx.disk(E.apply(d, [{"op": nudge.name, "v": 7}]))["bs2_test"], 7)
            from bs2lib import generate as G
            c = G.generate("s", None, d, 1, n_edits=3, with_content=False, with_options=False)
            self.assertTrue(c["edits"])
            self.assertTrue(all(e["op"] == nudge.name and e["v"] == 1024 for e in c["edits"]), c["edits"])
            self.assertEqual(C.replay(c, d)["storage"]["disks"][0]["bs2_test"], 1024)
        finally:
            F.REGISTRY = old

    def test_module_defaults_do_nothing(self):
        m = Module("m")
        self.assertFalse(m.matches("s", K.dump("debian13")))
        h = F.merge(None, [])
        d = K.dump("debian13")
        self.assertEqual(h.quirk_check(d, d, []), [])
        self.assertEqual(h.steer(d, d, [], ["--x"]), ["--x"])
        self.assertEqual(h.weights(d, {"a": 1}), {"a": 1})
        self.assertIsNone(h.recipe(d))
        self.assertEqual(h.tier0, "plan")


class TestShared(unittest.TestCase):
    """corpus_cases.py's two savings change nothing that is tested."""

    def containers(self, v, seen):
        if isinstance(v, (dict, list)) and id(v) not in seen:
            seen[id(v)] = v
            for x in (v.values() if isinstance(v, dict) else v):
                self.containers(x, seen)
        return seen

    def test_the_real_clone_and_the_quick_one(self):
        """dumpx.clone() (CLONE) and what stands in for it here: both a whole copy, equal, typed
        and ordered alike, that shares no dict or list with the dump."""
        for g in K.guests():
            d = K.dump(g)
            mine = self.containers(d, {})
            text = json.dumps(d)
            for f in (K.CLONE, K.quick_clone):
                x = f(d)
                self.assertEqual(json.dumps(x), text, g)
                self.assertFalse(set(self.containers(x, {})) & set(mine), g)
        # What a dump holds twice, a copy holds twice too (edits write one record through either).
        one = {"a": [1]}
        for f in (K.CLONE, K.quick_clone):
            x = f({"p": one, "q": [one]})
            self.assertIs(x["p"], x["q"][0])
            self.assertIsNot(x["p"], one)

    def test_once(self):
        """BS2_TEST_CASES: drawn once, read back equal; a draw that raises is kept by nobody."""
        with tempfile.TemporaryDirectory() as t, mock.patch.dict(os.environ, BS2_TEST_CASES=t):
            drawn = []

            def draw():
                drawn.append(1)
                return ({"seed": 0, "edits": [1.5, None]},)

            def bad():
                raise ValueError("no")
            self.assertRaises(ValueError, K.once, "x", bad)
            self.assertEqual([K.once("x", draw) for _ in range(3)], [({"seed": 0, "edits": [1.5, None]},)] * 3)
            self.assertEqual(len(drawn), 1)
            self.assertEqual(K.once("y", lambda: 2), 2)
        with mock.patch.dict(os.environ):
            os.environ.pop("BS2_TEST_CASES", None)
            self.assertEqual([K.once("x", lambda: 3), K.once("x", lambda: 4)], [3, 4])


class TestGolden(unittest.TestCase):
    """Each family's case hashes, seeds 0-199 over its corpus dumps
    (tests/golden/FAMILY.json).  Rewritten only on purpose, with a new
    GENERATOR: `python3 -c 'import corpus_cases as K; K.write_golden("FAMILY")'`
    in tests/.  Through GENERATOR "2", Alpine's were the hashes the
    generator drew before the family interface."""

    def test_golden(self):
        from bs2lib import GENERATOR
        files = sorted(f for f in os.listdir(K.GOLDEN) if f.endswith(".json"))
        self.assertIn("alpine.json", files)
        for _ in K.shared(K.guests()):
            pass
        for f in files:
            with open(os.path.join(K.GOLDEN, f)) as fh:
                g = json.load(fh)
            fam = f[:-5]
            self.assertEqual(g["generator"], GENERATOR, f"{f}: a new GENERATOR rewrites the golden")
            for guest, want in sorted(g["guests"].items()):
                if not os.path.exists(os.path.join(K.CORPUS, guest, "src.json")):
                    continue   # a guest gone from the corpus
                if g.get("dumps", {}).get(guest) != K.dump_sum(guest):
                    # The corpus dump was refreshed (HoltTest2 rewrites them): the golden
                    # was drawn from another dump, so it says nothing.  Rewrite it.
                    print(f"note: golden {fam}/{guest}: its corpus dump changed; skipped (rewrite with write_golden)")
                    continue
                self.assertEqual((F.family_of(guest, K.dump(guest)) or Family("")).name, fam, guest)
                got = [K.case_digest(c) for c in K.cases(guest)[:len(want)]]
                bad = [s for s, (a, b) in enumerate(zip(want, got)) if a != b]
                self.assertEqual(bad, [], f"{fam}/{guest}: seeds {bad[:10]} draw other cases than the golden's")


class TestShare(unittest.TestCase):
    """corpus_cases in a t2 self-test (BS2_TEST_CASES): a guest's cases are drawn by the first test
    file to want them, for them all."""

    def test_drawn_once_a_run(self):
        two, drawn, real = ("alpine324", "debian13"), [], K.G.generate

        def generate(guest, *a, **kw):
            drawn.append(guest)
            return real(guest, *a, **kw)
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, BS2_TEST_CASES=d), \
                mock.patch.object(K, "SEEDS", 3), mock.patch.object(K.G, "generate", generate):
            def file():
                """What another test file of the run reads: it has no cases of its own yet."""
                with mock.patch.dict(K._CASES, clear=True):
                    got = {g: K.cases(g) for g in K.shared(two)}
                    return [got[g] for g in two]
            one = file()
            self.assertEqual(drawn, ["alpine324"] * 3 + ["debian13"] * 3)
            self.assertEqual(one, [tuple(real(g, None, K.dump(g), s, caps={}) for s in range(3)) for g in two])
            self.assertEqual(file(), one)
            self.assertEqual(len(drawn), 6)
            # One that another file is drawing now is left to it, till there is no other.
            for p in glob.glob(os.path.join(d, "cases-*[!k]")):
                os.unlink(p)
            alpine, = glob.glob(os.path.join(d, "cases-alpine324-*.lock"))
            with open(alpine, "w") as held, mock.patch.dict(K._CASES, clear=True):
                fcntl.flock(held, fcntl.LOCK_EX)
                self.assertEqual(list(K.shared(two)), ["debian13", "alpine324"])
                self.assertIsNone(K.cases("alpine324", wait=False))
                self.assertEqual(drawn[6:], ["debian13"] * 3)
            # One drawn already comes first.
            with mock.patch.dict(K._CASES, clear=True):
                self.assertEqual(next(K.shared(two)), "debian13")
            self.assertEqual(file(), one)
            self.assertEqual(drawn[9:], ["alpine324"] * 3)


if __name__ == "__main__":
    unittest.main()
