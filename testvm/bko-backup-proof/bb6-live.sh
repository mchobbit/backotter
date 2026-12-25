# BB6's QEMU proof (docs/design/bko-backup.md, build step BB6), sourced by
# a copy of ht1.sh patched by bb5-patch.sh (BB5_LIVE=this file).  Phases:
#
#   live    the source (ht1.sh's overlay, after its source phase) booted
#           again with a blank target disk; the bundle (the release
#           bko-backup, holt-bin's bko-holt, rustic-bko, SHA256SUMS)
#           installed in /usr/local/lib/backotter and the state written by
#           hand (setup is BB7): install ID, password, config.json naming the
#           target by UUID and the repository rustic-bko init made in the
#           store's machines/ID/repo.  `bko-backup run --json` twice: the
#           first with the target unmounted (the run mounts it), the second
#           (incremental) with the system's mount.  F11 samples every
#           process's cmdline and environ during both and greps the logs
#           after.  The runs' tags, system.json, store files and logs
#           checked; the repository copied into the share; the rebuild
#           restores the second run's snapshot from its own layout; then as
#           BB5 (bb5_churn: what changed after the second run began).
#   faults  BB6_FAULTS on the source under --snapshot (nothing kept), the
#           bundle's rustic-bko a test wrapper (bb6-wrap.sh) that plants F2,
#           F3 and F4 once each when /run/bb6-fault names it.
#
# After every run and check: nothing mounted, no snapshot, dm or loop
# device, no bko process or inhibitor left (LEFT).

BB6_BIN=${BB6_BIN:?BB6_BIN: a directory with bko-backup, bko-holt and rustic-bko}
BB6_HERE=$(dirname "$(realpath "${BASH_SOURCE[0]}")")
BB5_CHURN=${BB5_CHURN:-$BB6_HERE/bb5-churn.py}
TG=/mnt/bb6-target
BK=/usr/local/lib/backotter
REAL=/usr/local/lib/bb6/rustic-bko.real

bb5_tdev() { echo "vd${letters[n]}"; }   # the target: the disk after the source's

bb6_boot() {  # LOG ARGS...
    local log=$1; shift
    gvars source; local svfw=("${VFW[@]}")
    CONSOLE_KEY=$ckey vm_up "${src[0]}" "$log" "${fw[@]}" "${svfw[@]}" "${extra_src[@]}" --disk "$R/bb5/target.qcow2" "$@"
    vm_wait "$gkey"
}

