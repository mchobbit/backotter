# BB5's QEMU proof (docs/design/bko-backup.md, build step BB5), sourced by
# a copy of ht1.sh patched by bb5-patch.sh (BB5_LIVE=this file).  Phases:
#
#   live    the source (ht1.sh's overlay, after its source phase) booted
#           again with a blank target disk; bko-backup-proof backs it up
#           live with rustic-bko into the target, its result recorded; the
#           repository copied into the share as the backup phase leaves
#           it, the layout taken from the snapshot (bko-holt
#           snapshot-layout), and the rebuild told the snapshot's ID.  Then
#           the source powered off, mounted read-only as the backup phase
#           mounts it, recorded by fsmeta.py, and every path whose ctime is
#           after the backup began (T0, the guest's clock) listed: what the
#           running system changed after the backup took it.
#   faults  BB5_FAULTS (F7 F15 F16 SW) on the source, booted under --snapshot
#           (nothing it writes is kept): each a planted fault, the proof
#           run without a repository (and F16's canmount=on case with
#           one), its exit, code and text held to the spec's.
#
# bb5_churn (called by the patched verify after the restored record): the
# source's record with those changed paths taken from the restored one,
# and every atime at or after T0 too (a read after the backup began), so
# judge.py fs judges only what the backup could have kept.  The original
# record stays in R/bb5/src-meta-orig.json.zst; the paths are listed in
# logs/bb5-churn.txt.

BB5_BIN=${BB5_BIN:?BB5_BIN: a directory with bko-backup-proof and rustic-bko}
BB5_HERE=$(dirname "$(realpath "${BASH_SOURCE[0]}")")
TG=/mnt/bko-target
TOOLS=$TG/tools

bb5_only() { local i o=""; for ((i = 0; i < n; i++)); do o+=" --only-disk $(sdisk "$i")"; done; echo "$o"; }
bb5_tdev() { echo "vd${letters[n]}"; }   # the target: the disk after the source's

# Boot the source with the target disk (and ARGS: --snapshot, more disks).
bb5_boot() {  # LOG ARGS...
    local log=$1; shift
    gvars source; local svfw=("${VFW[@]}")
    CONSOLE_KEY=$ckey vm_up "${src[0]}" "$log" "${fw[@]}" "${svfw[@]}" "${extra_src[@]}" --disk "$R/bb5/target.qcow2" "$@"
    vm_wait "$gkey"
}

# The target made and mounted in the guest, the tools on it; prints its UUID.
bb5_target() {
    local d; d=/dev/$(bb5_tdev)
    sshk "$gkey" "set -e; [ -b $d ]; if blkid $d >/dev/null 2>&1; then echo '$d is not blank' >&2; exit 1; fi
        if command -v mkfs.ext4 >/dev/null; then mkfs.ext4 -q -F -L bkotarget $d; else mkfs.xfs -q -f -L bkotarget $d; fi
        mkdir -p $TG && mount $d $TG && mkdir -m 700 $TOOLS $TG/out && blkid -s UUID -o value $d" > "$R/bb5/target-uuid" 2> "$R/logs/bb5-target.err" || return 1
    gput "$gkey" "$BB5_BIN/bko-backup-proof" "$TOOLS/bko-backup-proof" &&
        gput "$gkey" "$BB5_BIN/rustic-bko" "$TOOLS/rustic-bko" &&
        gput "$gkey" "$S/bko-holt" "$TOOLS/bko-holt" &&
        gput "$gkey" "$S/repo-password" "$TOOLS/pw" &&
        sshk "$gkey" "chmod 755 $TOOLS/bko-backup-proof $TOOLS/rustic-bko $TOOLS/bko-holt; chmod 600 $TOOLS/pw" || return 1
    cat "$R/bb5/target-uuid"
}

