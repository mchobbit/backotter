#!/usr/bin/env python3
"""The comparison and the report of stick.sh.

  stick-judge.py judge DIR TESTVM UEFI     UEFI is 1 or 0.  Rows as judge.py's `cell` has them
  stick-judge.py report DIR NAME RESULT STAGE ERROR HOST     the report; and DIR/result.json
  stick-judge.py step DIR                  the last step, its exit status and what it said of it

The saved backups are older than cell.sh, so half of what judge.py goes by was never
recorded: no dump of the source, no state of it, no list of what changed meanwhile.  What
there is goes the same way as there:

  files        judge.py's own rules, with fsmeta.py's record of the source.  Without the list
               (stick.sh's --changed) they excuse less, not more.  When the backup began says
               Mondo's log.  Which file system a path was on, and which file was swap, says
               the accepted layout
  btrfs        judge.py's `volumes`, `subvolume_rows`, `compression` and `beneath`, with what
               volumes.py read of the source (stick.sh's --volumes) in place of a dump: the
               subvolumes with their numbers, read-only flags and snapshots, the default one,
               the files in all of them, what is compressed, what lies below the mount points.
               A file that isn't compressed any more needs btrfs's mark, or repack.py's proof.
               And the restore must have written them with the compression that Mondo's log has
  unpack       judge.py's rules for each line of its report
  disks        the restored machine must have what the layout says (judge.py's `held` and
               `entries`), and, if there is a truth.txt, what the tools said on the source:
               blkid, sfdisk, tune2fs, xfs_info, pvs, lvs, and efibootmgr of the entries for a
               partition.  (Of the firmware's own entries and of what lsblk said, nothing.)  Of a
               btrfs also the profiles, from `btrfs filesystem df`.  Its features, node size and
               checksum type nothing recorded: they are "not checked"
  the system   has to be right by itself: started, no unit failed, its swap in use, SELinux
               enforcing if the source had labels, Secure Boot on.  What is mounted, and with
               which options, must be as Mondo's log has it, by the layout.  A file that the
               package manager finds changed must be as the source's record has it

On a larger disk (stick.sh --size, with --guided) the sizes have to be those that load's --fit
gives, as holttest1d/judge.py works them out, and none without --fit but the disk's own.

A btrfs without volumes.py's record of the source is HARNESS: a lost subvolume wouldn't show.

A row is HARNESS, COMPARE, "not checked" (there is no record to hold it against, said
rather than passed over: stick.sh's last line has it too), "guessed wrong" (an open point of
the page names what a subvolume became), "guess" (an open point of which no more is known), or
one of judge.py's, whose SILENT is COMPARE here.  `judge` ends with 0, with 4 for COMPARE and with 5 for HARNESS.
"""
import collections
import copy
import datetime
import gzip
import importlib.util
import json
import os
import re
import sys

ORDER = ["HARNESS", "COMPARE", "not checked", "guessed wrong", "guess", "as Mondo read it", "test set-up", "named", "same"]


def module(path):
    spec = importlib.util.spec_from_file_location(os.path.basename(path)[:-3].replace("-", "_"), path)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


def text_of(path):
    try:
        with open(path, errors="replace") as f:
            return f.read()
    except OSError:
        return ""


def mondo_log(d):
    log = open(f"{d}/medium/archives/0.mondoarchive.log", "rb").read()
    return gzip.decompress(log) if log[:2] == b"\x1f\x8b" else log


def began(d):
    """The second in which the backup began, by the line with a time zone in Mondo's log."""
    m = re.search(rb"^Start date : (\w+ \w+ +\d+ \d+:\d+:\d+(?: [AP]M)?) UTC (\d{4})$", mondo_log(d), re.M)
    if not m:
        sys.exit("HARNESS\tMondo's log doesn't say in UTC when it began")
    when, year = m[1].decode(), m[2].decode()
    form = "%a %b %d %I:%M:%S %p %Y" if when[-1] == "M" else "%a %b %d %H:%M:%S %Y"
    return int(datetime.datetime.strptime(f"{when} {year}", form).replace(tzinfo=datetime.timezone.utc).timestamp())