# The bundle, the state and the store's repository, by hand (setup is
# BB7).  WRAP=1: the bundle's rustic-bko is bb6-wrap.sh.  Sets ID, RID,
# TUUID; the target is left mounted at TG.
bb6_setup() {  # WRAP
    local wrap=$1 d i disks=""
    d=/dev/$(bb5_tdev)
    ID=$(cat /proc/sys/kernel/random/uuid)
    for ((i = 0; i < n; i++)); do disks+=" $(sdisk "$i")"; done
    sshk "$gkey" "rm -rf /run/bb6-in; mkdir -m 700 /run/bb6-in" || return 1
    gput "$gkey" "$BB6_BIN/bko-backup" /run/bb6-in/bko-backup && gput "$gkey" "$BB6_BIN/bko-holt" /run/bb6-in/bko-holt &&
        gput "$gkey" "$BB6_BIN/rustic-bko" /run/bb6-in/rustic-bko && gput "$gkey" "$BB6_HERE/bb6-wrap.sh" /run/bb6-in/wrap.sh &&
        gput "$gkey" "$S/repo-password" /run/bb6-in/pw || return 1
    sshk "$gkey" "set -e; d=$d; id=$ID; wrap=$wrap
        install -d -m 755 -o root -g root /usr/local/lib $BK /usr/local/lib/bb6 /usr/local/sbin
        install -m 755 -o root -g root /run/bb6-in/bko-backup /run/bb6-in/bko-holt $BK/
        install -m 755 -o root -g root /run/bb6-in/rustic-bko $REAL
        if [ \$wrap = 1 ]; then install -m 755 -o root -g root /run/bb6-in/wrap.sh $BK/rustic-bko; else install -m 755 -o root -g root /run/bb6-in/rustic-bko $BK/rustic-bko; fi
        (cd $BK && sha256sum bko-backup bko-holt rustic-bko > SHA256SUMS && chmod 644 SHA256SUMS)
        ln -sfn $BK/bko-backup /usr/local/sbin/bko-backup
        install -d -m 700 /var/lib/backotter
        install -m 600 /run/bb6-in/pw /var/lib/backotter/password
        echo \$id > /var/lib/backotter/install-id; chmod 600 /var/lib/backotter/install-id
        [ -b \$d ]; if blkid \$d >/dev/null 2>&1; then echo \"\$d is not blank\" >&2; exit 1; fi
        if command -v mkfs.ext4 >/dev/null; then mkfs.ext4 -q -F -L bkotarget \$d; else mkfs.xfs -q -f -L bkotarget \$d; fi
        udevadm settle 2>/dev/null || sleep 2
        mkdir -p $TG; mount \$d $TG
        install -d -m 755 $TG/backotter $TG/backotter/machines; install -d -m 700 $TG/backotter/machines/\$id
        : > /run/bb6-empty.toml
        RUSTIC_REPOSITORY=local:$TG/backotter/machines/\$id/repo $REAL -P /run/bb6-empty.toml --password-file /var/lib/backotter/password --no-progress --no-cache init > /run/bb6-init.log 2>&1 || { tail -3 /run/bb6-init.log >&2; exit 1; }
        rid=\$(RUSTIC_REPOSITORY=local:$TG/backotter/machines/\$id/repo $REAL -P /run/bb6-empty.toml --password-file /var/lib/backotter/password --no-progress --no-cache cat config | tr -d ' \n' | sed -n 's/.*\"id\":\"\([0-9a-f]\{64\}\)\".*/\1/p')
        [ -n \"\$rid\" ]
        ds=''; for x in$disks; do s=\$(tr -d ' \n' < /sys/block/\$x/serial 2>/dev/null || true); [ -n \"\$s\" ] || s=\$x; ds=\"\$ds\${ds:+, }\\\"\$s\\\"\"; done
        u=\$(blkid -s UUID -o value \$d)
        printf '{\"format\": \"bko-backup-config\", \"schema\": 1,\n \"target\": {\"kind\": \"local\", \"uuid\": \"%s\"},\n \"repository_id\": \"%s\", \"disks\": [%s], \"excludes\": []}\n' \"\$u\" \"\$rid\" \"\$ds\" > /var/lib/backotter/config.json
        chmod 600 /var/lib/backotter/config.json
        rm -rf /run/bb6-in
        echo \"\$u \$rid\"; cat /var/lib/backotter/config.json >&2" > "$R/bb5/setup.txt" 2> "$R/logs/bb6-setup.err" || return 1
    read -r TUUID RID < "$R/bb5/setup.txt"
    [[ -n $TUUID && -n $RID ]]
}

# rustic-bko itself in the guest, on the machine's repository (the target at TG).
RX() { echo "RUSTIC_PASSWORD_FILE=/var/lib/backotter/password $REAL -P /run/bb6-empty.toml -r $TG/backotter/machines/${1:-$ID}/repo --no-progress --no-cache"; }

LEFT='echo "mountinfo-bko $(grep -c -e /run/bko-backup -e bko-holt- /proc/self/mountinfo)"
echo "run-bko-backup $(ls -A /run/bko-backup 2>/dev/null | tr "\n" " ")"
command -v zfs >/dev/null && echo "zfs-snaps $(zfs list -H -t snapshot -o name 2>/dev/null | grep -cE "@bko-backup-[0-9]{8}-[0-9]{6}")"
command -v lvs >/dev/null && echo "lv-snaps $(lvs --noheadings -o lv_name 2>/dev/null | grep -c bko-backup)"
command -v btrfs >/dev/null && echo "btrfs-snapdir $(ls -A /.bko-backup-snap 2>/dev/null | wc -l)"
command -v dmsetup >/dev/null && echo "dm-bko $(dmsetup ls 2>/dev/null | grep -c bko)"
echo "loop-bko $(losetup -a 2>/dev/null | grep -c -e bko -e /run/bko-holt)"
echo "procs-bko $(ps -eo comm= | grep -cE "^(bko-backup|bko-holt|rustic-bko|systemd-inhibit|elogind-inhibit)")"
command -v systemd-inhibit >/dev/null && echo "inhibit-bko $(systemd-inhibit --list --no-legend 2>/dev/null | grep -ci bko)"'
bb5_left_ok() {  # FILE: every count 0, the dir listing empty
    awk '$1 == "run-bko-backup" { if (NF > 1) bad = 1; next } NF == 2 && $2 != 0 { bad = 1 } END { exit bad }' "$1"
}

# One run in the guest: NAME, then run's own arguments; its exit status
# returned, its document in R/bb5/NAME.json, its stderr in logs.
bb6_run() {
    local name=$1; shift
    TMO=${BB6_TMO:-5400} sshk "$gkey" "$BK/bko-backup run --json $*" > "$R/bb5/$name.json" 2> "$R/logs/bb6-$name.err"
    local rc=$?
    sleep 1
    sshk "$gkey" "$LEFT" > "$R/logs/bb6-$name-left.txt" 2>&1
    say "  $name: exit $rc, code $(bb5_field "$name" code), snapshot $(bb5_field "$name" snapshot), checked $(bb5_field "$name" checked): $(bb5_field "$name" text | head -2 | tr '\n' ' ')"
    return $rc
}
# `bko-backup check ARGS` in the guest, as NAME: exit status, stderr in logs.
bb6_check() {
    local name=$1; shift
    TMO=${BB6_TMO:-5400} sshk "$gkey" "$BK/bko-backup check $*" > "$R/logs/bb6-$name.out" 2> "$R/logs/bb6-$name.err"
    local rc=$?
    sleep 1
    sshk "$gkey" "$LEFT" > "$R/logs/bb6-$name-left.txt" 2>&1
    say "  $name: check $*: exit $rc: $(grep -v '^ *$' "$R/logs/bb6-$name.err" | tail -2 | tr '\n' ' ')"
    return $rc
}
bb5_field() { python3 -I -c 'import json, sys
d = json.load(open(sys.argv[1])); v = d.get(sys.argv[2])
print("\n".join(v) if isinstance(v, list) and all(isinstance(x, str) for x in v) else (json.dumps(v) if isinstance(v, (list, dict)) else v))' "$R/bb5/$1.json" "$2" 2>/dev/null; }

bb6_left() {  # NAME: PASS or FAIL
    if bb5_left_ok "$R/logs/bb6-$1-left.txt"; then ok "$1: nothing left ($(tr '\n' ' ' < "$R/logs/bb6-$1-left.txt"))"
    else bad "$1: left behind: $(tr '\n' ' ' < "$R/logs/bb6-$1-left.txt")"; fi
}

# The repository's snapshots as the guest's rustic-bko lists them (target at TG): one line each, oldest first:
# ID TIME PARENT TAGS(comma) DATA_ADDED FILES_NEW FILES_CHANGED FILES_UNMODIFIED
bb6_snaps() {  # OUT [machine ID]
    sshk "$gkey" "$(RX "${2:-}") snapshots --json" > "$1.json" 2> "$1.err"
    python3 -I -c 'import json, sys
def walk(v):
    if isinstance(v, dict):
        if "tree" in v and "id" in v: yield v
        else:
            for x in v.values(): yield from walk(x)
    elif isinstance(v, list):
        for x in v: yield from walk(x)
ss = sorted(walk(json.load(open(sys.argv[1]))), key=lambda s: s.get("time", ""))
for s in ss:
    m = s.get("summary") or {}
    print(s["id"], s.get("time", "-"), s.get("parent") or "-", ",".join(s.get("tags") or []) or "-", m.get("data_added", "-"), m.get("files_new", "-"), m.get("files_changed", "-"), m.get("files_unmodified", "-"))' "$1.json" > "$1" 2>> "$1.err"
}
bb6_tags() { awk -v id="$2" '$1 == id {print $4}' "$1"; }   # SNAPS ID

bb6_want() {  # NAME RC WANT_RC WANT_CODE GREP: one PASS or FAIL line
    local name=$1 rc=$2 wrc=$3 wcode=$4 pat=$5 code text why=""
    code=$(bb5_field "$name" code) text=$(bb5_field "$name" text)
    [[ $rc == "$wrc" ]] || why+="exit $rc, want $wrc; "
    [[ $code == "$wcode" ]] || why+="code ${code:-none}, want $wcode; "
    local all; all="$text"$'\n'"$(bb5_field "$name" said)"
    if [[ -n $pat ]] && ! grep -qE -- "$pat" <<<"$all"; then why+="nothing names /$pat/; "; fi
    bb5_left_ok "$R/logs/bb6-$name-left.txt" || why+="left behind: $(tr '\n' ' ' < "$R/logs/bb6-$name-left.txt"); "
    if [[ -z $why ]]; then ok "$name: exit $rc, $code: $(echo "$text" | head -2 | tr '\n' ' ')"
    else bad "$name: ${why}text: $(echo "$text" | head -2 | tr '\n' ' ')$(grep -v '^bko-backup: ' "$R/logs/bb6-$name.err" | tail -1)"; fi
    [[ -z $why ]]
}

# system.json of snapshot SNAP (dumped on the host from the share's copy) held to the run's facts.
bb6_sysjson() {  # SNAP SEQ OUT
    "$BB6_BIN/rustic-bko" -r "$S/repo" --password-file "$S/repo-password" --no-progress --no-cache dump "$1:/.bko-holt/system.json" > "$3" 2> "$3.err" || { echo "dump failed: $(tail -1 "$3.err")"; return 1; }
    python3 -I -c 'import json, sys
d = json.load(open(sys.argv[1])); id_, rid, seq = sys.argv[2], sys.argv[3], int(sys.argv[4])
why = []
m, b, l = d.get("machine") or {}, d.get("backup") or {}, d.get("layout") or {}
if m.get("install_id") != id_: why.append("machine.install_id %r" % m.get("install_id"))
if b.get("repository_id") != rid: why.append("backup.repository_id %r" % b.get("repository_id"))
if d.get("sequence") != seq: why.append("sequence %r, want %d" % (d.get("sequence"), seq))
if not str(d.get("written_by", "")).startswith("bko-backup "): why.append("written_by %r" % d.get("written_by"))
if "snapshot_root" not in l: why.append("no layout.snapshot_root")
if not l.get("storage"): why.append("no layout.storage")
cap = b.get("capture")
if not isinstance(cap, list) or not cap: why.append("backup.capture %r" % cap)
if (b.get("repository") or {}).get("kind") != "local": why.append("backup.repository %r" % b.get("repository"))
hows = sorted({c.get("how") for c in cap or []})
print("; ".join(why) if why else "ok: install_id, repository_id, sequence %d, written_by %s, capture %d (%s), layout with snapshot_root, layouts_since %s" % (seq, d.get("written_by"), len(cap), ",".join(map(str, hows)), d.get("layouts_since")))
sys.exit(1 if why else 0)' "$3" "$ID" "$RID" "$2"
}

phase_live() {
    say "== live (BB6): bko-backup run backs up the running source, twice"
    mkdir -p "$R/bb5"; rm -f "$R/bb5/snapshot" "$R/bb5/t0" "$R/bb5/churn.txt" "$R/bb5/src-meta-orig.json.zst"
    rm -f "$R/bb5/target.qcow2"; qemu-img create -q -f qcow2 "$R/bb5/target.qcow2" "${BB5_TARGET_GIB:-24}G"
    rm -rf "$S/repo"; head -c 24 /dev/urandom | base64 > "$S/repo-password"; chmod 600 "$S/repo-password"
    bb6_boot "$R/logs/live-serial.log" || { bad "live: the source boots with the target disk (no SSH)"; vm_down "$gkey"; return; }
    bb6_setup 0 || { bad "live: the bundle, state and repository by hand ($(tail -2 "$R/logs/bb6-setup.err" | tr '\n' ' '))"; vm_down "$gkey"; return; }
    ok "live: bundle in $BK (bko-backup $("$BB6_BIN/bko-backup" --version | head -1), bko-holt $(cat "$BB6_BIN/holt-commit" | cut -c1-12), $("$BB6_BIN/rustic-bko" --version | head -1)), install ID $ID, target $(bb5_tdev) UUID $TUUID, repository $RID"
    sed 's/^/  config: /' "$R/logs/bb6-setup.err" | grep -v '^  config: $' >> "$R/report.txt"
    sshk "$gkey" "umount $TG"
    # F11: the secrets the run must never show, sampled from every process while it runs.
    umask 077; { cat "$S/repo-password"; [[ -n $gpass ]] && { cat "$gpass"; echo; }; } | grep . > "$R/bb5/secrets"; umask 022
    scpk "$gkey" "$R/bb5/secrets" root@127.0.0.1:/run/bb6-secrets && gput "$gkey" "$BB6_HERE/bb6-f11.sh" /run/bb6-f11.sh &&
        sshk "$gkey" "chmod 600 /run/bb6-secrets; rm -f /run/bb6-f11-stop; setsid -f sh /run/bb6-f11.sh > /run/bb6-f11.txt 2>&1 < /dev/null" ||
        bad "F11: the sampler started"
    say "  F11: sampling every process's cmdline and environ for $(grep -c . "$R/bb5/secrets") secrets (the repository password$([[ -n $gpass ]] && echo ', the LUKS passphrase'))"
    # Run 1: the target unmounted, the run mounts it in its namespace.
    sshk "$gkey" 'date +%s' > "$R/bb5/t0-run1"
    bb6_run run1
    local rc=$? s1 s2
    s1=$(bb5_field run1 snapshot)
    bb6_left run1
    if [[ $rc == 0 && $(bb5_field run1 code) == checked && $(bb5_field run1 checked) == True && -n $s1 && $s1 != None ]]; then
        ok "live: run 1 (target unmounted) checked, snapshot $s1"
    else
        bad "live: run 1: exit $rc, code $(bb5_field run1 code): $(bb5_field run1 text | head -3 | tr '\n' ' ')$(grep -v '^bko-backup: ' "$R/logs/bb6-run1.err" | tail -2 | tr '\n' ' ')"
        grep '^bko-backup: ' "$R/logs/bb6-run1.err" | tail -15 | sed 's/^/  /' >> "$R/report.txt"
        vm_down "$gkey"; return
    fi
    bb5_field run1 said | grep . | sed 's/^/  said: /' | tee -a "$R/report.txt"
    say "  capture: $(bb5_field run1 capture_line)"
    # Run 2 (incremental): the target mounted by the system.
    sshk "$gkey" "mount /dev/disk/by-uuid/$TUUID $TG"
    sshk "$gkey" 'date +%s' > "$R/bb5/t0"
    bb6_run run2
    rc=$?
    s2=$(bb5_field run2 snapshot)
    bb6_left run2
    if [[ $rc == 0 && $(bb5_field run2 code) == checked && $(bb5_field run2 checked) == True && -n $s2 && $s2 != None ]]; then
        ok "live: run 2 (incremental, the system's mount of the target) checked, snapshot $s2"
    else
        bad "live: run 2: exit $rc, code $(bb5_field run2 code): $(bb5_field run2 text | head -3 | tr '\n' ' ')$(grep -v '^bko-backup: ' "$R/logs/bb6-run2.err" | tail -2 | tr '\n' ' ')"
        grep '^bko-backup: ' "$R/logs/bb6-run2.err" | tail -15 | sed 's/^/  /' >> "$R/report.txt"
        vm_down "$gkey"; return
    fi
    # F11: during, then after.
    sshk "$gkey" 'touch /run/bb6-f11-stop; sleep 2; cat /run/bb6-f11.txt' > "$R/logs/bb6-f11-sampler.txt" 2>&1
    sshk "$gkey" "M=$TG/backotter/machines/$ID
        echo \"files \$(grep -rlaFf /run/bb6-secrets /var/log /var/lib/backotter /run/backotter /etc/backotter \$M/logs \$M/README.txt \$M/backups.txt $TG/backotter/README.txt $TG/backotter/store.json --exclude=password 2>/dev/null | tr '\n' ' ')\"
        echo \"journal \$(journalctl -b --no-pager -o cat 2>/dev/null | grep -caFf /run/bb6-secrets)\"
        echo \"journal-lines \$(journalctl -b --no-pager -o cat 2>/dev/null | wc -l)\"
        echo \"logs-read \$(find /var/log/backotter \$M/logs -type f | wc -l)\"" > "$R/logs/bb6-f11-after.txt" 2>&1
    local hits host_hits samples
    hits=$(grep -c '^HIT' "$R/logs/bb6-f11-sampler.txt") samples=$(sed -n 's/^samples //p' "$R/logs/bb6-f11-sampler.txt")
    host_hits=$(grep -laFf "$R/bb5/secrets" "$R"/logs/bb6-* "$R"/bb5/run*.json 2>/dev/null | tr '\n' ' ')
    if [[ $hits == 0 && ${samples:-0} -gt 10 ]] && grep -qx 'files ' "$R/logs/bb6-f11-after.txt" && grep -qx 'journal 0' "$R/logs/bb6-f11-after.txt" && [[ -z $host_hits ]]; then
        ok "F11: no secret in any process's cmdline or environ over $samples samples of both runs, nor in /var/log, /var/lib/backotter (but its password), the store's logs and files, the journal ($(sed -n 's/^journal-lines //p' "$R/logs/bb6-f11-after.txt") lines), the runs' output ($(sed -n 's/^logs-read //p' "$R/logs/bb6-f11-after.txt") log files)"
    else
        bad "F11: hits: sampler $hits of ${samples:-?} samples ($(grep '^HIT' "$R/logs/bb6-f11-sampler.txt" | sort -u | head -3 | tr '\n' ' ')), after: $(tr '\n' ' ' < "$R/logs/bb6-f11-after.txt"), host: ${host_hits:-none}"
    fi
    sshk "$gkey" 'rm -f /run/bb6-secrets /run/bb6-f11.sh /run/bb6-f11-stop'
    # The store, the state and the logs.
    sshk "$gkey" "M=$TG/backotter/machines/$ID
        echo \"store.json \$(tr -d '\n ' < $TG/backotter/store.json)\"
        echo \"store-readme \$(test -s $TG/backotter/README.txt && echo yes)\"
        echo \"machine-mode \$(stat -c %a \$M)\"
        echo \"backups.txt \$(grep -vc '^#' \$M/backups.txt)\"
        echo \"readme-machine \$(grep -c '^Machine: ' \$M/README.txt)\"
        echo \"readme-last \$(grep -c '^Last backup: ' \$M/README.txt)\"
        echo \"store-logs \$(ls \$M/logs | wc -l) marked \$(ls \$M/logs/*/bko-backup.run 2>/dev/null | wc -l)\"
        echo \"var-logs \$(ls /var/log/backotter | wc -l) marked \$(ls /var/log/backotter/*/bko-backup.run 2>/dev/null | wc -l)\"
        echo \"sequence \$(cat /var/lib/backotter/sequence)\"
        echo \"layouts-since \$(test -s /var/lib/backotter/layouts-since && echo yes)\"
        echo \"damaged \$(test -e /var/lib/backotter/damaged && echo yes)\"
        echo \"state \$(ls /var/lib/backotter | tr '\n' ' ')\"
        echo \"last-log \$(ls -d \$M/logs/* | tail -1 | xargs -I{} sh -c 'tail -1 {}/run.log' | cut -c1-300)\"
        sed 's/^/backups-line /' \$M/backups.txt" > "$R/logs/bb6-store.txt" 2>&1
    sed 's/^/  /' "$R/logs/bb6-store.txt" | tee -a "$R/report.txt" > /dev/null
    local sv; sv() { sed -n "s/^$1 //p" "$R/logs/bb6-store.txt" | head -1; }
    if [[ $(sv store.json) == *'"format":"backotter-store"'* && $(sv store-readme) == yes && $(sv machine-mode) == 700 && $(sv backups.txt) == 2 && $(sv readme-machine) == 1 && $(sv readme-last) == 1 &&
          $(sv store-logs) == "2 marked 2" && $(sv var-logs) == "2 marked 2" && $(sv sequence) == 2 && $(sv layouts-since) == yes && -z $(sv damaged) ]]; then
        ok "live: store files (store.json, README.txt, backups.txt 2 lines, the machine's README.txt with Machine: and Last backup:), 2 marked log folders in the store and /var/log/backotter, state sequence 2, layouts-since"
    else
        bad "live: store, logs or state not as two checked runs leave them (logs/bb6-store.txt)"
    fi
    # The tags, as the guest's rustic-bko lists them.
    bb6_snaps "$R/bb5/snaps-live"
    sed 's/^/  snapshot /' "$R/bb5/snaps-live" | tee -a "$R/report.txt" > /dev/null
    local t1 t2 p2
    t1=$(bb6_tags "$R/bb5/snaps-live" "$s1") t2=$(bb6_tags "$R/bb5/snaps-live" "$s2") p2=$(awk -v id="$s2" '$1 == id {print $3}' "$R/bb5/snaps-live")
    if [[ $(grep -c . "$R/bb5/snaps-live") == 2 && -n $t1 && -n $t2 && ,$t1, != *,bko-unchecked,* && ,$t2, != *,bko-unchecked,* && ,$t1,$t2, != *,partial:* && ,$t1,$t2, != *,bko-damaged,* ]]; then
        ok "live: two snapshots, neither bko-unchecked, partial or bko-damaged (tags: ${t1} / ${t2})"
    else
        bad "live: the snapshots' tags: $(tr '\n' ' ' < "$R/bb5/snaps-live") $(tail -1 "$R/bb5/snaps-live.err")"
    fi
    if [[ $p2 == "$s1" ]]; then ok "live: run 2's parent is run 1's snapshot (incremental: $(awk -v id="$s2" '$1 == id {print "data_added " $5 ", files new " $6 ", changed " $7 ", unmodified " $8}' "$R/bb5/snaps-live"))"
    else bad "live: run 2's parent ${p2:-none}, not run 1's $s1"; fi
    echo "$s2" > "$R/bb5/snapshot"
    # The repository into the share.
    if timeout 3600 scp -q -r -i "$gkey" -P "$PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null "root@127.0.0.1:$TG/backotter/machines/$ID/repo" "$S/" && [[ -f $S/repo/config ]]; then ok "live: repository copied to the share ($(du -sh "$S/repo" | cut -f1))"
    else bad "live: copy the repository out of the guest"; vm_down "$gkey"; return; fi
    local r why
    for r in "1 $s1" "2 $s2"; do
        set -- $r
        if why=$(bb6_sysjson "$2" "$1" "$R/bb5/system-run$1.json"); then ok "live: run $1's system.json: $why"
        else bad "live: run $1's system.json: $why"; fi
    done
    sshk "$gkey" "sync; umount $TG" >/dev/null 2>&1
    vm_down "$gkey"
    [[ -z $(ht_qemus "$R") ]] || { bad "live: the source didn't power off"; return; }
    rm -f "$R/bb5/target.qcow2"
    # The layout the restore plans from: the snapshot's own.
    rm -rf "$R/bb5/sl"; mkdir -m 700 "$R/bb5/sl"
    if "$S/bko-holt" snapshot-layout "$R/bb5/sl/layout.json" --repo "$S/repo" --password-file "$S/repo-password" --archiver "$BB6_BIN/rustic-bko" --snapshot "$s2" --install-id "$ID" > "$R/logs/bb5-snapshot-layout.log" 2>&1; then
        cp "$R/bb5/sl/layout.json" "$S/layout.json"
        ok "live: the restore's layout is run 2's snapshot's own (bko-holt snapshot-layout --install-id)"
        if python3 -I -c 'import json, sys; sys.exit(0 if json.load(open(sys.argv[1]))["storage"].get("luks_headers") else 1)' "$S/layout.json"; then
            rm -rf "$R/bb5/sl/hdr"
            if "$S/bko-holt" luks-headers "$S/layout.json" "$R/bb5/sl/hdr" --repo "$S/repo" --password-file "$S/repo-password" --archiver "$BB6_BIN/rustic-bko" --snapshot "$s2" > "$R/logs/bb6-luks-headers.log" 2>&1 &&
                    mv "$R/bb5/sl/hdr"/luks2-header-*.img "$S/" && rmdir "$R/bb5/sl/hdr"; then
                ok "live: the kept LUKS2 headers fetched from run 2's snapshot into the share (bko-holt luks-headers): $(cd "$S" && ls luks2-header-*.img 2>/dev/null | tr '\n' ' ')"
            else
                bad "live: bko-holt luks-headers: $(tail -2 "$R/logs/bb6-luks-headers.log" | tr '\n' ' ')"; return
            fi
        fi
    else
        bad "live: bko-holt snapshot-layout: $(tail -2 "$R/logs/bb5-snapshot-layout.log" | tr '\n' ' ')"; return
    fi
    # The source as it is now, offline: the record verify judges against.
    mkdir -p "$SRC_MP"
    local key=(); [[ -n $gpass ]] && key=(--key "$gpass")
    local -x VM_MOUNT_BTRFS_ROOT; VM_MOUNT_BTRFS_ROOT=$(tu_mount_root)
    (trap '' TERM INT HUP; exec "$T/vm-mount" --ro "${extra_src[@]}" "${key[@]}" "${src[0]}" "$SRC_MP") > "$R/logs/backup-mount.log" 2>&1 || { bad "live: mount the source read-only"; return; }
    HT_MOUNTED=$SRC_MP
    local t0; t0=$(cat "$R/bb5/t0")
    find "$SRC_MP" -newerct "@$((t0 - 2))" -printf '%P\n' > "$R/bb5/churn.txt" 2> "$R/logs/bb5-churn-find.err"
    python3 "$T/compare/fsmeta.py" record "$SRC_MP" "$(ht_meta_new src)" > "$R/logs/fsmeta-src.log" 2>&1 || bad "fsmeta record of the source"
    esp_record "$SRC_MP" src >> "$R/logs/esp-record.log" 2>&1 || bad "record the source's ESPs that nothing mounts (logs/esp-record.log)"
    (trap '' TERM INT HUP; exec "$T/vm-umount" "$SRC_MP") >> "$R/logs/backup-mount.log" 2>&1; HT_MOUNTED=
    cp "$(ht_meta src)" "$R/bb5/src-meta-orig.json.zst"
    ok "live: the source recorded offline after the runs; $(grep -c . "$R/bb5/churn.txt") paths changed since run 2 began ($t0)"
    cp "$BB6_BIN/rustic-bko" "$S/rustic-bko"; [[ $GARCH != amd64 ]] || cp "$BIN"/*.deb "$S/" 2>/dev/null
    [[ -n $gpass ]] && printf '%s' "$(cat "$gpass")" > "$S/passphrase"
    rm -f "$R/bb5/secrets"
    chmod -R a+rX "$S"
}

bb5_churn() {
    [[ -s $R/bb5/t0 && -f $R/bb5/src-meta-orig.json.zst ]] || return 0
    "$BB6_BIN/rustic-bko" -r "$S/repo" --password-file "$S/repo-password" --no-progress --no-cache ls "$(cat "$R/bb5/snapshot")" > "$R/bb5/snap-ls.txt" 2> "$R/logs/bb5-snap-ls.err"
    if python3 -I "$BB5_CHURN" "$T/compare" "$R/bb5/src-meta-orig.json.zst" "$(ht_meta dst)" "$R/bb5/churn.txt" "$(cat "$R/bb5/t0")" \
            "$(ht_meta_new src)" "$R/bb5/snap-ls.txt" > "$R/logs/bb5-churn.txt" 2>&1; then
        say "note: live: the source's record takes the restored entry for what changed after run 2 began: $(head -1 "$R/logs/bb5-churn.txt") (logs/bb5-churn.txt)"
        if python3 -I "$BB6_HERE/bb6-cache.py" "$T/compare" "$(ht_meta_new src)" "$R/bb5/snap-ls.txt" > "$R/logs/bb6-cache.txt" 2>&1; then
            say "note: live: $(tail -1 "$R/logs/bb6-cache.txt")"
        else
            bad "live: the rustic cache in the snapshot: $(tail -1 "$R/logs/bb6-cache.txt")"
        fi
    else
        bad "live: the churn patch of the source's record: $(tail -1 "$R/logs/bb5-churn.txt")"
        cp "$R/bb5/src-meta-orig.json.zst" "$(ht_meta_new src)"
    fi
}

# --- planted faults: the source under --snapshot ----------------------
bb6_fault() { sshk "$gkey" "rm -f /run/bb6-fault.done; echo $1 > /run/bb6-fault"; }
bb6_done() { sshk "$gkey" "cat /run/bb6-fault.done 2>/dev/null; test ! -e /run/bb6-fault || echo 'still armed'"; }

bb6_f10() {  # the target unplugged (its PCI device removed in the guest), then plugged back
    local d pci
    d=$(bb5_tdev)
    sshk "$gkey" "umount $TG 2>/dev/null; true"
    pci=$(sshk "$gkey" "p=\$(readlink -f /sys/block/$d/device); while [ -n \"\$p\" ] && [ \"\$p\" != / ]; do case \${p##*/} in [0-9a-f][0-9a-f][0-9a-f][0-9a-f]:*) echo \$p; break;; esac; p=\${p%/*}; done")
    [[ -n $pci ]] || { bad "F10: setup: no PCI device for $d"; return; }
    sshk "$gkey" "echo 1 > $pci/remove; sleep 2; test ! -e /dev/disk/by-uuid/$TUUID" || { bad "F10: setup: $d still there after removing $pci"; return; }
    bb6_run F10
    local rc=$? lines
    lines=$(bb5_field F10 text | grep -c .)
    bb6_want F10 $rc 4 target_absent "$TUUID|plugged|absent" && { [[ $lines == 1 ]] && ok "F10: said in one line ($(grep -c . "$R/logs/bb6-F10.err") lines on stderr: $(tail -1 "$R/logs/bb6-F10.err"))" || bad "F10: the text is $lines lines"; }
    [[ $(bb5_field F10 code) != checked ]] || bad "F10: code checked"
    sshk "$gkey" "echo 1 > /sys/bus/pci/rescan; for i in 1 2 3 4 5 6 7 8 9 10; do test -e /dev/disk/by-uuid/$TUUID && break; sleep 1; done; mount /dev/disk/by-uuid/$TUUID $TG" ||
        bad "F10: the target back after a PCI rescan"
}

bb6_f8() {  # dpkg's lock held (fcntl, as dpkg takes it); the next run passes
    sshk "$gkey" "command -v python3 >/dev/null && test -e /var/lib/dpkg/lock" || { bad "F8: setup: no python3 or dpkg on this guest"; return; }
    sshk "$gkey" "setsid -f python3 -c 'import fcntl, os, time
f = open(\"/var/lib/dpkg/lock\", \"r+\")
fcntl.lockf(f, fcntl.LOCK_EX)
open(\"/run/bb6-f8.pid\", \"w\").write(str(os.getpid()))
time.sleep(1800)' < /dev/null > /dev/null 2>&1; for i in 1 2 3 4 5; do test -s /run/bb6-f8.pid && break; sleep 1; done; grep -c POSIX /proc/locks" > "$R/logs/bb6-f8-setup.txt" 2>&1 || { bad "F8: setup: the lock not taken"; return; }
    bb6_run F8
    bb6_want F8 $? 4 busy "dpkg"
    sshk "$gkey" 'kill $(cat /run/bb6-f8.pid); rm -f /run/bb6-f8.pid; sleep 1'
    bb6_run F8-next
    bb6_want F8-next $? 0 checked "" && ok "F8: the next run passes, snapshot $(bb5_field F8-next snapshot)"
}

bb6_f3() {  # the added system.json changed after the backup
    bb6_fault F3
    bb6_run F3
    local rc=$? s; s=$(bb5_field F3 snapshot)
    say "  F3 planted: $(bb6_done | tr '\n' ' ')"
    bb6_want F3 $rc 1 "$(bb5_field F3 code)" "system\.json"
    [[ $(bb5_field F3 code) != checked ]] || bad "F3: code checked"
    bb6_snaps "$R/bb5/snaps-F3"
    if [[ -n $s && $s != None && ,$(bb6_tags "$R/bb5/snaps-F3" "$s"), == *,bko-unchecked,* ]]; then ok "F3: its snapshot $s stays bko-unchecked ($(bb6_tags "$R/bb5/snaps-F3" "$s"))"
    else bad "F3: its snapshot ${s:-none}: tags $(bb6_tags "$R/bb5/snaps-F3" "$s")"; fi
}

bb6_f4() {  # SIGKILL during the read-back, then a run
    local before after s
    bb6_snaps "$R/bb5/snaps-F4-before"
    bb6_fault F4
    bb6_run F4
    local rc=$?
    say "  F4 planted: $(bb6_done | tr '\n' ' ')"
    sleep 3
    sshk "$gkey" "$LEFT" > "$R/logs/bb6-F4-left.txt" 2>&1
    bb6_snaps "$R/bb5/snaps-F4-after"
    s=$(awk 'NR == FNR {a[$1]; next} !($1 in a) {print $1}' "$R/bb5/snaps-F4-before" "$R/bb5/snaps-F4-after")
    if [[ ($rc == 137 || $rc == 255) && $(bb6_done) == "F4 killed"* ]]; then ok "F4: bko-backup killed (SIGKILL) at the read-back's first check (ssh exit $rc)"
    else bad "F4: exit $rc, planted: $(bb6_done | tr '\n' ' ')"; fi
    bb6_left F4
    if [[ $(grep -c . <<<"$s") == 1 && ,$(bb6_tags "$R/bb5/snaps-F4-after" "$s"), == *,bko-unchecked,* ]]; then ok "F4: the killed run's snapshot $s stays bko-unchecked"
    else bad "F4: the killed run's snapshot(s) ${s:-none}: $(tr '\n' ' ' < "$R/bb5/snaps-F4-after")"; fi
    bb6_run F4-next
    bb6_want F4-next $? 0 checked "" && ok "F4: the next run checked, snapshot $(bb5_field F4-next snapshot); sweep: $(grep -iE 'swept|leftover|sweep' "$R/logs/bb6-F4-next.err" | head -2 | tr '\n' ' ')"
    bb6_snaps "$R/bb5/snaps-F4-next"
    [[ ,$(bb6_tags "$R/bb5/snaps-F4-next" "$s"), == *,bko-unchecked,* ]] && ok "F4: the killed run's snapshot still bko-unchecked after the next run" || bad "F4: the killed run's snapshot after the next run: $(bb6_tags "$R/bb5/snaps-F4-next" "$s")"
}

bb6_f2() {  # a pack corrupted after the backup, before the read-back
    bb6_fault F2
    bb6_run F2
    local rc=$? s; s=$(bb5_field F2 snapshot)
    say "  F2 planted: $(bb6_done | tr '\n' ' ')"
    bb6_want F2 $rc 6 damaged ""
    if grep -i stick "$R/logs/bb6-F2.err" | grep -vqi 'no stick'; then bad "F2: the run speaks of a stick: $(grep -i stick "$R/logs/bb6-F2.err" | head -1)"
    else ok "F2: no stick written (the run stops at step 13, before step 16; the stick is BB10)"; fi
    bb6_snaps "$R/bb5/snaps-F2"
    if [[ -n $s && $s != None && ,$(bb6_tags "$R/bb5/snaps-F2" "$s"), == *,bko-unchecked,* ]]; then ok "F2: its snapshot $s stays bko-unchecked"
    else bad "F2: its snapshot ${s:-none}: tags $(bb6_tags "$R/bb5/snaps-F2" "$s")"; fi
    sshk "$gkey" "cat /var/lib/backotter/damaged" > "$R/logs/bb6-F2-damaged.txt" 2>&1 && ok "F2: the repository marked damaged in state ($(tr '\n' ' ' < "$R/logs/bb6-F2-damaged.txt" | cut -c1-200))" || bad "F2: no state file damaged"
    bb6_run F2-again
    bb6_want F2-again $? 6 damaged "repair"
    bb6_check F2-repair --repair
    local crc=$?
    bb5_left_ok "$R/logs/bb6-F2-repair-left.txt" || bad "F2-repair: left behind: $(tr '\n' ' ' < "$R/logs/bb6-F2-repair-left.txt")"
    [[ $crc == 0 ]] && ok "F2: check --repair exit 0: $(grep -iE 'damaged|moved|repair' "$R/logs/bb6-F2-repair.err" | tail -3 | tr '\n' ' ' | cut -c1-400)" || bad "F2: check --repair exit $crc: $(tail -3 "$R/logs/bb6-F2-repair.err" | tr '\n' ' ')"
    sshk "$gkey" "test ! -e /var/lib/backotter/damaged && ls $TG/backotter/machines/$ID/damaged-packs" > "$R/logs/bb6-F2-after-repair.txt" 2>&1 && ok "F2: the mark gone, the pack kept in damaged-packs/ ($(tr '\n' ' ' < "$R/logs/bb6-F2-after-repair.txt" | cut -c1-80))" || bad "F2: after the repair: $(tr '\n' ' ' < "$R/logs/bb6-F2-after-repair.txt")"
    bb6_snaps "$R/bb5/snaps-F2-repaired"
    say "  F2 after the repair: $(awk '{print substr($1, 1, 8) " " $4}' "$R/bb5/snaps-F2-repaired" | tr '\n' ';')"
    bb6_run F2-after
    bb6_want F2-after $? 0 checked "" && ok "F2: check --repair then a run: checked, snapshot $(bb5_field F2-after snapshot)"
}

bb6_f18() {  # the machine's repository's newest snapshot names another install ID
    local old=$ID new
    new=$(cat /proc/sys/kernel/random/uuid)
    sshk "$gkey" "set -e; mv $TG/backotter/machines/$old $TG/backotter/machines/$new; echo $new > /var/lib/backotter/install-id" 2> "$R/logs/bb6-f18-setup.err" ||
        { bad "F18: setup: $(tail -1 "$R/logs/bb6-f18-setup.err")"; return; }
    bb6_run F18
    bb6_want F18 $? 3 another_machine "$old|another machine"
    [[ $(bb5_field F18 code) != checked ]] || bad "F18: code checked"
    sshk "$gkey" "mv $TG/backotter/machines/$new $TG/backotter/machines/$old; echo $old > /var/lib/backotter/install-id"
}

bb6_f14() {  # LUKS2: the only keyslot a systemd-tpm2 token's (swtpm)
    local dev
    dev=$(sshk "$gkey" "blkid -t TYPE=crypto_LUKS -o device | head -1")
    [[ -n $dev && -n $gpass ]] || { bad "F14: setup: no LUKS volume or passphrase"; return; }
    printf '%s' "$(cat "$gpass")" > "$R/bb5/pass"; chmod 600 "$R/bb5/pass"
    scpk "$gkey" "$R/bb5/pass" root@127.0.0.1:/run/bb6-pass; rm -f "$R/bb5/pass"
    local how="systemd-cryptenroll --tpm2-device=auto --wipe-slot=password (swtpm)"
    if ! sshk "$gkey" "set -e; ls /dev/tpmrm0 >/dev/null; systemd-cryptenroll --unlock-key-file=/run/bb6-pass --tpm2-device=auto --wipe-slot=password $dev" > "$R/logs/bb6-f14-enroll.txt" 2>&1; then
        # The farm's swtpm (0.7.1) is refused by this guest's systemd-cryptenroll: the same header made by
        # hand, a new keyslot (a random key) held by a systemd-tpm2 token, every other keyslot killed.
        say "note: F14: systemd-cryptenroll refused the swtpm ($(tail -1 "$R/logs/bb6-f14-enroll.txt")): the token-only header planted with cryptsetup instead"
        how="cryptsetup: a random-key keyslot, a systemd-tpm2 token (token import) holding it, every other keyslot killed"
        sshk "$gkey" "set -e; d=$dev; ks() { cryptsetup luksDump \$d | sed -n '/^Keyslots:/,/^Tokens:/p' | sed -n 's/^  \([0-9]*\): luks2.*/\1/p'; }
            old=\$(ks); head -c 32 /dev/urandom > /run/bb6-k
            cryptsetup luksAddKey -q --key-file /run/bb6-pass \$d /run/bb6-k
            new=\$(ks | grep -vxF \"\$old\")
            [ -n \"\$new\" ]
            printf '{\"type\":\"systemd-tpm2\",\"keyslots\":[\"%s\"],\"tpm2-blob\":\"AAAA\",\"tpm2-pcrs\":[7],\"tpm2-pcr-bank\":\"sha256\",\"tpm2-primary-alg\":\"ecc\",\"tpm2-policy-hash\":\"00\"}' \$new | cryptsetup token import \$d
            for s in \$old; do cryptsetup -q luksKillSlot \$d \$s; done
            rm -f /run/bb6-k" >> "$R/logs/bb6-f14-enroll.txt" 2>&1 ||
            { sshk "$gkey" "rm -f /run/bb6-pass /run/bb6-k"; bad "F14: setup: $(tail -2 "$R/logs/bb6-f14-enroll.txt" | tr '\n' ' ')"; return; }
    fi
    sshk "$gkey" "rm -f /run/bb6-pass; cryptsetup luksDump $dev | sed -n '/^Keyslots:/,/^Digests:/p' | grep -E '^  [0-9]+: '; cryptsetup luksDump $dev | sed -n '/^Tokens:/,/^Digests:/p' | grep -E '^  [0-9]+: |Keyslot'" > "$R/logs/bb6-f14-setup.txt" 2>&1
    say "  F14 planted on $dev by $how: $(tr '\n' ' ' < "$R/logs/bb6-f14-setup.txt" | tr -s ' ')"
    local u; u=$(sshk "$gkey" "blkid -s UUID -o value $dev")
    bb6_run F14
    bb6_want F14 $? 3 luks_token_only "${dev#/dev/}|$u|tpm2"
}

phase_faults() {
    say "== faults (BB6): ${BB6_FAULTS:-none}"
    [[ -n ${BB6_FAULTS:-} ]] || return 0
    mkdir -p "$R/bb5"
    rm -f "$R/bb5/target.qcow2"; rm -rf "$R/bb5/f14-tpm"
    qemu-img create -q -f qcow2 "$R/bb5/target.qcow2" "${BB5_TARGET_GIB:-24}G"
    local more=()
    [[ " $BB6_FAULTS " != *" F14 "* ]] || { mkdir -p "$R/bb5/f14-tpm"; more=(--tpm "$R/bb5/f14-tpm"); }
    [[ -s $S/repo-password ]] || { head -c 24 /dev/urandom | base64 > "$S/repo-password"; chmod 600 "$S/repo-password"; }
    bb6_boot "$R/logs/faults-serial.log" --snapshot "${more[@]}" || { bad "faults: the source boots (no SSH)"; vm_down "$gkey"; return; }
    bb6_setup 1 || { bad "faults: the bundle, state and repository by hand ($(tail -2 "$R/logs/bb6-setup.err" | tr '\n' ' '))"; vm_down "$gkey"; return; }
    ok "faults: bundle (rustic-bko the test wrapper), state, install ID $ID, target UUID $TUUID"
    local f
    for f in $BB6_FAULTS; do
        case $f in
            F2) bb6_f2 ;;
            F3) bb6_f3 ;;
            F4) bb6_f4 ;;
            F8) bb6_f8 ;;
            F10) bb6_f10 ;;
            F14) bb6_f14 ;;
            F18) bb6_f18 ;;
            *) bad "faults: no fault $f" ;;
        esac
    done
    vm_down "$gkey"
    rm -rf "$R/bb5/target.qcow2" "$R/bb5/f14-tpm"
}