# What a run must leave behind: nothing mounted, no snapshot, no dm or loop device of its own.
LEFT='echo "mountinfo-bko $(grep -c -e /run/bko-backup -e bko-holt- /proc/self/mountinfo)"
echo "run-bko-backup $(ls -A /run/bko-backup 2>/dev/null | tr "\n" " ")"
command -v zfs >/dev/null && echo "zfs-snaps $(zfs list -H -t snapshot -o name 2>/dev/null | grep -cE "@bko-backup-[0-9]{8}-[0-9]{6}")"
command -v lvs >/dev/null && echo "lv-snaps $(lvs --noheadings -o lv_name 2>/dev/null | grep -c bko-backup)"
command -v btrfs >/dev/null && echo "btrfs-snapdir $(ls -A /.bko-backup-snap 2>/dev/null | wc -l)"
command -v dmsetup >/dev/null && echo "dm-bko $(dmsetup ls 2>/dev/null | grep -c bko)"
echo "loop-bko $(losetup -a 2>/dev/null | grep -c -e bko -e /run/bko-holt)"'
bb5_left_ok() {  # FILE: every count 0, the dir listing empty
    awk '$1 == "run-bko-backup" { if (NF > 1) bad = 1; next } NF == 2 && $2 != 0 { bad = 1 } END { exit bad }' "$1"
}