def disks_said(text, states):
    """What truth.txt's tools say of the first disk and the volumes: (WHAT, WHICH FACT) -> value.
    STATES are the ext4 features that only say that it is mounted.  Of what facts.sh has below its
    "== COMMAND" lines only tune2fs counts, and not of another disk, such as the backup's."""
    out, kind, block, skip = {}, None, {}, False

    def put(what, fact, value):
        out[what, fact] = f"{out[what, fact]} | {value}" if (what, fact) in out else value

    for line in [*text.splitlines(), ""]:
        words = " ".join(line.split())
        # The blocks of several lines: tune2fs, pvs, lvs, xfs_info.
        if kind == "ext4":
            m = re.match(r"([A-Z][^:]*):\s+(.*?)\s*$", line)
            if m:
                block[m[1]] = " ".join(x for x in m[2].split() if x not in states)
                continue
            for k, v in block.items():
                put(f"ext4 {block.get('Filesystem UUID')}", k, v)
        elif kind in ("PV", "LV") and re.match(r"  (?!LV +VG )\S", line):
            # (The last number is one of the day: dm-1.)
            put(f"{kind} {words.split()[0]}", "all", re.sub(r"( -1 -1 253) \d+ ", r"\1 ", words))
            continue
        elif kind == "xfs" and re.match(r"(data|naming|log|realtime|) *=", line):
            block["part"] = line.split("=")[0].strip() or block["part"]
            block[block["part"]] = f"{block.get(block['part'], '')} {words.partition('=')[2].strip()}".strip()
            continue
        elif kind == "xfs":
            for k in block.keys() - {"part", "of"}:
                put(f"xfs {block['of']}", k, block[k])
        kind = None
        if line.startswith("== "):
            skip = not re.match(r"== tune2fs -l /dev/(vda|mapper/)", line)
        elif skip:
            pass
        elif line.startswith("Filesystem volume name:"):
            kind, block = "ext4", {"Filesystem volume name": words.partition(": ")[2]}
        elif m := re.match(r"  (PV|LV) +VG ", line):
            kind = m[1]
        elif m := re.match(r"meta-data=(\S+) +(.*)", line):
            kind, block = "xfs", {"of": m[1], "part": "meta-data", "meta-data": " ".join(m[2].split())}
        elif m := re.match(r"(label|label-id|first-lba|last-lba|sector-size|grain|table-length): (.*)", line):
            put("the disk", m[1], m[2].strip().lower())
        elif m := re.match(r"Boot[0-9A-F]{4}(\*?) (.*?)\tHD\((\d+),(\w+),[^,]*,(\w+),(\w+)\)/(.*)", line):
            put(f"the entry {m[2]}", "all", f"{'' if m[1] else 'in'}active, {m[4]} {m[3]}, {m[5]}+{m[6]}, {m[7].strip()}")
        elif m := re.match(r"(/dev/(?:vda\d*|mapper/\S+)) ?: *(.*)", line):
            if "start=" in m[2]:
                facts = [x.strip().partition("=") for x in re.findall(r'(?:[^,"]|"[^"]*")+', m[2])]
                put(m[1], "partition", " ".join(f"{k}{e}{v.strip().lower()}" for k, e, v in facts if k not in ("uuid", "name")))
                for k, _, v in facts:
                    if k in ("uuid", "name"):
                        put(m[1], k, v.lower() if k == "uuid" else v)
            else:
                facts = re.findall(r'(\w+)="([^"]*)"', m[2])
                if dict(facts).get("TYPE") == "btrfs" and len(re.findall(rf'(?m)^/dev/.* UUID="{re.escape(dict(facts).get("UUID", ""))}"', text)) == 1:
                    put(m[1], "UUID_SUB", dict(facts).get("UUID_SUB"))
                    facts = [x for x in facts if x[0] != "UUID_SUB"]
                if "TYPE" in dict(facts):
                    put(m[1], "content", " ".join(f"{k}={v}" for k, v in sorted(facts) if k not in ("PARTUUID", "PARTLABEL")))
    return out


# What of an ext4 goes by its use and its age.
USED = {"Last mounted on", "Free blocks", "Free inodes", "Filesystem created", "Last mount time", "Last write time", "Mount count",
        "Last checked", "Lifetime writes", "First orphan inode", "Directory Hash Seed", "Checksum"}


def allowed(what, fact, was, now, noted):
    """Why the restored disk may have NOW where the source had WAS, or None.  judge.py's FIELDS
    allow the same of two dumps."""
    if fact == "uuid" and was and now and noted:
        return "a new GUID of a GPT partition [note:not_recorded]"
    if fact == "name" and now is None and noted:
        return "the name of a GPT partition [note:not_recorded]"
    if fact == "UUID_SUB" and was and now:
        return "the UUID that a btrfs gives its only device, beside its own [judge.rs, NEVER: new, and nothing goes by it]"
    if (what, fact) == ("the disk", "first-lba") and was and now:
        return "fdisk doesn't print it, and no partition is before 2048 [judge.rs, GAPS]"
    if what.startswith("ext4 ") and fact in USED:
        return "when and how much the ext4 was used, its age, and the seed of its hashes [judge.rs, NEVER]"
    return None


def profiles_said(text):
    """What truth.txt has of `btrfs filesystem df`: the mount point -> data, metadata and system,
    each with its profiles, as `bko-holt dump` has them.  Data and metadata in the same blocks
    are "mixed": the dump has nothing for either then."""
    out = {}
    for m in re.finditer(r"(?m)^== btrfs filesystem df (.*)\n((?:.+\n)*)", text):
        some = collections.defaultdict(set)
        for kind, profile in re.findall(r"(?m)^(Data\+Metadata|Data|Metadata|System), (\w+):", m[2]):
            some["mixed" if "+" in kind else kind.lower()].add(profile.lower())
        if some:
            out[m[1]] = {k: sorted(v) for k, v in some.items()}
    return out


