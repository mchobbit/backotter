#!/usr/bin/env python3
"""ostree's layout, for the test tools that look at an ostree system's files.

Usage: ostree_paths.py default ROOT [BOOT]
         the default deployment of the physical root mounted at ROOT, as a
         path from ROOT (ostree/deploy/STATEROOT/deploy/CHECKSUM.SERIAL);
         exit 1 if there is none.  BOOT is where its /boot is (ROOT/boot)
       ostree_paths.py deployments ROOT
         every deployment, one a line
       ostree_paths.py deepin ROOT [ID]
         deepin 25's immutable system (below): what its / is put together
         from, for deployment ID (default: the one that boots by itself), as
         lines of words, each path from ROOT; exit 1 and why if it can't be

ROOT is the physical root in fstab's terms (docs/design/bazzite.md, "One tree
convention"): the btrfs subvolume or filesystem that holds ostree/repo and
ostree/deploy, as load's mount stage and vm-mount mount it, with /boot below
it.  Running on a booted ostree system, that is /sysroot (with /boot at /boot).

The default deployment is the one the boot loader starts unless told
otherwise: the BLS entry on /boot with the highest `version` (ostree writes
the default deployment's entry with the highest), its `ostree=` argument
followed through the boot.N symlinks to a deployment.  With no entries, the
only deployment there is, else none.

The etc mapping (bs1-manifest, compare.py): only the default deployment's
etc/ stands for the system's /etc, so only its paths are matched against the
lists of expected differences as etc/...; every other deployment's etc keeps
its own path and gets no exceptions.  EXPECTED and REMADE are what booting an
ostree system changes beyond the lists for any Linux, as logical paths:
measured on kinoite44 (B1's two-boot manifest diff), and on the Thinkpad's
Bazzite 44 (B9: BackShot1 run bazzite-44-20261111-173140).

deepin 25 (docs/design/deepin.md) is not such a system, though it keeps its
files in ostree repositories.  ROOT is its Roota, mounted whole, with
_dde_data at ROOT/persistent, as vm-mount has them.  Roota has the base
deployments (ostree/deploy/deepin/deploy/COMMIT.N), /etc/fstab, and empty
directories for the rest; the initramfs (deepin-immutable-mount-root, whose
rules deepin_layers() follows) mounts over them, for the deployment ID that
GRUB's entry names, else the first line of persistent/ostree/data/status.list:

  /usr (read-only), /opt, /etc   overlays.  Upper: persistent/overlay/data's
      directory for the config's `upper` (`opt_upper`); then, as lowers, the
      one for `lower` (`opt_lower`) unless none, ID's own files
      (persistent/ostree/data/ID/checkout) and its base deployment
  /var    persistent/var; for a rollback deployment (it has a var-upper) an
      overlay on that
  /usr/local, /home, /root   /var/usrlocal, persistent/home, persistent/root

The tools see it the same way.  The "deepin" command prints: "deployment ID",
"base PATH", for each of usr, opt and etc "DIR upper|work|lower PATH..." and
"DIR redirect on|off", "var PATH" and, where it has one, "var upper|work
PATH".  No path has white space.
"""

from __future__ import annotations

import os
import re
import sys

DEPLOY = "ostree/deploy"

# What booting changes, beyond bs1-manifest's lists for every system (B1:
# nothing more; var/tmp, var/cache, var/lib, var/log and boot/efi/NvVars are
# those lists').  Measured on the Thinkpad's Bazzite 44 (B9, BackShot1 run
# bazzite-44-20261111-173140):
# - a user slice's resource settings: "systemctl set-property" drop-ins
#   (50-CPUWeight.conf, 50-IOWeight.conf, 50-MemoryMin.conf, 50-MemoryLow.conf)
#   for user-967.slice, plasmalogin's greeter account, written again at each
#   boot with new values (MemoryMin=262144000 before, another after).  Only
#   the user slices' 50-*.conf: any other drop-in there (an administrator's
#   set-property) stays under REMADE, the same but for the mtime.
# - var/mnt/bs1-backup: verify mounts the backup drive at /mnt/bs1-backup,
#   which on ostree is var/mnt/bs1-backup (/mnt links to var/mnt); phase 1
#   had it at /tmp/a.  bs1-manifest's own "mnt/bs1-backup" is the others'.
EXPECTED = ["etc/systemd/system.control/user-*.slice.d/50-*.conf", "var/mnt/bs1-backup"]
# Expected only as added (bs1-manifest's ADDED): /mnt links to var/mnt, so
# verify's "mkdir -p /mnt/bs1-backup" makes var/mnt where it wasn't.
ADDED = ["var/mnt"]
# Rewritten at every boot, the same but for the mtime: plasma-setup's
# autologin setting, tuned's state, and systemd's per-slice settings of a
# root login (SSH's; kinoite44, B1).  On the Thinkpad's Bazzite 44 (B9, run
# bazzite-44-20261111-173140) also tuned's modprobe.d file (empty) and
# greenboot's motd line ("Greenboot healthcheck passed - status is GREEN"):
# a failed healthcheck changes the line, so it isn't EXPECTED.
REMADE = ["etc/plasmalogin.conf.d/*", "etc/tuned/*", "etc/systemd/system.control/*",
          "etc/modprobe.d/tuned.conf", "etc/motd.d/boot-status"]

