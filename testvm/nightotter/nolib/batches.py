"""The night's batch files, in the order of section 9: try, update, boot, test (t2's own format,
testvm/test2/t2lib/batchfile.py).  Each phase is a batch of its own, because the next one depends on
what it gave: which guests may be updated, which were merged, which still need their guest test."""

FAMILY = {"SticTest2": "stic", "HoltTest2": "holt", "GuestTest2": "guest"}
GROUP = {"GateTest2": "gate:*", "ImgTest2": "img:*"}


def _head(what, hosts):
    return [f"# NightOtter: {what} (testvm/nightotter; written by the night, not by hand)",
            "set mode parallel", f"set hosts {','.join(hosts)}"]


def bare(names):
    return " ".join(sorted(n.split(":", 1)[1] if ":" in n else n for n in names))


def cells_of(args):
    """The cells that an entry with ARGS names: `SticTest2 aa bb` is stic:aa and stic:bb.  GateTest2 and ImgTest2 name
    none: gate:* and img:*."""
    if args and args[0] in GROUP:
        return [GROUP[args[0]]]
    fam = FAMILY.get(args[0]) if args else None
    return [f"{fam}:{a}" for a in args[1:] if a != "update"] if fam else []


def try_file(names, hosts):
    """GuestTest2 of the guests without a --try PASS of the last 7 days: an update needs one."""
    return "\n".join(_head("a try, which an update needs", hosts) + [f"t2 GuestTest2 {bare(names)} id=try"]) + "\n"


def update_file(names, hosts):
    return "\n".join(_head("the update", hosts) + [f"t2 GuestTest2 update {bare(names)} id=update"]) + "\n"


def boot_file(names, hosts, main):
    """GuestTest2 of the merged guests where they were merged: the other hosts have the published version."""
    return "\n".join(_head("the boot check of the merged guests", hosts)
                     + [f"t2 GuestTest2 {bare(names)} hosts={main} id=boot"]) + "\n"


def test_file(cells, extras, hosts):
    """SticTest2 and HoltTest2 of CELLS, GuestTest2 of those not booted tonight, and the extras (gate:, img: and +rescue cells)."""
    lines = []
    for fam, word in (("stic", "SticTest2"), ("holt", "HoltTest2"), ("guest", "GuestTest2")):
        names = {c for c in (*cells, *extras) if c.startswith(fam + ":")}
        if names:
            lines.append(f"t2 {word} {bare(names)} id={fam}")
    if any(c.startswith("gate:") for c in extras):
        lines.append("t2 GateTest2 id=gate")
    if any(c.startswith("img:") for c in extras):
        lines.append("t2 ImgTest2 id=img")
    return "\n".join(_head("the tests", hosts) + lines) + "\n" if lines else None
