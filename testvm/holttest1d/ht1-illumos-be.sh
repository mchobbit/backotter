# ht1-bsd.sh's part for illumos' inactive boot environments (BEs;
# docs/design/openindiana.md, FO3): functions only, sourced by it for the
# illumos guests alone (so test2/holt/spec.json lists this file in their
# harness and no other BSD cell is keyed by it).
#
# A dump whose storage.backup_sources list a BE under /var/run/bko-be gets
# it backed up, restored and checked; every other function here does nothing
# for a dump with none (an older bko-holt's, a guest with one BE).
#   - The dump's inactive BEs held to the running source's own list, by name
#     (be_dump_judge): all the rest goes by the dump.
#   - The backup's and the verify's mounts (be_mount_lines, in mount_script):
#     a tmpfs at MP/var/run, as the running system has, and each source on
#     it as the dump's hint says, read-only.
#   - The verify's file check, BE by BE (be_tree_judge), and the directory
#     under that tmpfs, which the boot stage unmounts and cleans up in
#     (be_varrun_check).
#   - The oldest inactive BE activated and booted, on the source and on the
#     restored disk, and the two compared (be_boot_source, be_boot_restored).
#   - The datasets, properties and bootfs (be_judge: judge.py bes).
#
# HT_BE_MODE (a setting of a run by hand, whose row never counts) tests an
# activation awaiting its reboot instead, as `pkg update` leaves one: the
# oldest inactive BE is activated on the source before its dump, and not
# rebooted into (be_pend); the restored disk's own boot says which it is
# (be_pending_restored), in place of the checks that need the booted BE.
#   pending       the BE is backed up: the restored disk boots it
#   pending-bare  the backup is made without the sources' mounts, as by a tool
#                 that doesn't know them: the restored disk boots the BE that
#                 was booted, and load warns
# shellcheck shell=bash
# shellcheck disable=SC2154  # ht1-bsd.sh's: R, RH, HOLT, HERE, gkey, SRC, fw, s_guest, src_more