_DEPLOYMENT = re.compile(r"ostree/deploy/[^/]+/deploy/[^/]+\.[0-9]+")


def deployments(root: str) -> list[str]:
    """Every deployment directory under ROOT, as paths from ROOT, sorted."""
    out = []
    base = os.path.join(root, DEPLOY)
    try:
        stateroots = sorted(os.listdir(base))
    except OSError:
        return []
    for s in stateroots:
        d = os.path.join(base, s, "deploy")
        try:
            names = sorted(os.listdir(d))
        except OSError:
            continue
        for n in names:
            rel = f"{DEPLOY}/{s}/deploy/{n}"
            if _DEPLOYMENT.fullmatch(rel) and os.path.isdir(os.path.join(d, n)) and not os.path.islink(os.path.join(d, n)):
                out.append(rel)
    return out


def is_ostree(root: str) -> bool:
    return bool(deployments(root))


def resolve(root: str, path: str) -> str | None:
    """PATH inside ROOT, its symlinks followed as the system would follow
    them (an absolute link means ROOT/..., never the host's), as a path from
    ROOT; None if it leads nowhere or loops."""
    parts, done, hops = path.strip("/").split("/"), [], 0
    while parts:
        name = parts.pop(0)
        if name in ("", "."):
            continue
        if name == "..":
            done = done[:-1]
            continue
        host = os.path.join(root, *done, name)
        if os.path.islink(host):
            hops += 1
            if hops > 40:
                return None
            target = os.readlink(host)
            if target.startswith("/"):
                done = []
            parts = target.strip("/").split("/") + parts
            continue
        if not os.path.lexists(host):
            return None
        done.append(name)
    return "/".join(done)


DEEPIN_DATA = "persistent/ostree/data"
DEEPIN_OVERLAYS = "persistent/overlay/data"
DEEPIN_BASES = f"{DEPLOY}/deepin/deploy"
_DEEPIN_ID = re.compile(r"[0-9a-f]{64}\.[0-9]+")


def is_deepin(root: str) -> bool:
    """Whether ROOT is an immutable deepin's Roota with _dde_data below it."""
    return os.path.isfile(os.path.join(root, DEEPIN_DATA, "status.list")) and os.path.isdir(os.path.join(root, DEEPIN_BASES))


def _status_lines(root: str) -> list[str]:
    """status.list's lines that name a deployment, expired ones too."""
    try:
        with open(os.path.join(root, DEEPIN_DATA, "status.list"), encoding="utf-8", errors="replace") as f:
            return [x for x in (line.strip() for line in f) if x and ":" not in x.removeprefix("expired:")]
    except OSError:
        return []


def deepin_deployments(root: str) -> list[str]:
    """The deployments' IDs, in status.list's order: the first is the default.
    (An "expired:ID" is none that boots.)"""
    return [x for x in _status_lines(root) if ":" not in x]


def deepin_config(root: str, dep: str) -> dict[str, str]:
    """Deployment DEP's config file: key=value lines."""
    out = {}
    try:
        with open(os.path.join(root, DEEPIN_DATA, dep, "config"), encoding="utf-8", errors="replace") as f:
            for line in f:
                k, eq, v = line.partition("=")
                if eq and k.strip() and not line.startswith("#"):
                    out[k.strip()] = v.strip()
    except OSError:
        pass
    return out