# One proof run in the guest: NAME, then its own arguments; its exit
# status returned, its result in R/bb5/NAME.json, its stderr in logs.
bb5_proof() {
    local name=$1; shift
    TMO=${BB5_TMO:-5400} sshk "$gkey" "rm -rf $TG/out/$name; mkdir -p $TG/out/$name; $TOOLS/bko-backup-proof$(bb5_only) --target-uuid $(cat "$R/bb5/target-uuid") --holt $TOOLS/bko-holt --out $TG/out/$name $*" \
        > "$R/logs/bb5-$name.out" 2> "$R/logs/bb5-$name.err"
    local rc=$?
    sshk "$gkey" "cat $TG/out/$name/result.json" > "$R/bb5/$name.json" 2>/dev/null || rm -f "$R/bb5/$name.json"
    sshk "$gkey" "cat $TG/out/$name/layout.json" > "$R/bb5/$name-layout.json" 2>/dev/null || rm -f "$R/bb5/$name-layout.json"
    sshk "$gkey" "$LEFT" > "$R/logs/bb5-$name-left.txt" 2>&1
    return $rc
}
bb5_field() { python3 -I -c 'import json, sys
d = json.load(open(sys.argv[1])); v = d.get(sys.argv[2])
print("\n".join(v) if isinstance(v, list) and all(isinstance(x, str) for x in v) else (json.dumps(v) if isinstance(v, (list, dict)) else v))' "$R/bb5/$1.json" "$2" 2>/dev/null; }
bb5_entries() { python3 -I -c 'import json, sys
for e in json.load(open(sys.argv[1]))["entries"]: print(e["path"], e["fstype"], e["how"], e["source"])' "$R/bb5/$1.json" 2>/dev/null; }

phase_live() {
    say "== live (BB5): bko-backup-proof backs up the running source"
    mkdir -p "$R/bb5"; rm -f "$R/bb5/snapshot" "$R/bb5/t0" "$R/bb5/churn.txt" "$R/bb5/src-meta-orig.json.zst"
    rm -f "$R/bb5/target.qcow2"; qemu-img create -q -f qcow2 "$R/bb5/target.qcow2" "${BB5_TARGET_GIB:-24}G"
    rm -rf "$S/repo"; head -c 24 /dev/urandom | base64 > "$S/repo-password"
    bb5_boot "$R/logs/live-serial.log" || { bad "live: the source boots with the target disk (no SSH)"; vm_down "$gkey"; return; }
    local u; u=$(bb5_target) || { bad "live: the target disk made and mounted, the tools on it ($(tail -1 "$R/logs/bb5-target.err"))"; vm_down "$gkey"; return; }
    ok "live: source up, target $(bb5_tdev) UUID $u, rustic-bko $("$BB5_BIN/rustic-bko" --version | head -1)"
    # T0: the guest's clock just before the proof starts.
    sshk "$gkey" 'date +%s' > "$R/bb5/t0"
    bb5_proof live --rustic "$TOOLS/rustic-bko" --repo "$TG/repo" --password-file "$TOOLS/pw" --init
    local rc=$?
    local code snap; code=$(bb5_field live code) snap=$(bb5_field live snapshot)
    say "live: proof exit $rc, code ${code:-none}, snapshot ${snap:-none} ($(grep -c . "$R/logs/bb5-live.err") lines on stderr: logs/bb5-live.err)"
    bb5_entries live | sed 's/^/  entry /' | tee -a "$R/report.txt"
    bb5_field live said | grep . | sed 's/^/  said: /' | tee -a "$R/report.txt"
    bb5_field live staged | grep . | sed 's/^/  staged: /' | tee -a "$R/report.txt"
    if [[ $rc == 0 && $code == ok && -n $snap && $snap != None ]]; then
        ok "live: the proof backed the source up (snapshot $snap)"
    else
        bad "live: the proof: exit $rc, code $code: $(bb5_field live text | head -3 | tr '\n' ' ')$(grep -v '^proof: ' "$R/logs/bb5-live.err" | tail -2 | tr '\n' ' ')"
        vm_down "$gkey"; return
    fi
    if [[ -n $(bb5_entries live | awk '$3 != "live"') ]]; then
        say "note: live: not every entry live: $(bb5_entries live | awk '$3 != "live" {print $1 "=" $3}' | tr '\n' ' ')"
    else
        ok "live: every entry of the tree read live ($(bb5_entries live | wc -l))"
    fi
    if bb5_left_ok "$R/logs/bb5-live-left.txt"; then ok "live: nothing left mounted or snapshotted ($(tr '\n' ' ' < "$R/logs/bb5-live-left.txt"))"
    else bad "live: left behind: $(tr '\n' ' ' < "$R/logs/bb5-live-left.txt")"; fi
    echo "$snap" > "$R/bb5/snapshot"
    # The repository into the share, as the backup phase leaves it.
    # (Not every guest has tar: Rocky's minimal install hasn't. scp -r.)
    if timeout 3600 scp -q -r -i "$gkey" -P "$PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null "root@127.0.0.1:$TG/repo" "$S/" && [[ -f $S/repo/config ]]; then ok "live: repository copied to the share ($(du -sh "$S/repo" | cut -f1))"
    else bad "live: copy the repository out of the guest"; vm_down "$gkey"; return; fi
    sshk "$gkey" "sync; umount $TG" >/dev/null 2>&1
    vm_down "$gkey"
    [[ -z $(ht_qemus "$R") ]] || { bad "live: the source didn't power off"; return; }
    rm -f "$R/bb5/target.qcow2"
    # The layout the restore plans from: the snapshot's own.
    rm -rf "$R/bb5/sl"; mkdir -m 700 "$R/bb5/sl"
    if "$S/bko-holt" snapshot-layout "$R/bb5/sl/layout.json" --repo "$S/repo" --password-file "$S/repo-password" --archiver "$BB5_BIN/rustic-bko" --snapshot "$snap" > "$R/logs/bb5-snapshot-layout.log" 2>&1; then
        cp "$R/bb5/sl/layout.json" "$S/layout.json"
        ok "live: the restore's layout is the snapshot's own (bko-holt snapshot-layout)"
        python3 -I -c 'import json, sys
a = json.load(open(sys.argv[1])); b = json.load(open(sys.argv[2]))
print("snapshot_root" in b, sorted(k for k in b if k not in a), sorted(k for k in a if k not in b))' "$R/dumps/src.json" "$S/layout.json" > "$R/logs/bb5-layout-keys.txt" 2>&1
        say "  layout vs the source phase's dump (snapshot_root, keys only in it, keys only in the dump): $(cat "$R/logs/bb5-layout-keys.txt")"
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
    ok "live: the source recorded offline after the backup; $(grep -c . "$R/bb5/churn.txt") paths changed since T0 ($t0)"
    cp "$BB5_BIN/rustic-bko" "$S/rustic-bko"; [[ $GARCH != amd64 ]] || cp "$BIN"/*.deb "$S/"
    [[ -n $gpass ]] && printf '%s' "$(cat "$gpass")" > "$S/passphrase"
    chmod -R a+rX "$S"
}

bb5_churn() {
    [[ -s $R/bb5/t0 && -f $R/bb5/src-meta-orig.json.zst ]] || return 0
    "$BB5_BIN/rustic-bko" -r "$S/repo" --password-file "$S/repo-password" --no-progress --no-cache ls "$(cat "$R/bb5/snapshot")" > "$R/bb5/snap-ls.txt" 2> "$R/logs/bb5-snap-ls.err"
    if python3 -I "$BB5_HERE/bb5-churn.py" "$T/compare" "$R/bb5/src-meta-orig.json.zst" "$(ht_meta dst)" "$R/bb5/churn.txt" "$(cat "$R/bb5/t0")" \
            "$(ht_meta_new src)" "$R/bb5/snap-ls.txt" > "$R/logs/bb5-churn.txt" 2>&1; then
        say "note: live: the source's record takes the restored entry for what changed after the backup began: $(head -1 "$R/logs/bb5-churn.txt") (logs/bb5-churn.txt)"
    else
        bad "live: the churn patch of the source's record: $(tail -1 "$R/logs/bb5-churn.txt")"
        cp "$R/bb5/src-meta-orig.json.zst" "$(ht_meta_new src)"
    fi
}

# --- planted faults (F7, F15, F16): the source under --snapshot ---------
bb5_want() {  # NAME RC WANT_RC WANT_CODE GREP: one PASS or FAIL line
    local name=$1 rc=$2 wrc=$3 wcode=$4 pat=$5 code text
    code=$(bb5_field "$name" code) text=$(bb5_field "$name" text)
    local why=""
    [[ $rc == "$wrc" ]] || why+="exit $rc, want $wrc; "
    [[ $code == "$wcode" ]] || why+="code ${code:-none}, want $wcode; "
    local all; all="$text"$'\n'"$(bb5_field "$name" said)"
    if [[ -n $pat ]] && ! grep -qE -- "$pat" <<<"$all"; then why+="nothing names /$pat/; "; fi
    bb5_left_ok "$R/logs/bb5-$name-left.txt" || why+="left behind: $(tr '\n' ' ' < "$R/logs/bb5-$name-left.txt"); "
    if [[ -z $why ]]; then ok "fault $name: exit $rc, $code: $(echo "$text" | head -2 | tr '\n' ' ')"
    else bad "fault $name: ${why}text: $(echo "$text" | head -2 | tr '\n' ' ')$(grep -v '^proof: ' "$R/logs/bb5-$name.err" | tail -1)"; fi
    [[ -z $why ]]
}

bb5_f7() {  # an ext4 on a recorded disk that nothing mounts (an LV in the free space of the group)
    local vg; vg=$(sshk "$gkey" "vgs --noheadings -o vg_name,vg_free --units b --nosuffix 2>/dev/null | awk '\$2 > 134217728 {print \$1; exit}'")
    [[ -n $vg ]] || { bad "fault F7: no volume group with 128 MiB free on this guest"; return; }
    sshk "$gkey" "lvcreate -q -y -L 64M -n bb5f7 $vg && mkfs.ext4 -q -F /dev/$vg/bb5f7 && blkid -s UUID -o value /dev/$vg/bb5f7" > "$R/bb5/f7-uuid" 2> "$R/logs/bb5-f7-setup.err" ||
        { bad "fault F7: setup: $(tail -1 "$R/logs/bb5-f7-setup.err")"; return; }
    bb5_proof F7; bb5_want F7 $? 3 uncovered "bb5f7|$(cat "$R/bb5/f7-uuid")"
    sshk "$gkey" "lvremove -q -y $vg/bb5f7" >/dev/null 2>&1
}

bb5_f15() {  # a second disk mounted at /srv, not recorded; then left out by setup
    local d; d=/dev/vd${letters[n+1]}
    sshk "$gkey" "set -e; [ -b $d ]; mkfs.ext4 -q -F $d; mkdir -p /srv; mount $d /srv; echo bb5 > /srv/bb5-f15; blkid -s UUID -o value $d" > "$R/bb5/f15-uuid" 2> "$R/logs/bb5-f15-setup.err" ||
        { bad "fault F15: setup: $(tail -1 "$R/logs/bb5-f15-setup.err")"; return; }
    local u; u=$(cat "$R/bb5/f15-uuid")
    bb5_proof F15; bb5_want F15 $? 3 other_disk "/srv|$u|vd${letters[n+1]}"
    bb5_proof F15-left-out --left-out-uuid "$u"; bb5_want F15-left-out $? 0 ok "/srv|$u"
    if [[ -n $(bb5_entries F15-left-out | awk '$1 == "/srv"') ]]; then bad "fault F15-left-out: /srv is in the tree"; else ok "fault F15-left-out: /srv not in the tree"; fi
    sshk "$gkey" "umount /srv" >/dev/null 2>&1
}

bb5_f16() {  # ZFS: a dataset whose key isn't loaded; a canmount=noauto one nothing mounts; a canmount=on one nothing mounts
    local pool; pool=$(sshk "$gkey" "zfs list -H -o name,mountpoint 2>/dev/null | awk '\$2 == \"/\" {split(\$1, a, \"/\"); print a[1]; exit}'")
    [[ -n $pool ]] || { bad "fault F16: no pool holds /"; return; }
    sshk "$gkey" "set -e; printf 'bb5-f16-passphrase\n' > /run/bb5-f16-key
        zfs create -o encryption=on -o keyformat=passphrase -o keylocation=file:///run/bb5-f16-key -o mountpoint=/bb5enc $pool/bb5enc
        echo secret > /bb5enc/f; zfs unmount $pool/bb5enc; zfs unload-key $pool/bb5enc" 2> "$R/logs/bb5-f16a-setup.err" ||
        { bad "fault F16-key: setup: $(tail -1 "$R/logs/bb5-f16a-setup.err")"; return; }
    bb5_proof F16-key; bb5_want F16-key $? 3 zfs_key "$pool/bb5enc"
    sshk "$gkey" "zfs destroy -r $pool/bb5enc" >/dev/null 2>&1
    sshk "$gkey" "set -e; zfs create -o canmount=noauto -o mountpoint=/bb5noauto $pool/bb5noauto" 2> "$R/logs/bb5-f16b-setup.err" ||
        { bad "fault F16-noauto: setup: $(tail -1 "$R/logs/bb5-f16b-setup.err")"; return; }
    bb5_proof F16-noauto
    local rc=$?
    say "note: F16-noauto: the spec's 'read from its snapshot, restored whole' cannot pass as worded; BB5 refuses it (spec's BB5 note, decision 1): held to exit 3 zfs_unmounted"
    bb5_want F16-noauto $rc 3 zfs_unmounted "$pool/bb5noauto"
    sshk "$gkey" "zfs destroy -r $pool/bb5noauto" >/dev/null 2>&1
    sshk "$gkey" "set -e; zfs create -o mountpoint=/bb5on $pool/bb5on; echo bb5-f16-on > /bb5on/f; zfs unmount $pool/bb5on" 2> "$R/logs/bb5-f16c-setup.err" ||
        { bad "fault F16-on: setup: $(tail -1 "$R/logs/bb5-f16c-setup.err")"; return; }
    bb5_proof F16-on --rustic "$TOOLS/rustic-bko" --repo "$TG/repo-f16" --password-file "$TOOLS/pw" --init
    rc=$?
    bb5_want F16-on $rc 0 ok "$pool/bb5on"
    local snap; snap=$(bb5_field F16-on snapshot)
    if [[ -n $snap && $snap != None ]] && TMO=1200 sshk "$gkey" "RUSTIC_PASSWORD_FILE=$TOOLS/pw $TOOLS/rustic-bko -r $TG/repo-f16 --no-progress dump $snap:/bb5on/f" > "$R/logs/bb5-F16-on-dump.txt" 2>&1 &&
            grep -qx bb5-f16-on "$R/logs/bb5-F16-on-dump.txt"; then
        ok "fault F16-on: the snapshot holds /bb5on/f as written"
    else
        bad "fault F16-on: /bb5on/f not in the snapshot as written ($(tail -1 "$R/logs/bb5-F16-on-dump.txt"))"
    fi
    if [[ -n $(bb5_entries F16-on | awk '$1 == "/bb5on"') ]]; then ok "fault F16-on: /bb5on in the tree ($(bb5_entries F16-on | awk '$1 == "/bb5on" {print $3}'))"
    else bad "fault F16-on: /bb5on not in the tree"; fi
    if sshk "$gkey" "zfs mount $pool/bb5on && cat /bb5on/f" > "$R/logs/bb5-F16-on-after.txt" 2>&1; then ok "fault F16-on: the system mounts the dataset after the run"
    else bad "fault F16-on: zfs mount after the run: $(tail -1 "$R/logs/bb5-F16-on-after.txt")"; fi
    sshk "$gkey" "rm -rf $TG/repo-f16" >/dev/null 2>&1
}

bb5_sw() {  # leftovers of a killed run (sweep.rs): each of this guest's kinds planted, swept by the next run; a look-alike kept
    local st=20260101-000000 kinds="" plant
    plant='set -e; st='$st'; k=""
if command -v zfs >/dev/null && [ "$(findmnt -no FSTYPE /)" = zfs ]; then
    ds=$(findmnt -no SOURCE /); zfs snapshot "$ds@bko-backup-$st"; zfs snapshot "$ds@bko-backup-keepme"; k="$k zfs:$ds"
fi
if [ "$(findmnt -no FSTYPE /)" = btrfs ]; then
    dev=$(findmnt -no SOURCE / | sed "s/\[.*//"); id=$(btrfs inspect-internal rootid /); mkdir -p /run/bb5-top; mount -o subvolid=5 "$dev" /run/bb5-top
    sv=$(btrfs subvolume show / | sed -n "1{s/^[[:space:]]*//;p}"); [ "$sv" = / ] && sv=.
    mkdir -m 700 -p /run/bb5-top/.bko-backup-snap/$st; btrfs -q subvolume snapshot -r "/run/bb5-top/$sv" "/run/bb5-top/.bko-backup-snap/$st/$id"
    umount /run/bb5-top; k="$k btrfs:$id"
fi
if command -v lvs >/dev/null; then
    lv=$(lvs --noheadings -o vg_name,lv_name,lv_attr,vg_free --units b --nosuffix 2>/dev/null | awk "\$3 ~ /^-wi-ao/ && \$4 > 134217728 {print \$1 \"/\" \$2; exit}")
    [ -z "$lv" ] || { lvcreate -q -y -s -L 64M -n bko-backup-$st --addtag bko-backup "$lv" >/dev/null; k="$k lvm:${lv%/*}"; }
fi
echo "$k"'
    kinds=$(sshk "$gkey" "$plant" 2> "$R/logs/bb5-sw-setup.err") || { bad "fault SW: setup: $(tail -1 "$R/logs/bb5-sw-setup.err")"; return; }
    [[ -n ${kinds// } ]] || { say "note: fault SW: no ZFS, btrfs or LVM with room on this guest: nothing to plant"; return; }
    bb5_proof SW
    local rc=$? k gone=1
    bb5_want SW $rc 0 ok "" || gone=0
    grep -E '^proof: swept: ' "$R/logs/bb5-SW.err" | sed 's/^/  /' | tee -a "$R/report.txt"
    for k in $kinds; do
        case $k in
            zfs:*) sshk "$gkey" "zfs list -H -t snapshot -o name ${k#zfs:}" > "$R/logs/bb5-sw-zfs.txt" 2>&1
                   if grep -q "@bko-backup-$st" "$R/logs/bb5-sw-zfs.txt"; then bad "fault SW: ${k#zfs:}@bko-backup-$st not swept"; gone=0
                   elif ! grep -q '@bko-backup-keepme' "$R/logs/bb5-sw-zfs.txt"; then bad "fault SW: ${k#zfs:}@bko-backup-keepme (not a stamp) swept too"; gone=0
                   else ok "fault SW: ZFS snapshot ${k#zfs:}@bko-backup-$st swept, @bko-backup-keepme kept"; fi
                   sshk "$gkey" "zfs destroy ${k#zfs:}@bko-backup-keepme" >/dev/null 2>&1 ;;
            btrfs:*) sshk "$gkey" "btrfs subvolume list -a / | grep -c bko-backup-snap; dev=\$(findmnt -no SOURCE / | sed 's/\[.*//'); mount -o subvolid=5,ro \$dev /run/bb5-top && { ls -A /run/bb5-top/.bko-backup-snap 2>&1 | head -3; umount /run/bb5-top; }" > "$R/logs/bb5-sw-btrfs.txt" 2>&1
                   if [[ $(head -1 "$R/logs/bb5-sw-btrfs.txt") == 0 ]] && grep -q 'No such file' "$R/logs/bb5-sw-btrfs.txt"; then ok "fault SW: btrfs snapshot .bko-backup-snap/$st/${k#btrfs:} and its folders swept"
                   else bad "fault SW: btrfs leftovers: $(tr '
' ' ' < "$R/logs/bb5-sw-btrfs.txt")"; gone=0; fi ;;
            lvm:*) sshk "$gkey" "lvs --noheadings -o lv_name ${k#lvm:}" > "$R/logs/bb5-sw-lvm.txt" 2>&1
                   if grep -q "bko-backup-$st" "$R/logs/bb5-sw-lvm.txt"; then bad "fault SW: LV ${k#lvm:}/bko-backup-$st not swept"; gone=0
                   else ok "fault SW: LVM snapshot ${k#lvm:}/bko-backup-$st swept"; fi ;;
        esac
    done
    return 0
}

phase_faults() {
    say "== faults (BB5): ${BB5_FAULTS:-none}"
    [[ -n ${BB5_FAULTS:-} ]] || return 0
    mkdir -p "$R/bb5"
    rm -f "$R/bb5/target.qcow2" "$R/bb5/f15.qcow2"
    qemu-img create -q -f qcow2 "$R/bb5/target.qcow2" "${BB5_TARGET_GIB:-24}G"
    local more=()
    [[ " $BB5_FAULTS " != *" F15 "* ]] || { qemu-img create -q -f qcow2 "$R/bb5/f15.qcow2" 1G; more=(--disk "$R/bb5/f15.qcow2"); }
    [[ -s $S/repo-password ]] || head -c 24 /dev/urandom | base64 > "$S/repo-password"
    bb5_boot "$R/logs/faults-serial.log" --snapshot "${more[@]}" || { bad "faults: the source boots (no SSH)"; vm_down "$gkey"; return; }
    bb5_target > /dev/null || { bad "faults: the target disk ($(tail -1 "$R/logs/bb5-target.err"))"; vm_down "$gkey"; return; }
    local f
    for f in $BB5_FAULTS; do
        case $f in
            F7) bb5_f7 ;;
            F15) bb5_f15 ;;
            F16) bb5_f16 ;;
            SW) bb5_sw ;;
            *) bad "faults: no fault $f" ;;
        esac
    done
    vm_down "$gkey"
    rm -f "$R/bb5/target.qcow2" "$R/bb5/f15.qcow2"
}