# The readers of the dump's BE records, one program:
#   names LAYOUT               each BE with a source: NAME, its dataset and
#                              its path in the backup (tab-separated)
#   mount LAYOUT MP RH         the mount script's lines for them
#   oldest LAYOUT              the oldest one's NAME and dataset
#   pending LAYOUT             the bootfs and the booted dataset, when the
#                              root pool's bootfs isn't the booted one
#   tree LAYOUT LISTING COMPARE BEFILE
#                              the file check: COMPARE's lines that are a
#                              BE's go to BEFILE, the rest stay, and a line
#                              for each BE: ok or bad, a tab, what to say
be_py() {
    python3 - "$@" <<'PY'
import json, re, shlex, sys
BE_ROOT = "/var/run/bko-be"   # bko-holt's be_dir() on illumos
sys.stdout.reconfigure(errors="surrogateescape")   # (a file's name can be any bytes)
what, d = sys.argv[1], json.load(open(sys.argv[2]))
st = d.get("storage") or {}
# (Only a BE's sources have a mount hint under BE_ROOT; the live mounts none.)
srcs = [s for s in st.get("backup_sources") or []
        if isinstance(s.get("mount"), dict) and str(s.get("path") or "").startswith(BE_ROOT + "/")]
srcs.sort(key=lambda s: (s["path"].count("/"), s["path"]))   # parents first
roots = [s for s in srcs if s["source"].count("/") == 2]     # POOL/ROOT/NAME
def name(s):
    return s["source"].split("/")[2]
def under(path, top):
    return path == top or path.startswith(top + "/")

def mount(mp, rh):
    pool = next((p["name"] for p in ((st.get("zfs") or {}).get("tools") or {}).get("imported_pools") or []), None)
    vr = mp + "/var/run"
    q = shlex.quote
    # The directory itself first, before the tmpfs hides it: be_varrun_check's.
    out = [f"find {vr} -printf 'HT1-VARRUN %y %m %U %G %T@ %P\\n' | head -n 40",
           f"mount -F tmpfs swap {vr}", f"chown root:sys {vr}", f"chmod 755 {vr}"]
    # (The tmpfs and the mount points in it are in both listings: one time.)
    dirs = {vr}
    for s in roots:
        p = mp + s["path"]
        while p not in dirs:
            dirs.add(p)
            p = p.rsplit("/", 1)[0]
    made = sorted(dirs, key=lambda p: (-p.count("/"), p))
    out.append("mkdir -p " + " ".join(q(mp + s["path"]) for s in roots))
    out += [f"/usr/gnu/bin/touch -d @0 {q(p)}" for p in made]
    for s in srcs:
        ds, at = s["source"], mp + s["path"]
        if ds.split("/")[0] != pool:
            return [f"echo 'boot environment {ds}: not in {pool}, the pool this script imports'; exit 1"]
        ds = "ht1src" + ds[len(pool):]
        if s["mount"].get("command"):
            out.append(f"{rh}/bko-holt zfs-mount -r {q(ds)} {q(at)}")
        else:
            out.append(f"mount -F zfs -o {q(s['mount']['options'])} {q(ds)} {q(at)}")
    out.append(f"echo 'HT1-BE {len(roots)} boot environments, {len(srcs)} datasets'")
    return out

def oldest():
    made = {}
    for l in ((d.get("boot") or {}).get("boot_environments") or "").splitlines():   # beadm list -H
        f = l.split(";")
        if len(f) > 6 and f[6].isdigit():
            made[f[0]] = int(f[6])
    return min(roots, key=lambda s: (made.get(name(s), float("inf")), name(s)), default=None)

def pending():
    booted = next((m["source"] for m in st.get("mounts") or [] if m.get("target") == "/" and m.get("fstype") == "zfs"), None)
    pools = ((st.get("zfs") or {}).get("tools") or {}).get("imported_pools") or []
    bootfs = next(((p.get("properties") or {}).get("bootfs") for p in pools if booted and p.get("name") == booted.split("/")[0]), None)
    return (bootfs, booted) if bootfs not in (None, "-", booted) else None

def path_of(line):
    """The path in a line of list_tree's illumos listing (./X), or None."""
    if re.match(r"\\?[0-9a-f]{64}  ", line):      # sha256sum's
        return line.split("  ", 1)[1]
    if line.startswith("d "):                      # y m U G T@ path
        f = line.split(" ", 5)
        return f[5] if len(f) == 6 else None
    if line.startswith("l "):                      # y m U G s T@ target path
        i = line.rfind(" ./")
        return line[i + 1:] if i >= 0 else None
    f = line.split(" ", 7)                         # y m U G s T@ (no target) path
    return f[7] if len(f) == 8 else None

def tree(listing, compare, befile):
    inside = {"." + s["path"]: 0 for s in srcs}   # what each dataset's listing holds
    tops = {"." + s["path"]: name(s) for s in roots}
    files = dict.fromkeys(tops, 0)
    def top_of(p):
        return next((t for t in tops if p is not None and under(p, t)), None)
    with open(listing, errors="surrogateescape") as fh:
        for l in fh:
            l = l.rstrip("\n")
            p = path_of(l)
            t = top_of(p)
            if t is None:
                continue
            own = max((x for x in inside if under(p, x)), key=len)
            if p != own:
                inside[own] += 1
            if l.startswith("f "):
                files[t] += 1
    rest, mine = [], {t: [] for t in tops}
    with open(compare, errors="surrogateescape") as fh:
        for l in fh:
            m = re.match(r"(missing|extra): (.*)", l)
            t = top_of(path_of(m.group(2))) if m else None
            (rest if t is None else mine[t]).append(l)
    with open(befile, "w", errors="surrogateescape") as fh:
        fh.writelines(l for t in tops for l in mine[t])
    with open(compare, "w", errors="surrogateescape") as fh:
        fh.writelines(rest)
    for t, n in tops.items():
        empty = [x[1:] for x in inside if under(x, t) and not inside[x]]
        if empty:
            print(f"bad\tmtree: boot environment {n}: the source's listing has nothing under {', '.join(empty)}: it wasn't backed up")
        elif mine[t]:
            print(f"bad\tmtree: boot environment {n}: {len(mine[t])} differences: {' '.join(x.strip() for x in mine[t][:5])}")
        else:
            print(f"ok\tmtree: boot environment {n}: its files agree, every one of them ({files[t]} files)")

if what == "names":
    for s in roots:
        print(name(s), s["source"], s["path"], sep="\t")
elif what == "mount":
    print("\n".join(mount(*sys.argv[3:5]) if srcs else []))
elif what == "oldest":
    s = oldest()
    if s:
        print(name(s), s["source"], sep="\t")
elif what == "pending":
    print(*(pending() or ()), sep="\t")
elif what == "tree":
    tree(*sys.argv[3:6])
PY
}