def packing(f, j, layout, out):
    """Whether the restore wrote the files of each btrfs with the source's compression.  What is
    mounted in the restored system can't show it: that goes by its own fstab."""
    rows = j.packed_with(f)
    if len(rows) < sum(any(m.get("device") in fs["devices"] for m in layout["storage"]["mounts"]) for fs in layout["storage"].get("btrfs") or []):
        out.append(("HARNESS", "files", 1, "nothing says how each btrfs was mounted while the files were unpacked", ", ".join(x[0] for x in rows)))
    show = lambda some: "none" if some == () else ",".join(some or ["?"])
    for dev, now, was in rows:
        if now is None or was is None:
            out.append(("not checked", "files", 1, "whether they were unpacked with the compression that the source's btrfs was mounted with: Mondo's log doesn't say it, or its places had several", f"{dev}: {show(now)}, and the source {show(was)}"))
        elif now != was:
            out.append(("COMPARE", "files", 1, "they were unpacked with another compression than the source's btrfs was mounted with, by Mondo's log", f"{dev}: {show(now)} and not {show(was)}"))
        else:
            out.append(("same", "files", 1, "a btrfs, mounted with the source's compression while the files were unpacked", f"{dev}: {show(now)}"))


def btrfs_made(text, layout, dst, out):
    """How each btrfs of the LAYOUT was made: its profiles by TEXT, the source's truth.txt, beside
    the restored machine's dump, DST; and that nothing can be said of the rest."""
    said, unsaid, alike = profiles_said(text), [], 0
    for fs in layout["storage"].get("btrfs") or []:
        name = ", ".join(fs["devices"])
        was = next((said[m["target"]] for m in layout["storage"]["mounts"] if m.get("device") in fs["devices"] and m["target"] in said), None)
        now = next((x for x in dst["storage"].get("btrfs") or [] if x["uuid"] == fs["uuid"]), {}).get("allocation_profiles") or {}
        off = [f"{k}: {'+'.join(now.get(k) or []) or 'none'} and not {'+'.join(was.get(k, [])) or 'none'}"
               for k in ("data", "metadata", "system") if sorted(now.get(k) or []) != was.get(k, [])] if was else []
        if off:
            out.append(("COMPARE", "machine", len(off), "the btrfs keeps its data or metadata in another way than the source's truth.txt says", f"{name}: {'; '.join(off)}"))
        alike += bool(was) and not off
        what = [] if was and "mixed" not in was else ["the profile of its mixed blocks" if was else "the profiles of its data and metadata"]
        unsaid.append((name, ", ".join([*what, "features", "node size", "checksum type"])))
    if alike:
        out.append(("same", "machine", alike, "a btrfs with the profiles that truth.txt says", ""))
    for what in dict.fromkeys(x for _, x in unsaid):
        names = [n for n, x in unsaid if x == what]
        out.append(("not checked", "machine", len(names), f"how the source's btrfs was made ({what}): nothing recorded it, and only the layout's guess was compared", "; ".join(names)))


def as_dump(volumes, layout, log):
    """What judge.py's `volumes` reads of a machine's dump, out of what volumes.py read of its
    disks.  Of the names that Mondo's records have for a subvolume, which are never excused as
    ones that no record names, the mounts are here too: those of fstab, as volumes.py found them,
    and those in the table in Mondo's LOG."""
    trees = [{"uuid": fs["uuid"], "default_subvolume": {"id": fs["subvolumes"][fs["default"]]["id"] if fs["default"] else 5},
              "subvolumes": [{"path": p, "id": x["id"], "readonly": x["readonly"], "parent_uuid": x["snapshot_of"]} for p, x in fs["subvolumes"].items()]}
             for fs in volumes["btrfs"].values()]
    roots = {m["subvolume"] for m in volumes["mounts"].values() if m["type"] == "btrfs"}
    roots |= {os.fsdecode(x) for x in re.findall(rb"^\S+ on /.* type btrfs \((?:.*,)?subvol=/([^,)\n]*)", log, re.M)}
    return {"storage": {"disks": [], "btrfs": trees, "mounts": [{"fstype": "btrfs", "root": x} for x in sorted(roots)], "fstab": layout["storage"].get("fstab")},
            "boot": {"cmdline": layout["boot"].get("cmdline")}}


def subvolumes(d, j, f, layout, dst, out):
    """The subvolumes of each btrfs, by judge.py's rules.  DST is the restored machine's dump, or
    None.  Takes them out of the LAYOUT and DST, as judge.py does, and returns the numbers of the
    open points that a row here is about."""
    was, now = f.volumes
    ids = [{x["uuid"] for x in v} for v in (layout["storage"].get("btrfs") or [], *((v or {"btrfs": {}})["btrfs"].values() for v in f.volumes))]
    if not was:
        if any(ids) or (dst or {"storage": {}})["storage"].get("btrfs"):
            out.append(("HARNESS", "machine", 1, "it has a btrfs, and there is no record by volumes.py of the source's: what became of its subvolumes, "
                        "its default one and what was compressed can't be judged", ""))
        return set()
    if not now:
        out.append(("HARNESS", "machine", 1, "no record by volumes.py of what was restored", ""))
        return set()
    if ids[0] - ids[1]:
        out.append(("HARNESS", "machine", 1, "volumes.py's record of the source hasn't the layout's btrfs: it is another machine's", ", ".join(sorted(ids[0] - ids[1]))))
    for some, why in (ids[1] - ids[0], "a btrfs of the source that the layout hasn't"), (ids[0] ^ ids[2], "a btrfs that only the layout has, or only the restored machine"):
        if some:
            out.append(("COMPARE", "machine", len(some), why, ", ".join(sorted(some))))
    log, rows = mondo_log(d), []
    both = as_dump(was, layout, log), dst or as_dump(now, layout, b"")
    wrong, _ = j.subvolume_rows(j.volumes(layout, both, f), layout, both, f, set(), rows)
    out += [("COMPARE" if x[0] == "SILENT" else x[0], *x[1:]) for x in rows]
    return wrong