def _deepin_layer(dep: str, ref: str, d: str) -> str:
    """The directory for D (usr, opt, etc) that REF in DEP's config means."""
    of = dep if ref == "default" else ref[len("default:"):] if ref.startswith("default:") else None
    name = ref if of is None else of
    if not name or ".." in name or name == "." or re.search(r"[/\\:\s]", name) or not name.isprintable():
        raise ValueError(f"deployment {dep}'s config names no safe layer: {ref!r}")
    return f"{DEEPIN_OVERLAYS}/layer-{ref}/{d}" if of is None else f"{DEEPIN_OVERLAYS}/{of}/{d}-upper"


def deepin_layers(root: str, dep: str | None = None) -> dict:
    """What deepin's / is put together from (the module's doc), as paths from
    ROOT: {"deployment", "base", "usr" | "opt" | "etc": {"upper", "work",
    "lower": [topmost first], "redirect": bool}, "var", "var_upper" and
    "var_work" (None without one)}.  ValueError if it can't be told, or the
    base's or DEP's own files aren't there.  An upper, work or extra lower
    directory may be missing (the initramfs makes them, empty)."""
    deps = deepin_deployments(root)
    if dep is None:
        if not deps:
            raise ValueError(f"{DEEPIN_DATA}/status.list names no deployment")
        dep = deps[0]
    if not _DEEPIN_ID.fullmatch(dep):
        raise ValueError(f"{dep!r} is no deployment's ID")
    own = f"{DEEPIN_DATA}/{dep}/checkout"
    parent = f"{own}/usr/share/deepin-immutable-ctl/state/ostree-parent"
    try:
        with open(os.path.join(root, parent), encoding="utf-8", errors="replace") as f:
            base_id = f.read().strip()
    except OSError as e:
        raise ValueError(f"deployment {dep} doesn't say its base: {parent}: {e.strerror}") from None
    if not _DEEPIN_ID.fullmatch(base_id):
        raise ValueError(f"deployment {dep}'s base is no deployment: {base_id!r}")
    base = f"{DEEPIN_BASES}/{base_id}"
    cfg = deepin_config(root, dep)
    upper, lower = cfg.get("upper") or "default", cfg.get("lower") or "none"
    out = {"deployment": dep, "base": base}
    for d in ("usr", "opt", "etc"):
        up, low = upper, lower
        if d == "opt":
            up, low = cfg.get("opt_upper") or upper, cfg.get("opt_lower") or lower
        if up == "none":
            raise ValueError(f"deployment {dep}'s config has no upper layer for /{d}")
        lowers = ([] if low == "none" else [_deepin_layer(dep, low, d)]) + [f"{own}/{d}", f"{base}/{d}"]
        # What the initramfs would make empty, if it isn't there, is no layer;
        # /usr's and /etc's own are the system.
        missing = [x for x in lowers if not os.path.isdir(os.path.join(root, x))]
        if (d != "opt" and f"{base}/{d}" in missing) or f"{own}/usr" in missing:
            raise ValueError(f"deployment {dep}'s layers for /{d} aren't all there: {' '.join(missing)}")
        layer = _deepin_layer(dep, up, d)
        if layer in lowers:
            raise ValueError(f"deployment {dep}'s upper layer for /{d} is a lower one too: {layer}")
        out[d] = {"upper": layer, "work": f"{DEEPIN_OVERLAYS}/{dep}/{d}-work",
                  "lower": [x for x in lowers if x not in missing], "redirect": True}
    # /opt shared by deployments, one of which can't follow its redirects:
    # mounted without them, for all.
    if cfg.get("opt_shared_across_deploys") == "true":
        for o in [dep] + [x.removeprefix("expired:") for x in _status_lines(root)]:
            c = deepin_config(root, o) if ":" not in o else {}
            if c.get("opt_shared_across_deploys") == "true" and c.get("support_redirect_dir") != "true":
                out["opt"]["redirect"] = False
    new, old = "persistent/var", "persistent/ostree/deploy/deepin/var"
    real = [os.path.isdir(os.path.join(root, x)) and not os.path.islink(os.path.join(root, x)) for x in (new, old)]
    # The old place is a link to the new one, except on a system that never
    # got moved, or (both real) couldn't be.
    out["var"] = old if real[1] else new
    if not any(real):
        raise ValueError(f"no /var: neither {new} nor {old}")
    var_upper = f"{DEEPIN_OVERLAYS}/{dep}/var-upper"
    has = os.path.isdir(os.path.join(root, var_upper))
    out["var_upper"], out["var_work"] = (var_upper, f"{DEEPIN_OVERLAYS}/{dep}/var-work") if has else (None, None)
    return out