# 0: the source's dump has inactive BEs to back up.
be_has() { [[ -s $R/dumps/src.json && -n $(be_py names "$R/dumps/src.json" 2>/dev/null) ]]; }
# The source's own list of its BEs, as it runs (logs/source-beadm.txt), and by
# name each inactive one of them in the dump just made: one the dump lost is
# neither backed up nor in the restored system's dump, and with another there
# every check below still passes (script audit issue 17).  beadm list -H:
# name;uuid;flags;mountpoint;space;policy;created, N the booted one's flag.
be_dump_judge() {
    local f=$R/logs/source-beadm.txt t="boot environments" want got lost
    ask "$gkey" "beadm list -H" "$f" || { harness "$t: the source's own list: $ASK_WHY"; return; }
    ((ASK_RC == 0)) && awk -F';' 'NF > 6 && $3 ~ /N/ { n++ } END { exit n != 1 }' "$f" ||
        { harness "$t: the source's own list: beadm list -H gave none with the booted one (exit $ASK_RC): $(tail -n 1 "$f") (logs/source-beadm.txt)"; return; }
    want=$(awk -F';' 'NF > 6 && $3 !~ /N/ { print $1 }' "$f" | sort)
    [[ -n $want ]] || return 0   # (the booted one alone)
    got=$(be_py names "$R/dumps/src.json" 2>&1) || { bad "$t: the dump's: $(tail -n 1 <<<"$got")"; return; }
    lost=$(comm -23 <(echo "$want") <(cut -f1 <<<"$got" | sort))
    if [[ -z $lost ]]; then ok "$t: the dump has the source's inactive ones, by beadm's list: $(paste -sd ' ' - <<<"$want")"
    else bad "$t: the dump lacks $(paste -sd ' ' - <<<"$lost"), which the source's beadm lists: not backed up (logs/source-beadm.txt)"; fi
}
# HT_BE_MODE is one there is, in a run it can be in.
be_mode_ok() {
    case ${HT_BE_MODE:-} in
        "") return 0 ;;
        pending|pending-bare) [[ -z ${JSON_RUN:-} ]] && return 0; echo "ht1-bsd: HT_BE_MODE: not with HT_VARIANT=json" >&2 ;;
        *) echo "ht1-bsd: HT_BE_MODE: pending or pending-bare" >&2 ;;
    esac
    return 1
}
# 0: the backup is made without the BEs' mounts.
be_bare() { [[ ${HT_BE_MODE:-} == pending-bare ]]; }
# The mount script's lines (mount_script): LAYOUT's BEs at MP, or nothing.
be_mount_lines() { be_bare || be_py mount "$1" "$2" "$RH"; }   # LAYOUT MP
# bko-holt into the rescuer, whose zfs-mount the mount script runs (a backup's
# or a verify's rescuer has only rustic-bko else).
be_holt_put() { be_has && ! be_bare || return 0; put "$1" "$HOLT" "$RH/bko-holt"; }   # KEY

# The directory under the tmpfs at MP/var/run, as the mount script saw it
# first (LOG's HT1-VARRUN lines).  The source's: what is in it, a note (the
# backup reads the tmpfs instead).  The restored disk's: what load left, so
# nothing in it (no bko-be), and the mode, owner and time of the tmpfs in
# the backup.
be_varrun_check() { # WHO LOG
    be_has && ! be_bare || return 0
    local lines; lines=$(grep '^HT1-VARRUN ' "$2" | sed 's/^HT1-VARRUN //; s/ *$//')
    if [[ $1 == source ]]; then
        [[ $(grep -c . <<<"$lines") == 1 ]] || say "note: the source's /var/run under its tmpfs isn't an empty directory: $(head -n 5 <<<"$lines" | tr '\n' ';')"
    elif [[ $lines =~ ^"d 755 0 3 0"(\.0+)?$ ]]; then
        ok "the restored /var/run, under its tmpfs: empty, its mode, owner and time the backup's"
    else
        bad "the restored /var/run, under its tmpfs: want d 755 0 3 0 and nothing in it, it has $(head -n 5 <<<"${lines:-nothing: no such directory}" | tr '\n' ';')"
    fi
}