def with_room(d, f, layout, dst, out):
    """The LAYOUT as it has to be on a larger disk: the disk's size is DST's, and what `--fit` makes larger is as
    large as holttest1d/judge.py works it out, from the sizes alone, as it does for cell.sh's `fit`.  And a
    function that says whether another value may be DST's there: what mkfs or LVM choose for a size, no more.
    None: the disk isn't larger."""
    disks = [v["storage"]["disks"][0] for v in (layout, dst)]
    more = disks[1]["size_bytes"] - disks[0]["size_bytes"]
    given = text_of(f"{d}/restore/guided-run/options").splitlines()
    fits = [given[i + 1] for i, x in enumerate(given[:-1]) if x == "--fit"]
    if more <= 0 or len(layout["storage"]["disks"]) != 1:
        return None
    layout, name = copy.deepcopy(layout), disks[0]["name"]
    layout["storage"]["disks"][0]["size_bytes"] += more
    if not fits:
        out.append(("test set-up", "machine", 1, "the disk is larger, and the new room stays unused", f"{more} bytes"))
        return layout, lambda k, want, got: False
    if fits not in ([f"{name}=fill"], [f"{name}=fill-lv"]):
        out.append(("HARNESS", "machine", 1, "nothing here can work out what grows by this --fit", " ".join(fits)))
        return None
    # What a layout leaves out and a dump has: sizes that follow from others, and the end of the GPT.  Load takes
    # the usual one: the copy of the table is behind it.
    before = copy.deepcopy(layout)
    before["storage"]["disks"][0]["size_bytes"] -= more
    for x in before["storage"]["disks"][0]["partitions"]:
        x.setdefault("size_bytes", x["sectors"] * disks[0]["logical_sector_size"])
    for x in before["storage"]["disks"][0]["partitions"] + (before["storage"].get("dm_devices") or []):
        c = x.get("content") or {}
        if c.get("blocks") and c.get("block_size"):
            c.setdefault("size_bytes", c["blocks"] * c["block_size"])
    table, sector = before["storage"]["disks"][0]["partition_table"], disks[0]["logical_sector_size"]
    if table["type"] == "gpt":
        table.setdefault("last_usable_lba", disks[0]["size_bytes"] // sector - 2 - 128 * 128 // sector)
    plan, flat, now = f.holt.fit_plan(before, more, None, fits[0].endswith("-lv")), {}, {}
    if plan["problems"] or not plan["disks"][0]["amount"]:
        out.append(("HARNESS", "machine", 1, "what grows by --fit couldn't be worked out", "; ".join(plan["problems"])))
        return None
    f.holt.flatten(before, "", flat)
    f.holt.flatten(dst, "", now)
    want = f.holt.fit_expect(plan, flat)
    for path, value in want.items():
        *up, last = path.split(".")
        x = layout
        for k in up:
            x = x[int(k)] if isinstance(x, list) else x.get(k, {})
        if "segments" not in up and ".partition_table." not in path:       # below, and not in a layout
            x[last] = value
    for v, g in plan["vgs"].items():
        for i, segments in g["segments"].items():
            layout["storage"]["lvm"]["volume_groups"][v]["logical_volumes"][i]["segments"] = segments
    out.append(("test set-up", "machine", 1, f"the disk is larger, with --fit {fits[0]}: what has to grow by it, and how far, is as holttest1d/judge.py works it out", f"{more} bytes"))

    def may(k, want_, got):
        return bool(f.holt.fit_may_differ(k, got, plan, flat, want) or f.holt.lvm_seqno_why(k, want_, got, before, plan, flat, now))
    return layout, may


def sized(what, fact, text, dump, super_in):
    """TEXT, one of disks_said's facts, with a word for each size in it that is the one in DUMP.  So two facts are
    the same then if each is right for its own machine's sizes, and they differ in nothing else.  SUPER_IN is
    holttest1d/judge.py's _ext_has_super."""
    text, st = text or "", dump["storage"]
    parts = st["disks"][0]["partitions"]
    groups = (st.get("lvm") or {}).get("volume_groups") or []
    gib = lambda m, n: "SIZE" if n is not None and abs(float(m) - n / 2**30) <= 0.00501 else m

    def number(pattern, n):
        nonlocal text
        text = re.sub(pattern, lambda m: m[1] + "SIZE" if n is not None and int(m[2]) == n else m[0], text)
    if fact == "partition":
        number(r"(size=)(\d+)", next((p["sectors"] for p in parts if f"/dev/{p['name']}" == what), None))
    elif (what, fact) == ("the disk", "last-lba"):
        disk = st["disks"][0]
        number(r"()(\d+)", disk["size_bytes"] // disk["logical_sector_size"] - 2 - 128 * 128 // disk["logical_sector_size"])
    elif what.startswith("LV "):
        sizes = [v["size_bytes"] for g in groups for v in g["logical_volumes"] if v["name"] == what[3:]]
        text = re.sub(r"<?\b(\d+\.\d+)g\b", lambda m: gib(m[1], sizes[0] if len(sizes) == 1 else None), text)
    elif what.startswith("PV "):
        pvs = [(v["pe_count"] * g["extent_size_bytes"], v["dev_size_bytes"]) for g in groups for v in g["physical_volumes"] if f"/dev/{v['device']}" == what[3:]]
        # Its size, what is free, the device's size.
        m = re.search(r" <?(\d+\.\d+)g (\S+) <?(\d+\.\d+)g ", text)
        if m and len(pvs) == 1:
            text = f"{text[:m.start()]} {gib(m[1], pvs[0][0])} {m[2]} {gib(m[3], pvs[0][1])} {text[m.end():]}"
    else:
        has = [(f"/dev/{x['name']}", x["content"]) for x in parts] + [((x.get("dm") or {}).get("mapper_path"), x["content"]) for x in st.get("dm_devices") or []]
        c = next((c for at, c in has if c and what in (f"{c['type']} {at}", f"{c['type']} {c['uuid']}")), {})
        m = re.search(r"agcount=(\d+), agsize=", text)
        if c.get("type") == "xfs" and fact == "data":
            number(r"(blocks=)(\d+)", c.get("blocks"))
        elif c.get("type") == "xfs" and fact == "meta-data" and m and c.get("blocks"):
            number(r"(agsize=)(\d+)", -(-c["blocks"] // int(m[1])))
        elif c.get("type") == "ext4" and c.get("block_size") == 4096 and c.get("blocks") and c.get("inodes") and text.isdigit():
            # Load keeps the number of inodes, and so has fewer in each of more groups.
            groups = -(-c["blocks"] // 32768)
            each, table = c["inodes"] // groups, c["inodes"] // groups * c["inode_size"] // 4096
            if fact == "Overhead clusters":
                # Each group's table and two maps, the superblock and what goes with it where there is a copy, and the
                # journal, of one of mke2fs's sizes.
                copies = sum(super_in(g, c["features"]) for g in range(groups))
                journal = int(text) - groups * (table + 2) - copies * (1 + -(-groups // 64) + 1024)
                text = "SIZE" if journal in {1024 << i for i in range(9)} else text
            else:
                number(r"()(\d+)", {"Block count": c["blocks"], "Inode count": c["inodes"], "Inodes per group": each, "Inode blocks per group": table}.get(fact))
    return text


def machine(d, j, f, layout, uefi, out):
    """Returns what `subvolumes` does."""
    dst, own = j.same_place(json.load(open(f"{d}/dst-dump.json")), ())
    told = subvolumes(d, j, f, layout, dst, out)
    if own:
        out.append(("test set-up", "machine", len(own), "entries of the virtual firmware's own", "; ".join(own)))
    if "package_db" in layout["boot"] and "package_db" not in dst["boot"]:
        has, want = layout["boot"].pop("package_db"), j.package_db(f, {"os": layout.get("os")})
        out.append(("named" if has == want else "COMPARE", "machine", 1, "whose list of packages it has: this bko-holt's dump doesn't say it, and the source's files say " + str(want), f"boot.package_db: {has}"))
    if layout["storage"].get("swaps"):
        layout["storage"]["swaps"] = j.on_disk(layout["storage"]["swaps"])
    room = with_room(d, f, layout, dst, out)
    off, bad = j.held(room[0] if room else layout, dst, {"storage": {}, "boot": {}}, set()), j.entries(layout, dst)
    chosen = [k for k, (want, got) in off.items() if room and room[1](k, want, got)]
    if chosen:
        out.append(("named", "machine", len(chosen), "what mkfs or LVM choose for the new size [holttest1d/judge.py, fit_may_differ and lvm_seqno_why]",
                    "; ".join(f"{k}: {off[k][0]} -> {off.pop(k)[1]}" for k in chosen)))
    for k, (want, got) in off.items():
        out.append(("COMPARE", "machine", 1, "the restored machine isn't what the layout says", f"{k}: {json.dumps(got)[:200]} and not {json.dumps(want)[:200]}"))
    if bad:
        out.append(("COMPARE", "machine", len(bad), "the firmware's entries aren't the layout's", "; ".join(bad)))
    if not off and not bad:
        out.append(("same", "machine", 1, "every value that the layout has", ""))
    was, now = (disks_said(text_of(f"{d}/{w}-truth.txt"), j.STATES) for w in ("src", "dst"))
    if not was:
        out.append(("not checked", "machine", 1, "there is no truth.txt of the source's disks: only the layout was compared, with its guesses", ""))
    else:
        if not now or not any(k == "partition" for _, k in was):
            out.append(("HARNESS", "machine", 1, "nothing of blkid or sfdisk on one of the sides", f"{len(was)} facts, {len(now)} facts"))
        noted, by = j.noted(layout, "not_recorded", layout, "storage.disks.0.partitions.0.uuid"), collections.defaultdict(list)
        for a, b in sorted(k for k in was.keys() | now.keys() if was.get(k) != now.get(k)):
            why = allowed(a, b, was.get((a, b)), now.get((a, b)), noted)
            if not why and room and sized(a, b, was.get((a, b)), layout, f.holt._ext_has_super) == sized(a, b, now.get((a, b)), dst, f.holt._ext_has_super):
                why = "a size on the larger disk: the one that the restored machine's dump has, which was compared with the layout above"
            by[why].append(f"{a}, {b}: {was.get((a, b))} -> {now.get((a, b))}")
        for why, some in by.items():
            out.append(("named" if why else "COMPARE", "machine", len(some), why or "the source's truth.txt says something else", "; ".join(some)))
        out.append(("same", "machine", sum(now.get(k) == v for k, v in was.items()), "facts of truth.txt: partitions, file systems, volumes, firmware entries", ""))
    btrfs_made(text_of(f"{d}/src-truth.txt"), layout, dst, out)
    system(d, j, f, layout, uefi, out)
    return told


def mounted(d, lines):
    """What is wrong with the mounts of the restored system, whose LINES are those of guest.sh's
    state, and the places whose options Mondo's log hasn't got.  All that `mount` said in that log
    the layout has as it was, and a cell compares the two systems as strictly.  (judge.py's `held`
    lets the options be fewer, since a dump hasn't got all.)  The number of a subvolume follows
    from its path: `subvolumes` compares it."""
    layout = json.load(open(f"{d}/layout.json"))
    logged = {v["path"] for v in layout["mondo"]["values"] if v["from"] == "log"}
    options = lambda text: set(re.sub(r"\bsubvolid=\d+,(?=subvol=)", "", text).split(","))
    now, bad, unsaid = {}, [], []
    for line in lines:
        words = [re.sub(r"\\x([0-9a-f]{2})", lambda m: chr(int(m[1], 16)), x) for x in line.split(" ")]
        if len(words) == 4:
            now[words[0]] = words[2], options(words[3])
    for i, m in enumerate(layout["storage"]["mounts"]):
        kind, has = now.pop(m["target"], (None, set()))
        if kind != m["fstype"]:
            bad.append(f"{m['target']}: {kind or 'nothing'} is mounted there and not {m['fstype']}")
        elif f"/storage/mounts/{i}" not in logged:
            unsaid.append(m["target"])
        elif has != options(m["options"]):
            want = options(m["options"])
            bad.append(f"{m['target']}: " + " ".join([*(f"-{x}" for x in sorted(want - has)), *(f"+{x}" for x in sorted(has - want))]))
    return bad + [f"{at}: a mount that the layout hasn't" for at in now], unsaid


def system(d, j, f, layout, uefi, out):
    x = j.sections(f"{d}/dst-state.txt")
    if list(x) != [*j.STATE, "end"] or not all(any(y.strip() for y in x[k]) for k in j.STATE):
        out.append(("HARNESS", "the running system", 1, "no whole record of its state", ", ".join(x)))
        return
    bad, unsaid = mounted(d, x["mounts"])
    bad = [f"mounts: {y}" for y in bad]
    if unsaid:
        out.append(("not checked", "the running system", len(unsaid), "with which options it was mounted on the source: Mondo's log doesn't say it", ", ".join(unsaid)))
    if x["system"][0] not in ("running", "degraded", "maintenance", "starting", "stopping", "offline", "unknown") and "still starting" not in x["system"][0]:
        out.append(("not checked", "the running system", 1, "it has no systemd to say whether all started", "; ".join(x["system"])))
    elif x["system"] != ["running"]:
        bad.append("system: " + "; ".join(x["system"]))
    if layout["storage"].get("swaps") and x["swaps"] == ["nothing"]:
        bad.append("swaps: none in use")
    labels = "security.selinux" in f.a["."]["xattrs"]
    if x["selinux"] != (["Enforcing"] if labels else ["none"]):
        bad.append(f"selinux: {x['selinux'][0]}, and the source had {'labels' if labels else 'none'}")
    if labels and any(y.isdigit() and int(y) for y in x["note"]):
        bad.append("selinux: denials in the journal")
    said = x["fstab"][0].strip()
    if "[E]" in said or re.search(r"\b[1-9]\d* errors", said):
        bad.append(f"fstab: {said}")
    elif "[W]" in said:
        out.append(("named", "the running system", 1, "a warning of findmnt on fstab, whose bytes were compared among the files", said))
    if x["firmware"] != (["UEFI", "secure boot 1"] if uefi else ["BIOS"]):
        bad.append("firmware: " + "; ".join(x["firmware"]))
    if bad:
        out.append(("COMPARE", "the running system", len(bad), "it isn't right by itself, or its mounts aren't those of Mondo's log (the source's state wasn't recorded)", " | ".join(bad)))
    else:
        out.append(("same", "the running system", 1, "no unit failed; mounts, swap, SELinux, fstab and firmware are as they should be", ""))
    # What the package manager finds changed: right if the source had it so.
    diff, mine, other = collections.defaultdict(set), [], []
    for kind, paths in f.fsmeta.differences(f.a, f.b).items():
        for p in paths:
            diff[p].add(kind)
    for line in x["packages"]:
        if line == "nothing":
            continue
        m = re.match(r"(?:missing|\S{8,}) +(?:[a-z] +)?/(.*?)(?: \(.*\))?$", line)
        ok = m and all((f.why(k, m[1]) or (0, 0))[1] for k in diff[m[1]])
        (mine if ok else other).append(line.strip())
    for some, word, why in (mine, "named", "what the package manager finds changed, in files that came back as the source's record has them"), (other, "COMPARE", "what the package manager finds changed, in files that aren't as the source's record has them"):
        if some:
            out.append((word, "the running system", len(some), why, "; ".join(some[:12])))


def judged(d, j, f, uefi):
    """All rows, the worst first.  F is judge.py's Files of D."""
    out, layout = [], json.load(open(f"{d}/layout.json"))
    points = json.load(open(f"{d}/layout.json"))["mondo"]["open"]
    f.earlier = True            # whether the backup's disk had a label isn't known
    f.strict = True             # stick.sh always makes the proof, so nothing goes without one
    f.unshown()
    if f.proof is not None:
        # Sectors written, and discarded.  (A request that has none is a flush: stick-inner.sh.)
        said = {x[0]: x[4:6] for x in table(f"{d}/writes.tsv") if x[2:3] == ["mondo-vda"]}
        if not said.get("before-proof") or said["before-proof"] != said.get("after-proof"):
            out.append(("HARNESS", "files", 1, "the restored disk was written to while files were written anew elsewhere (repack.py), or nothing says that it wasn't", ""))
    j.unpacked(d, f, layout, out)
    packing(f, j, layout, out)
    if os.path.exists(f"{d}/dst-dump.json"):
        told = machine(d, j, f, layout, uefi, out)
    else:
        out.append(("not checked", "machine", 1, "no key to log in with: it started up to its login prompt, and no more is known", ""))
        told = subvolumes(d, j, f, layout, None, out)
        f.stub = None       # it goes by the dump.  Without it only a grub.cfg's old bytes are right
    j.files(d, f, out)
    for i, o in enumerate(points):
        if i not in told:
            out.append(("guess", "layout", len(o["paths"]), f"open point {o['code']}", " ".join(o["what"].split())))
    return sorted(out, key=lambda r: ORDER.index(r[0]))


def judge(d, testvm, uefi):
    j = module(f"{testvm}/mondo/judge.py")
    layout = json.load(open(f"{d}/layout.json"))
    dump = f"{d}/src-dump.json"
    if os.path.exists(dump) and "made" not in json.load(open(dump)):
        sys.exit("HARNESS\tthere is a dump of the source: that is for judge.py")
    if not os.path.exists(f"{d}/src-meta.json.gz"):
        sys.exit("HARNESS\tno record of the source's files: everything here goes by it")
    with open(f"{d}/backup-start", "w") as h:
        h.write(f"{began(d)}\n")
    with open(dump, "w") as h:
        json.dump({"made": "by stick-judge.py from the accepted layout: the source was never dumped",
                   "storage": {"mounts": layout["storage"]["mounts"], "swaps": layout["storage"].get("swaps") or []}}, h)
    out = judged(d, j, j.Files(d, testvm), uefi == "1")
    for word, what, n, why, show in out:
        print("\t".join(x.replace("\t", " ").replace("\n", " ") for x in (word, what, str(n), why, show)).encode("utf-8", "backslashreplace").decode())
    words = {r[0] for r in out}
    return 5 if "HARNESS" in words else 4 if "COMPARE" in words else 0


# ---- The report.

def table(path):
    return [line.split("\t") for line in text_of(path).splitlines()]


# With what bko-holt ends after any error, whatever it was.
CLOSING = re.compile(r"bko-holt load: the log is |bko-holt: if this looks like a bug |needs into one redacted file; ")


def step(d):
    """The last step, its exit status, and its last words: a line and what is indented below it."""
    name, status = ([*(table(f"{d}/restore/steps.tsv") or [[]])[-1], "?", "?"])[:2]
    for w in "err", "out":
        lines = [x for x in text_of(f"{d}/restore/{name}.{w}").splitlines() if x.strip() and not CLOSING.match(x)]
        if lines:
            break
    first = next((i for i in range(len(lines) - 1, -1, -1) if not lines[i][0].isspace()), 0)
    print(f"{name} ended with {status}: {' '.join(' '.join(lines[first:]).split())[:300]}")
    return 0


# What a file system's own code says in dmesg when it doesn't take one, without any of the usual words.
REFUSED = r"(EXT4-fs|BTRFS|XFS|FAT-fs|F2FS-fs|NILFS|JBD2)\b.*(too (big|large|small)|refus|unsupported|not support|unrecognized|unknown|invalid|bad |can't|cannot|couldn't|could not|unable|mismatch|abort)"


def report(d, name, word, stage, error, host):
    steps = [x for x in table(f"{d}/restore/steps.tsv") if len(x) == 3]
    memory = [[int(y) for y in x] for x in table(f"{d}/restore/memory.tsv")[1:] if len(x) == 6 and all(y.isdigit() for y in x)]
    tools, seen = table(f"{d}/tools.tsv"), text_of(f"{d}/restore/ran").splitlines()
    # (Each second the watcher wrote down how many steps had ended, and what ran.)
    during = lambda path: [steps[int(n)][0] for n, p in sorted((x for x in table(f"{d}/restore/ran-in.tsv") if len(x) == 2), key=lambda x: int(x[0])) if p == path and int(n) < len(steps)]
    given = {x.split("  ")[1]: x.split("  ")[0] for x in text_of(f"{d}/given").splitlines()}
    facts = [{x[0]: x[1] for x in table(f"{d}/{w}-facts.tsv") if len(x) == 2} for w in ("image", "rescuer")]
    rows = [x for x in table(f"{d}/comparison.txt") if len(x) == 5]
    low = lambda some: min((x[2] for x in some), default=0) // 1024
    r = {"name": name, "result": word, "stage": stage, "error": error or None, "host": host, "image_menu": text_of(f"{d}/menu").strip(),
         "seconds": {x[0]: int(x[1]) for x in table(f"{d}/took.tsv")},
         "steps": [{"step": n, "exit": int(c), "seconds": int(s), "memory_low_mib": low([x for x in memory if x[1] == i])} for i, (n, c, s) in enumerate(steps)],
         "memory_low_mib": low(memory), "swap_high_mib": max((x[3] for x in memory), default=0) // 1024,
         "run_high_mib": max((x[4] for x in memory), default=0) // 1024, "root_high_mib": max((x[5] for x in memory), default=0) // 1024,
         "programs": [{"name": x[0], "path": x[1], "sha256": x[2], "version": x[3], "handed_in": given.get(x[0]) == x[2], "seen_running": x[1] in seen, "seen_in": during(x[1])} for x in tools if len(x) == 4],
         "other_disks": {x[0]: x[1] for x in table(f"{d}/other-disks.tsv")},
         "not_checked": [f"{x[1]}: {x[3]}" for x in rows if x[0] == "not checked"],
         "differences": [{"class": x[0], "what": x[1], "count": int(x[2]), "why": x[3]} for x in rows]}
    json.dump(r, open(f"{d}/result.json", "w"), indent=1)

    print(f"{name}: {word}" + (f" in stage {stage}: {error}" if error else ""))
    for x in r["not_checked"]:
        print(f"not checked: {x}")
    print(f"host {host}, {r['seconds'].get('all')} s; the image's menu entry: {r['image_menu']}\n")
    print("What ran in the image:")
    for x in r["programs"]:
        print(f"  {x['name']:10} {x['path']}  {x['sha256']}\n             {x['version']}; {'handed in' if x['handed_in'] else 'the image has it'}{'' if x['seen_running'] or x['name'] == 'python3' else '; not seen running'}{'; seen running in: ' + ', '.join(x['seen_in']) if x['seen_in'] else ''}")
    print("\nStep            exit  seconds  lowest free memory (MemAvailable)")
    for x in r["steps"]:
        print(f"  {x['step']:14} {x['exit']:3} {x['seconds']:8}  {str(x['memory_low_mib']) + ' MiB' if x['memory_low_mib'] else 'too short to measure'}")
    print(f"  in all: {r['memory_low_mib']} MiB; at the most {r['swap_high_mib']} MiB of swap, {r['run_high_mib']} MiB in /run, {r['root_high_mib']} MiB in /")
    print("\nOther disks, by SHA-256 before and after: " + (", ".join(f"{k} {v}" for k, v in r["other_disks"].items()) or "not compared"))
    print("Writes to each disk (its counters in the image):")
    for x in table(f"{d}/writes.tsv"):
        if len(x) >= 5:
            more = f", {x[5]} discarded; {x[6]} flushes" if len(x) == 7 else ""
            print(f"  {x[0]:12} {x[1]} {x[2]:10} {x[3]} writes, {x[4]} sectors{more}")
    print("\nThe image and the test rescuer, where they aren't the same:" if facts[1] else "\nThe image (no test rescuer was asked):")
    for k in list(dict.fromkeys([*facts[0], *facts[1]])):
        a, b = (x.get(k, "?") for x in facts)
        if not facts[1]:
            print(f"  {k}: {a}")
        elif a != b:
            print(f"  {k}: {a}\n  {'':{len(k)}}  {b}")
    print("\nMissing in the image: " + (", ".join(k[5:] for k, v in facts[0].items() if v == "missing") or "nothing of what was looked for"))
    print("\nWhat bko-holt noted, and what its tools warned of:")
    said = [x for x in text_of(f"{d}/restore/plan.out").splitlines() if x.startswith("#   - ")]
    said += [x for x in text_of(f"{d}/restore/load.log").splitlines() if re.search(r"(?i)warn|error|fail|problem|not found", x)
             and not re.match(r"(bash|sh|chroot|mount|umount|#|==)( |$)|Installation finished\. No error|atimes-back: .* 0 failed$", x)]
    print("\n".join(f"  {x.strip()[:240]}" for x in dict.fromkeys(said)) or "  nothing")
    print("\nThe image's kernel, warnings and errors:")
    said = [x for x in text_of(f"{d}/restore/dmesg").splitlines() if re.search(rf"(?i)warn|error|fail|out of memory|oom|corrupt|call trace|{REFUSED}", x)]
    print("\n".join(f"  {x[:200]}" for x in said[:30]) or "  nothing")
    if rows:
        print("\nThe comparison (comparison.txt has all of it):")
        for x in rows:
            print(f"  {x[0]}: {x[1]}, {x[2]}: {x[3]}" + (f"\n      {x[4][:600]}" if x[0] in ORDER[:5] and x[4] else ""))
    return 0


if __name__ == "__main__":
    if len(sys.argv) != {"judge": 5, "report": 8, "step": 3}.get(sys.argv[1] if len(sys.argv) > 1 else None):
        sys.exit(__doc__)
    sys.exit(globals()[sys.argv[1]](*sys.argv[2:]))