def _version_key(v: str) -> tuple:
    return tuple((0, int(x)) if x.isdigit() else (1, x) for x in re.findall(r"\d+|[^\d.]+", v))


def bls_entries(boot: str) -> list[dict]:
    """The BLS entries in BOOT/loader/entries (loader is ostree's symlink to
    loader.0 or loader.1), each {"file", "version", "options"}."""
    d = os.path.join(boot, "loader", "entries")
    out = []
    try:
        names = sorted(os.listdir(d))
    except OSError:
        return []
    for n in names:
        if not n.endswith(".conf"):
            continue
        e = {"file": n, "version": "", "options": ""}
        try:
            with open(os.path.join(d, n), encoding="utf-8", errors="replace") as f:
                for line in f:
                    k, _, v = line.strip().partition(" ")
                    if k in ("version", "options"):
                        e[k] = v.strip()
        except OSError:
            continue
        out.append(e)
    return out


def karg(options: str, name: str) -> str | None:
    for w in options.split():
        k, eq, v = w.partition("=")
        if k == name and eq:
            return v
    return None


def default_deployment(root: str, boot: str | None = None) -> str | None:
    """ROOT's default deployment (see the module's doc), as a path from ROOT."""
    deps = deployments(root)
    if not deps:
        return None
    entries = [e for e in bls_entries(boot or os.path.join(root, "boot")) if karg(e["options"], "ostree")]
    if entries:
        top = max(entries, key=lambda e: _version_key(e["version"]))
        rel = resolve(root, karg(top["options"], "ostree"))
        return rel if rel in deps else None
    return deps[0] if len(deps) == 1 else None


def default_from_rows(links: dict[str, str], dirs: set[str]) -> str | None:
    """The default deployment from a listing of the tree (bs1-manifest's,
    with no record of it): LINKS maps each symlink's path to its target,
    DIRS holds the directories.  The only deployment; else, through
    /boot/loader's loader.N to ostree/boot.N, the deployment that link 0
    leads to when all deployments share one boot checksum (index 0 is then
    the default's).  None when that can't tell."""
    deps = sorted(d for d in dirs if _DEPLOYMENT.fullmatch(d))
    if len(deps) <= 1:
        return deps[0] if deps else None
    loader = links.get("boot/loader", "")
    m = re.fullmatch(r"loader\.([01])", loader)
    if not m:
        return None
    bootn = f"ostree/boot.{m[1]}"
    target = links.get(bootn)
    if target is None or "/" in target:
        return None
    base = f"ostree/{target}"
    zeros = [p for p in links if re.fullmatch(re.escape(base) + r"/[^/]+/[^/]+/0", p)]
    if len(zeros) != 1:
        return None
    rel = os.path.normpath(os.path.join(os.path.dirname(zeros[0]), links[zeros[0]]))
    return rel if rel in deps else None


def logical(rel: str, default: str | None) -> str:
    """REL (a path from the physical root) as the system names it, for the
    lists of expected differences: the default deployment's etc is etc."""
    if default:
        etc = default + "/etc"
        if rel == etc or rel.startswith(etc + "/"):
            return "etc" + rel[len(etc):]
    return rel


def main(argv: list[str]) -> int:
    if len(argv) in (2, 3) and argv[0] == "default":
        d = default_deployment(argv[1], argv[2] if len(argv) == 3 else None)
        if d is None:
            return 1
        print(d)
        return 0
    if len(argv) == 2 and argv[0] == "deployments":
        for d in deployments(argv[1]):
            print(d)
        return 0
    if len(argv) in (2, 3) and argv[0] == "deepin":
        try:
            s = deepin_layers(argv[1], argv[2] if len(argv) == 3 else None)
        except ValueError as e:
            print(f"ostree_paths: deepin: {e}", file=sys.stderr)
            return 1
        print(f"deployment {s['deployment']}\nbase {s['base']}")
        for d in ("usr", "opt", "etc"):
            print(f"{d} upper {s[d]['upper']}\n{d} work {s[d]['work']}\n{d} lower {' '.join(s[d]['lower'])}\n{d} redirect {'on' if s[d]['redirect'] else 'off'}")
        print(f"var {s['var']}")
        if s["var_upper"]:
            print(f"var upper {s['var_upper']}\nvar work {s['var_work']}")
        return 0
    sys.exit(__doc__)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