# The verify's file check for the BEs: their lines out of fsmeta-compare.txt
# into fsmeta-compare-be.txt, before the booted system's are counted, whose
# excuses for the boot stage (EXTRA_BOOT_RE's etc/versions, boot_archive ...)
# aren't an inactive BE's: the boot stage writes nothing in one, and load's
# copy of it is the source's file for file.
be_tree_judge() {
    be_has && ! be_bare || return 0   # (bare: the restored /var/run is the source's, compared as any directory)
    local out how what
    out=$(be_py tree "$R/dumps/src.json" "$R/src.listing" "$R/logs/fsmeta-compare.txt" "$R/logs/fsmeta-compare-be.txt" 2> "$R/logs/fsmeta-compare-be.err") && [[ -n $out ]] ||
        { bad "mtree: boot environments: not compared (logs/fsmeta-compare-be.err: $(tail -n 1 "$R/logs/fsmeta-compare-be.err"))"; return; }
    while IFS=$'\t' read -r how what; do
        if [[ $how == ok ]]; then ok "$what"; else bad "$what (logs/fsmeta-compare-be.txt)"; fi
    done <<<"$out"
}

# The two dumps' BE datasets, their properties and bootfs.
be_judge() {
    be_has || return 0
    if python3 "$HERE/judge.py" bes "$R/dumps/src.json" "$R/dumps/restored.json" > "$R/logs/judge-bes.txt" 2>&1; then
        ok "the boot environments' datasets (judge.py bes): $(grep -v '^DIFF' "$R/logs/judge-bes.txt" | head -n 1)"
    else
        bad "the boot environments' datasets (judge.py bes): $(grep '^DIFF' "$R/logs/judge-bes.txt" | head -n 4 | tr '\n' ' ')(logs/judge-bes.txt)"
    fi
}

# When the guest booted (seconds), empty when it doesn't answer.
be_boot_time() { TMO=8 sshk "$gkey" 'kstat -p unix:0:system_misc:boot_time' 2>/dev/null | tr -d '\r' | awk '{ print $2 }'; }
# The running guest's oldest inactive BE activated: what that changed, the
# flags of `beadm list` and the pool's bootfs, in OUT.  1: beadm refused.
be_activate() { # NAME DATASET OUT
    local rc
    TMO=600 sshk "$gkey" "beadm activate '$1'" > "$3.activate" 2>&1; rc=$?
    sshk "$gkey" "beadm list -H | awk -F';' '{ print \"flags \" \$1 \" \" \$3 }' | sort; echo \"bootfs \$(zpool get -H -o value bootfs '${2%%/*}')\"" > "$3" 2>&1
    ((rc == 0)) && grep -qx "flags $1 N*R" "$3" && grep -qxF "bootfs $2" "$3"
}
# The running guest rebooted, and what came up added to OUT: / , the kernel
# and the services down.  1: it didn't come back (console LOG).
# (shutdown in the background under nohup: one on the ssh session is killed
# with it, before its reboot.)
be_reboot() { # OUT LOG
    local was now i
    was=$(be_boot_time)
    [[ -n $was ]] || { echo "ht1-bsd: no boot time from the guest before its reboot" >&2; return 1; }
    TMO=30 sshk "$gkey" 'nohup /usr/sbin/shutdown -y -i6 -g0 < /dev/null > /dev/null 2>&1 &' >/dev/null 2>&1
    for i in $(seq 120); do
        now=$(be_boot_time)
        [[ -n $now && $now != "$was" ]] && break
        log_panicked "$2" && return 1
        ((i < 120)) || return 1
        sleep 5
    done
    be_seen "$1"
}
# What the running guest came up as, added to OUT: / , the kernel and the
# services down ("unread WHY" for those when ask, ht1-bsd.sh's, got no whole
# answer: nothing is compared with it then).
be_seen() { # OUT
    sshk "$gkey" "awk '\$2 == \"/\" { print \"root \" \$1 }' /etc/mnttab; echo \"uname \$(uname -v)\"" >> "$1" 2>&1
    if ask "$gkey" "$BOOTSTATE" "$1.state" && ((ASK_RC == 0)); then cat "$1.state" >> "$1"
    else echo "unread the services down: ${ASK_WHY:-exit $ASK_RC: $(tail -n 1 "$1.state")}" >> "$1"; fi
    rm -f "$1.state"
    grep -q '^root ' "$1"
}
# Where the two halves below keep what they saw.
be_out() { echo "$R/logs/be-boot-$1.txt"; }   # WHO

# The baseline, at the source phase's end: the source booted again with
# --snapshot (the overlay the backup reads isn't touched), its oldest
# inactive BE activated and booted.  Whether a source can do that isn't what
# the run tests: one that can't is a note, and be_boot_restored asks less.
# (OUT's last line: "booted yes", "booted no", or a lone "activated no" for a
# refusal; no OUT when the source didn't come up at all.)
be_boot_source() {
    be_has || return 0
    if [[ -n ${HT_BE_MODE:-} ]]; then be_pending_source; return; fi
    local name ds out why="" log=$R/logs/source-be-serial.log wrc
    out=$(be_out source); rm -f "$out" "$out.activate"
    IFS=$'\t' read -r name ds < <(be_py oldest "$R/dumps/src.json")
    vm_up "$SRC" "$log" --snapshot "${fw[@]}" "${s_guest[@]}" ${src_more[@]+"${src_more[@]}"}
    vm_wait "$gkey" "$log"; wrc=$?
    if ((wrc != 0)); then why="its second boot: $(wait_why $wrc)"
    elif ! be_activate "$name" "$ds" "$out"; then why="beadm activate: $(tail -n 1 "$out.activate")"; echo "activated no" > "$out"
    elif ! be_reboot "$out" "$log"; then why="the reboot into it: no SSH"
    elif ! grep -qxF "root $ds" "$out"; then why="the reboot came up from $(sed -n 's/^root //p' "$out")"
    fi
    [[ ! -s $out ]] || grep -qx 'activated no' "$out" || echo "booted $([[ -z $why ]] && echo yes || echo no)" >> "$out"
    if [[ -z $why ]]; then say "note: the source boots its oldest inactive boot environment $name once activated (the baseline)"
    else say "note: harness: the source's oldest inactive boot environment $name isn't a baseline: $why (logs/source-be-serial.log)"; fi
    vm_down "$gkey"
}

# The restored disk's boot (--snapshot too), after its dump: the same BE
# activated and booted, all of it as on the source.  With a source that
# didn't boot it, the flags and bootfs alone; with one that couldn't activate
# it, nothing; with no source to go by (a run from a later phase), the BE by
# itself.  (The json pass's verify is of the
# same restore: once is enough.)
be_boot_restored() {
    be_has || return 0
    [[ -z ${JPASS:-} ]] || return 0
    local name ds out src un t="old boot environment activated and booted"
    out=$(be_out restored) src=$(be_out source); rm -f "$out" "$out.activate"
    IFS=$'\t' read -r name ds < <(be_py oldest "$R/dumps/src.json")
    if grep -qx 'activated no' "$src" 2>/dev/null; then say "note: harness: the old boot environment $name isn't tried: the source couldn't activate it"; return; fi
    be_activate "$name" "$ds" "$out" ||
        { bad "$t ($name): beadm activate on the restored disk: $(tail -n 1 "$out.activate") $(tr '\n' ';' < "$out")"; return; }
    if grep -qx 'booted no' "$src" 2>/dev/null; then
        if diff <(grep -E '^(flags|bootfs) ' "$src") "$out" > "$out.diff"; then
            ok "old boot environment activated ($name): beadm's flags and bootfs as on the source, which didn't boot it (a note above): not booted"
        else
            bad "old boot environment activated ($name): beadm's flags and bootfs aren't the source's: $(grep '^[<>]' "$out.diff" | head -n 4 | tr '\n' ' ')"
        fi
        return
    fi
    be_reboot "$out" "$R/logs/restored-serial.log" || { bad "$t ($name): no SSH after the restored disk's reboot (logs/restored-serial.log)"; return; }
    grep -qxF "root $ds" "$out" || { bad "$t ($name): / is $(sed -n 's/^root //p' "$out"), not $ds (logs/restored-serial.log)"; return; }
    if un=$(grep -hs '^unread ' "$out" "$src"); then
        harness "$t ($name): / is $ds; not compared with the source: $(head -n 1 <<<"${un#unread }")"
    elif [[ ! -s $src ]]; then
        ok "$t ($name): / is $ds, $(sed -n 's/^uname //p' "$out"); no baseline of the source to compare with"
    elif diff <(grep -v '^booted ' "$src") "$out" > "$out.diff"; then
        ok "$t ($name): / is $ds, $(sed -n 's/^uname //p' "$out"), beadm's flags, bootfs and boot state as on the source ($(grep -c '^down ' "$out") services down on both)"
    else
        bad "$t ($name): not as on the source: $(grep '^[<>]' "$out.diff" | head -n 5 | tr '\n' ' ')(logs/be-boot-source.txt, be-boot-restored.txt)"
    fi
}

# ---- HT_BE_MODE: an activation awaiting its reboot ----

# The source's oldest inactive BE activated, before its dump (beadm's own
# list says which: there is no dump yet).  Its disks keep it, so the backup
# sees it too.  1: it couldn't be, and the run has said so.
be_pend() {
    [[ -n ${HT_BE_MODE:-} ]] || return 0
    local name
    name=$(sshk "$gkey" "beadm list -H" 2>/dev/null | tr -d '\r' | awk -F';' '$3 !~ /[NR]/ && $7 ~ /^[0-9]+$/ { print $7 " " $1 }' | sort -n | head -n 1 | cut -d' ' -f2-)
    [[ -n $name ]] || { harness "HT_BE_MODE=$HT_BE_MODE: the source has no inactive boot environment to activate"; return 1; }
    TMO=600 sshk "$gkey" "beadm activate '$name'" > "$R/logs/be-pending.txt" 2>&1 ||
        { harness "HT_BE_MODE=$HT_BE_MODE: beadm activate $name on the source: $(tail -n 1 "$R/logs/be-pending.txt")"; return 1; }
    say "note: HT_BE_MODE=$HT_BE_MODE: $name activated on the source, and not rebooted into"
}
# The baseline: what the source itself boots next (--snapshot).  Nothing to
# see when the backup won't hold it.
be_pending_source() {
    be_bare && return 0
    local out log=$R/logs/source-be-serial.log wrc
    out=$(be_out source); rm -f "$out"
    vm_up "$SRC" "$log" --snapshot "${fw[@]}" "${s_guest[@]}" ${src_more[@]+"${src_more[@]}"}
    vm_wait "$gkey" "$log"; wrc=$?
    if ((wrc != 0)); then say "note: harness: the source doesn't come up in its activated boot environment, so there is no baseline: $(wait_why $wrc) (logs/source-be-serial.log)"
    else be_seen "$out"; fi
    vm_down "$gkey"
}
# The restored disk, booted as it came back: from the BE that was activated,
# with nothing said of it, or (pending-bare) from the one that was booted, with
# load's warnings (on its standard error: its log has the commands too, whose
# text holds them).
be_pending_restored() {
    local t="activation pending on the source" pend booted want out src said w un
    IFS=$'\t' read -r pend booted < <(be_py pending "$R/dumps/src.json")
    [[ -n $pend ]] || { bad "$t: its dump has none (HT_BE_MODE=$HT_BE_MODE)"; return; }
    want=$pend; ! be_bare || want=$booted
    out=$(be_out restored) src=$(be_out source); rm -f "$out"
    sshk "$gkey" "echo \"bootfs \$(zpool get -H -o value bootfs '${pend%%/*}')\"" > "$out" 2>&1
    be_seen "$out"
    if grep -qxF "root $want" "$out" && grep -qxF "bootfs $want" "$out"; then
        ok "$t: the restored disk boots $want, its bootfs ($pend was activated, $booted booted)"
    else
        bad "$t: the restored disk: / is $(sed -n 's/^root //p' "$out"), bootfs $(sed -n 's/^bootfs //p' "$out"), want $want ($pend was activated, $booted booted)"
    fi
    said=$(cat "$R"/logs/rebuild-*.err)
    if be_bare; then
        for w in "didn't come back whole: the bootfs of pool .* stays $booted\$" "boot environment .* came back empty"; do
            if grep -q "$w" <<<"$said"; then ok "$t, not in the backup: load warns: $w"
            else bad "$t, not in the backup: load doesn't warn (logs/rebuild-*.err): $w"; fi
        done
        src=$R/logs/source-bootstate.txt
    elif w=$(grep -E "came back empty|come back whole" <<<"$said"); then
        bad "$t: load warns of a whole backup: $(head -n 2 <<<"$w" | tr '\n' ' ')(logs/rebuild-*.err)"
    fi
    if un=$(grep -hs '^unread ' "$out" "$src"); then harness "$t: its services not compared with the source's: $(head -n 1 <<<"${un#unread }")"
    elif [[ ! -e $src ]]; then say "note: $t: no baseline of the source's services to compare with"
    elif diff <(grep '^down ' "$src") <(grep '^down ' "$out") > "$out.diff"; then ok "$t: its services as on the source"
    else bad "$t: its services aren't the source's: $(grep '^[<>]' "$out.diff" | head -n 5 | tr '\n' ' ')"; fi
    be_bare && return 0   # (its bootfs differs, by design)
    put "$gkey" "$HOLT" /tmp/bko-holt
    if sshk "$gkey" /tmp/bko-holt dump > "$R/dumps/restored.json" 2> "$R/logs/restored-dump.err"; then be_judge
    else bad "dump of the restored system: $(tail -n 1 "$R/logs/restored-dump.err")"; fi
}
