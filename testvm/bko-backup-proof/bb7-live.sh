# BB7's QEMU proof (docs/design/bko-backup.md, build step BB7), sourced by
# a copy of ht1.sh patched by bb5-patch.sh (BB5_LIVE=this file).  It takes
# bb6-live.sh's helpers and replaces its two phases:
#
#   live    the source (ht1.sh's overlay, after its source phase) booted
#           again with a blank target disk, formatted (a drive bought for
#           it); the release bundle (bko-backup, holt-bin's bko-holt,
#           rustic-bko, SHA256SUMS naming linux-amd64/NAME) in a
#           folder of root's; `bko-backup setup --answers FILE`; the timer
#           checked live; `status`; `run --json` (the target unmounted);
#           setup again (nothing changed); a run by the timer's service
#           (systemctl start, incremental); `status`.  The recovery words
#           open the repository through `bko-holt recovery-words`.  F11
#           samples every process's cmdline and environ during both setups
#           and both runs, and greps the logs and the journal after.  The
#           repository copied into the share; the rebuild restores the
#           service run's snapshot from its own layout; verify judges.
#   faults  on the source under --snapshot (nothing kept), the bundle's
#           rustic-bko the test wrapper bb7-wrap.sh: setup, a run; another
#           install ID (setup exit 3, twice: the machine's folder named
#           for another, and a reinstalled machine's root-<uuid>); on a
#           LUKS2 guest the kept header swapped between the dump and
#           rustic-bko's read (FH: the run fails, header_mismatch), then a
#           token-only LUKS2 volume (setup exit 3, nothing written).

BB7_HERE=$(dirname "$(realpath "${BASH_SOURCE[0]}")")
. "$BB7_HERE/bb6-live.sh"
TG=/mnt/bb7-target
BUN=/root/bb7-bundle

MANI='for p in /var/lib/backotter /usr/local/lib/backotter /usr/local/sbin/bko-backup /etc/systemd/system/bko-backup.service /etc/systemd/system/bko-backup.timer /etc/systemd/system/timers.target.wants/bko-backup.timer /etc/cron.d/bko-backup; do
    [ -e "$p" ] || [ -L "$p" ] || continue
    find "$p" -printf "%p %y %m %U:%G %s %l\n"
done | sort
find /var/lib/backotter /usr/local/lib/backotter /etc/systemd/system/bko-backup.service /etc/systemd/system/bko-backup.timer /etc/cron.d/bko-backup -type f 2>/dev/null | sort | xargs -r sha256sum
echo "timer-enabled $(systemctl is-enabled bko-backup.timer 2>&1)"
echo "timer-active $(systemctl is-active bko-backup.timer 2>&1)"'
INODES='stat -c "%i %n" /usr/local/lib/backotter /usr/local/lib/backotter/* 2>/dev/null'

# The bundle in BUN (SHA256SUMS naming linux-amd64/NAME), rustic-bko
# also at REAL (for RX), the password in /root/bb7-pw.  WRAP=1: the
# bundle's rustic-bko is bb7-wrap.sh.
bb7_bundle() {  # WRAP
    local wrap=$1
    sshk "$gkey" "rm -rf /run/bb7-in; mkdir -m 700 /run/bb7-in" || return 1
    gput "$gkey" "$BB6_BIN/bko-backup" /run/bb7-in/bko-backup && gput "$gkey" "$BB6_BIN/bko-holt" /run/bb7-in/bko-holt &&
        gput "$gkey" "$BB6_BIN/rustic-bko" /run/bb7-in/rustic-bko && gput "$gkey" "$BB7_HERE/bb7-wrap.sh" /run/bb7-in/wrap.sh &&
        gput "$gkey" "$S/repo-password" /run/bb7-in/pw || return 1
    sshk "$gkey" "set -e; wrap=$wrap; B=$BUN
        rm -rf \$B; install -d -m 700 -o root -g root \$B \$B/linux-amd64
        install -m 755 -o root -g root /run/bb7-in/bko-backup /run/bb7-in/bko-holt \$B/linux-amd64/
        install -d -m 755 -o root -g root /usr/local/lib/bb6
        install -m 755 -o root -g root /run/bb7-in/rustic-bko $REAL
        if [ \$wrap = 1 ]; then install -m 755 -o root -g root /run/bb7-in/wrap.sh \$B/linux-amd64/rustic-bko; else install -m 755 -o root -g root /run/bb7-in/rustic-bko \$B/linux-amd64/rustic-bko; fi
        (cd \$B && sha256sum linux-amd64/bko-backup linux-amd64/bko-holt linux-amd64/rustic-bko > SHA256SUMS && chmod 644 SHA256SUMS)
        install -m 600 -o root -g root /run/bb7-in/pw /root/bb7-pw
        : > /run/bb6-empty.toml
        rm -rf /run/bb7-in" 2> "$R/logs/bb7-bundle.err"
}

# The blank target disk formatted, left unmounted; TUUID.
bb7_target() {
    local d; d=/dev/$(bb5_tdev)
    TUUID=$(sshk "$gkey" "set -e; d=$d
        mkdir -p $TG; [ -b \$d ]; if blkid \$d >/dev/null 2>&1; then echo \"\$d is not blank\" >&2; exit 1; fi
        if command -v mkfs.ext4 >/dev/null; then mkfs.ext4 -q -F -L bkotarget \$d; else mkfs.xfs -q -f -L bkotarget \$d; fi
        udevadm settle 2>/dev/null || sleep 2
        blkid -s UUID -o value \$d" 2> "$R/logs/bb7-target.err")
    [[ -n $TUUID ]]
}

# The answers file NAME in the guest (/root/bb7-answers-NAME.json): the
# target, the password file, a keyboard, a hint, then EXTRA (", key: value"...).
bb7_answers() {  # NAME EXTRA
    local f=$R/bb5/answers-$1.json
    printf '{"format": "bko-backup-answers", "schema": 1,\n "target": {"kind": "local", "uuid": "%s"},\n "password_file": "/root/bb7-pw", "keyboard": {"layout": "us"},\n "password_hint": "the blue notebook"%s}\n' "$TUUID" "$2" > "$f"
    scpk "$gkey" "$f" "root@127.0.0.1:/root/bb7-answers-$1.json"
}

# setup in the guest from the bundle's folder: NAME, then setup's own
# arguments; its exit status returned, stdout and stderr in logs.
bb7_setup() {  # NAME ARGS...
    local name=$1; shift
    TMO=${BB7_TMO:-3600} sshk "$gkey" "$BUN/linux-amd64/bko-backup setup --answers /root/bb7-answers-$name.json $*" > "$R/logs/bb7-setup-$name.out" 2> "$R/logs/bb7-setup-$name.err"
    local rc=$?
    sleep 1
    sshk "$gkey" "$LEFT" > "$R/logs/bb6-setup-$name-left.txt" 2>&1
    say "  setup $name: exit $rc: $(grep -v '^ *$' "$R/logs/bb7-setup-$name.err" "$R/logs/bb7-setup-$name.out" | cut -d: -f2- | tail -2 | tr '\n' ' ' | cut -c1-400)"
    return $rc
}
bb7_said() { cat "$R/logs/bb7-setup-$1.out" "$R/logs/bb7-setup-$1.err" 2>/dev/null; }

bb7_f11_start() {
    BB7_F11=py
    sshk "$gkey" "command -v python3 >/dev/null" || BB7_F11=sh
    if [[ $BB7_F11 == py ]]; then
        gput "$gkey" "$BB7_HERE/bb7-f11.py" /run/bb7-f11.py &&
            sshk "$gkey" "chmod 600 /run/bb6-secrets; rm -f /run/bb7-f11-stop; setsid -f python3 -I /run/bb7-f11.py > /run/bb7-f11.txt 2>&1 < /dev/null"
    else
        gput "$gkey" "$BB6_HERE/bb6-f11.sh" /run/bb6-f11.sh &&
            sshk "$gkey" "chmod 600 /run/bb6-secrets; rm -f /run/bb6-f11-stop; setsid -f sh /run/bb6-f11.sh > /run/bb6-f11.txt 2>&1 < /dev/null"
    fi
}
bb7_f11_stop() {  # OUT
    if [[ $BB7_F11 == py ]]; then
        sshk "$gkey" 'touch /run/bb7-f11-stop; for i in $(seq 60); do grep -q "^samples" /run/bb7-f11.txt 2>/dev/null && break; sleep 1; done; cat /run/bb7-f11.txt' > "$1" 2>&1
    else
        sshk "$gkey" 'touch /run/bb6-f11-stop; sleep 2; cat /run/bb6-f11.txt' > "$1" 2>&1
    fi
}

phase_live() {
    say "== live (BB7): bko-backup setup --answers, status, run, setup again, the timer's service, recovery words"
    mkdir -p "$R/bb5"; rm -f "$R/bb5/snapshot" "$R/bb5/t0" "$R/bb5/churn.txt" "$R/bb5/src-meta-orig.json.zst"
    rm -f "$R/bb5/target.qcow2"; qemu-img create -q -f qcow2 "$R/bb5/target.qcow2" "${BB5_TARGET_GIB:-24}G"
    rm -rf "$S/repo"; head -c 24 /dev/urandom | base64 > "$S/repo-password"; chmod 600 "$S/repo-password"
    bb6_boot "$R/logs/live-serial.log" || { bad "live: the source boots with the target disk (no SSH)"; vm_down "$gkey"; return; }
    bb7_bundle 0 || { bad "live: the bundle into the guest ($(tail -2 "$R/logs/bb7-bundle.err" | tr '\n' ' '))"; vm_down "$gkey"; return; }
    bb7_target || { bad "live: the target formatted ($(tail -2 "$R/logs/bb7-target.err" | tr '\n' ' '))"; vm_down "$gkey"; return; }
    ok "live: bundle in $BUN (bko-backup $(cat "$BB6_BIN/backup-commit" | cut -c1-12), bko-holt $(cut -c1-12 "$BB6_BIN/holt-commit"), $("$BB6_BIN/rustic-bko" --version | head -1)), target $(bb5_tdev) formatted, UUID $TUUID, unmounted"
    # F11: the secrets setup and the runs must never show.
    umask 077; { cat "$S/repo-password"; [[ -n $gpass ]] && { cat "$gpass"; echo; }; } | grep . > "$R/bb5/secrets"; umask 022
    scpk "$gkey" "$R/bb5/secrets" root@127.0.0.1:/run/bb6-secrets && bb7_f11_start || bad "F11: the sampler started"
    say "  F11: sampling every process's cmdline and environ ($BB7_F11 sampler) during both setups and both runs"
    # Setup 1.
    bb7_answers one ', "recovery_words_file": "/root/bb7-words"'
    sshk "$gkey" "$MANI" > "$R/logs/bb7-mani-0.txt" 2>&1
    bb7_setup one
    local rc=$?
    sed 's/^/  said: /' "$R/logs/bb7-setup-one.err" | grep -v '^  said: *$' | head -60 >> "$R/report.txt"
    if [[ $rc != 0 ]]; then
        bad "setup: exit $rc: $(bb7_said one | tail -3 | tr '\n' ' ')"
        bb7_f11_stop "$R/logs/bb7-f11-sampler.txt"; vm_down "$gkey"; return
    fi
    sshk "$gkey" "set -e; cat /var/lib/backotter/install-id; python3 -c 'import json; print(json.load(open(\"/var/lib/backotter/config.json\"))[\"repository_id\"])' 2>/dev/null || sed -n 's/.*\"repository_id\": *\"\([0-9a-f]*\)\".*/\1/p' /var/lib/backotter/config.json" > "$R/bb5/ids.txt" 2> "$R/logs/bb7-ids.err"
    ID=$(sed -n 1p "$R/bb5/ids.txt") RID=$(sed -n 2p "$R/bb5/ids.txt")
    sshk "$gkey" "M=$TG/backotter/machines/$ID
        echo \"state \$(ls -A /var/lib/backotter | tr '\n' ' ')\"
        echo \"state-modes \$(stat -c '%n:%a:%U' /var/lib/backotter /var/lib/backotter/* | tr '\n' ' ')\"
        echo \"words \$(wc -w < /root/bb7-words) mode \$(stat -c %a /root/bb7-words)\"
        echo \"bundle \$(ls /usr/local/lib/backotter | tr '\n' ' ')\"
        echo \"sums \$(cd /usr/local/lib/backotter && sha256sum -c --quiet SHA256SUMS && echo ok)\"
        echo \"same-as-source \$(cd /usr/local/lib/backotter && for f in bko-backup bko-holt rustic-bko; do cmp -s \$f $BUN/linux-amd64/\$f && printf '%s ' \$f; done)\"
        echo \"link \$(readlink /usr/local/sbin/bko-backup)\"
        echo \"lib-modes \$(stat -c '%n:%a:%U' /usr/local/lib /usr/local/lib/backotter /usr/local/sbin | tr '\n' ' ')\"
        echo \"timer-enabled \$(systemctl is-enabled bko-backup.timer 2>&1)\"
        echo \"timer-active \$(systemctl is-active bko-backup.timer 2>&1)\"
        echo \"timer-listed \$(systemctl list-timers --all --no-legend bko-backup.timer 2>&1 | grep -c bko-backup.timer)\"
        echo \"timer-next \$(systemctl show -p NextElapseUSecRealtime --value bko-backup.timer 2>&1)\"
        echo \"unit \$(systemctl cat bko-backup.service 2>/dev/null | grep -E '^(ExecStart|Type|Nice|IOSchedulingClass|SuccessExitStatus)=' | tr '\n' ' ')\"
        echo \"timer \$(systemctl cat bko-backup.timer 2>/dev/null | grep -E '^(OnCalendar|Persistent|RandomizedDelaySec|WantedBy)=' | tr '\n' ' ')\"
        echo \"cron \$(test -e /etc/cron.d/bko-backup && echo present || echo none)\"
        echo \"made \$(test -e /var/lib/backotter/setup-made && echo present || echo none)\"
        echo \"config \$(tr -d '\n' < /var/lib/backotter/config.json | tr -s ' ' | cut -c1-900)\"
        mkdir -p $TG; mount /dev/disk/by-uuid/$TUUID $TG
        echo \"store \$(ls -A $TG/backotter | tr '\n' ' ')\"
        echo \"machine \$(ls -A \$M | tr '\n' ' ') mode \$(stat -c %a \$M)\"
        echo \"keys \$(ls \$M/repo/keys | wc -l)\"
        echo \"snaps \$(ls \$M/repo/snapshots 2>/dev/null | wc -l)\"
        echo \"target-left \$(ls -A /run/bko-backup 2>/dev/null | tr '\n' ' ')\"
        umount $TG" > "$R/logs/bb7-after-setup.txt" 2>&1
    sed 's/^/  /' "$R/logs/bb7-after-setup.txt" >> "$R/report.txt"
    local sv; sv() { sed -n "s/^$1 //p" "$R/logs/bb7-after-setup.txt" | head -1; }
    if [[ -n $ID && ${#RID} == 64 && $(sv words) == "12 mode 600" && $(sv sums) == ok && $(sv same-as-source) == "bko-backup bko-holt rustic-bko " &&
          $(sv link) == /usr/local/lib/backotter/bko-backup && $(sv keys) == 2 && $(sv snaps) == 0 && $(sv made) == none && $(sv cron) == none ]]; then
        ok "setup: exit 0; install ID $ID, repository $RID (2 keys: the password and the recovery key), 12 recovery words in a 0600 file, the bundle installed (sums ok, the source's files), /usr/local/sbin/bko-backup a link to it, no setup-made, no cron file"
    else
        bad "setup: what it left isn't as a finished setup leaves it (logs/bb7-after-setup.txt): words '$(sv words)' sums '$(sv sums)' same '$(sv same-as-source)' link '$(sv link)' keys '$(sv keys)' snaps '$(sv snaps)' made '$(sv made)' cron '$(sv cron)'"
    fi
    if [[ $(sv timer-enabled) == enabled && $(sv timer-active) == active && $(sv timer-listed) == 1 && $(sv unit) == *"ExecStart=/usr/bin/env /usr/local/lib/backotter/bko-backup run"* && $(sv timer) == *"Persistent=true"* ]]; then
        ok "timer: bko-backup.timer enabled, active and listed (next $(sv timer-next)); $(sv unit); $(sv timer)"
    else
        bad "timer: enabled '$(sv timer-enabled)', active '$(sv timer-active)', listed '$(sv timer-listed)', unit '$(sv unit)', timer '$(sv timer)'"
    fi
    # The recovery words, for F11's after-checks (the sampler reads its secrets when stopped).
    sshk "$gkey" "tr -s ' \n\t' '   ' < /root/bb7-words | sed 's/^ //; s/ \$//'; echo; tr -s ' \n\t' '\n\n\n' < /root/bb7-words | grep . | tr '\n' '-' | sed 's/-\$//'; echo" >> "$R/bb5/secrets"
    scpk "$gkey" "$R/bb5/secrets" root@127.0.0.1:/run/bb6-secrets
    # status, before any run.
    sshk "$gkey" "/usr/local/sbin/bko-backup status" > "$R/logs/bb7-status-0.txt" 2>&1; local s0=$?
    sshk "$gkey" "/usr/local/sbin/bko-backup status --json" > "$R/bb5/status-0.json" 2> "$R/logs/bb7-status-0.err"; local s0j=$?
    if [[ $s0 == 0 && $s0j == 0 ]] && python3 -I -c 'import json, sys
d = json.load(open(sys.argv[1])); assert d["format"] == "bko-backup-status", d.get("format"); assert d["install_id"] == sys.argv[2]
b = d.get("repository") or {}; assert b.get("readable") and b.get("snapshots") == 0, b' "$R/bb5/status-0.json" "$ID" 2> "$R/logs/bb7-status-0.py"; then
        ok "status before any run: exit 0, bko-backup-status, the repository readable with 0 snapshots ($(grep -v '^ *$' "$R/logs/bb7-status-0.txt" | head -4 | tr '\n' ' ' | cut -c1-300))"
    else
        bad "status before any run: exit $s0 / --json $s0j: $(tail -1 "$R/logs/bb7-status-0.py") $(head -3 "$R/logs/bb7-status-0.txt" | tr '\n' ' ')"
    fi
    # Run 1: the target unmounted, the run mounts it in its namespace.
    bb6_run run1
    rc=$?
    local s1 s2
    s1=$(bb5_field run1 snapshot)
    bb6_left run1
    if [[ $rc == 0 && $(bb5_field run1 code) == checked && $(bb5_field run1 checked) == True && -n $s1 && $s1 != None ]]; then
        ok "run 1 (bko-backup run, after setup): checked, snapshot $s1"
    else
        bad "run 1: exit $rc, code $(bb5_field run1 code): $(bb5_field run1 text | head -3 | tr '\n' ' ')$(grep -v '^bko-backup: ' "$R/logs/bb6-run1.err" | tail -2 | tr '\n' ' ')"
        grep '^bko-backup: ' "$R/logs/bb6-run1.err" | tail -15 | sed 's/^/  /' >> "$R/report.txt"
        bb7_f11_stop "$R/logs/bb7-f11-sampler.txt"; vm_down "$gkey"; return
    fi
    # Setup again, the same answers but no new recovery key: nothing changes.
    sshk "$gkey" "$MANI" > "$R/logs/bb7-mani-1.txt" 2>&1; sshk "$gkey" "$INODES" > "$R/logs/bb7-inodes-1.txt" 2>&1
    bb7_answers two ', "recovery_key": false'
    bb7_setup two
    rc=$?
    sshk "$gkey" "$MANI" > "$R/logs/bb7-mani-2.txt" 2>&1; sshk "$gkey" "$INODES" > "$R/logs/bb7-inodes-2.txt" 2>&1
    sshk "$gkey" "mount /dev/disk/by-uuid/$TUUID $TG && echo \"keys \$(ls $TG/backotter/machines/$ID/repo/keys | wc -l) snaps \$(ls $TG/backotter/machines/$ID/repo/snapshots | wc -l)\"; umount $TG" > "$R/logs/bb7-keys-2.txt" 2>&1
    sed 's/^/  said: /' "$R/logs/bb7-setup-two.err" | grep -v '^  said: *$' | head -40 >> "$R/report.txt"
    local d; d=$(diff "$R/logs/bb7-mani-1.txt" "$R/logs/bb7-mani-2.txt")
    if [[ $rc == 0 && -z $d && $(cat "$R/logs/bb7-keys-2.txt") == "keys 2 snaps 1" ]] && grep -q "^timer-active active" "$R/logs/bb7-mani-2.txt"; then
        ok "setup again: exit 0, nothing changed: every file of /var/lib/backotter, the bundle, the link and the units the same (path, type, mode, owner, size, SHA-256: $(grep -c . "$R/logs/bb7-mani-2.txt") lines), the timer still active, the repository's keys and snapshots the same ($(cat "$R/logs/bb7-keys-2.txt"))"
    else
        bad "setup again: exit $rc, $(cat "$R/logs/bb7-keys-2.txt"); changed: $(echo "$d" | grep '^[<>]' | head -8 | tr '\n' ';' | cut -c1-900)"
    fi
    if cmp -s "$R/logs/bb7-inodes-1.txt" "$R/logs/bb7-inodes-2.txt"; then ok "setup again: the identical bundle left as it is (same inodes)"
    else say "note: setup again: the bundle's inodes changed: $(diff "$R/logs/bb7-inodes-1.txt" "$R/logs/bb7-inodes-2.txt" | grep '^[<>]' | tr '\n' ';' | cut -c1-300)"; fi
    # Run 2, by the timer's service.
    sshk "$gkey" 'date +%s' > "$R/bb5/t0"
    TMO=${BB6_TMO:-5400} sshk "$gkey" "systemctl start bko-backup.service; echo \"start \$?\"; systemctl show bko-backup.service -p Result -p ExecMainStatus -p ExecMainCode --no-pager | tr '\n' ' '; echo" > "$R/logs/bb7-service.txt" 2>&1
    sleep 1
    sshk "$gkey" "$LEFT" > "$R/logs/bb6-run2-left.txt" 2>&1
    sshk "$gkey" "journalctl -u bko-backup.service -b --no-pager -o cat 2>/dev/null | tail -40" > "$R/logs/bb7-service-journal.txt" 2>&1
    bb6_left run2
    sshk "$gkey" "mount /dev/disk/by-uuid/$TUUID $TG" || bad "live: the target mounted for the checks"
    bb6_snaps "$R/bb5/snaps-live"
    s2=$(awk 'END {print $1}' "$R/bb5/snaps-live")
    local t1 t2 p2
    t1=$(bb6_tags "$R/bb5/snaps-live" "$s1") t2=$(bb6_tags "$R/bb5/snaps-live" "$s2") p2=$(awk -v id="$s2" '$1 == id {print $3}' "$R/bb5/snaps-live")
    if grep -q '^start 0' "$R/logs/bb7-service.txt" && grep -q 'Result=success' "$R/logs/bb7-service.txt" && grep -q 'ExecMainStatus=0' "$R/logs/bb7-service.txt" &&
            [[ $(grep -c . "$R/bb5/snaps-live") == 2 && $s2 != "$s1" && ,$t2, != *,bko-unchecked,* && ,$t1, != *,bko-unchecked,* && $p2 == "$s1" ]]; then
        ok "run 2 (systemctl start bko-backup.service, the timer's unit): $(sed -n 2p "$R/logs/bb7-service.txt"), snapshot $s2, parent run 1's, neither bko-unchecked (tags $t1 / $t2); journal: $(grep -v '^ *$' "$R/logs/bb7-service-journal.txt" | tail -2 | tr '\n' ' ' | cut -c1-300)"
    else
        bad "run 2 by the service: $(tr '\n' ' ' < "$R/logs/bb7-service.txt"); snapshots: $(tr '\n' ';' < "$R/bb5/snaps-live"); journal: $(tail -4 "$R/logs/bb7-service-journal.txt" | tr '\n' ' ')"
        bb7_f11_stop "$R/logs/bb7-f11-sampler.txt"; vm_down "$gkey"; return
    fi
    sshk "$gkey" "umount $TG"
    # status after the runs.
    sshk "$gkey" "/usr/local/sbin/bko-backup status" > "$R/logs/bb7-status-2.txt" 2>&1; s0=$?
    sshk "$gkey" "/usr/local/sbin/bko-backup status --json" > "$R/bb5/status-2.json" 2> "$R/logs/bb7-status-2.err"; s0j=$?
    if [[ $s0 == 0 && $s0j == 0 ]] && python3 -I -c 'import json, sys
d = json.load(open(sys.argv[1])); s2 = sys.argv[2]
b = d["repository"]; assert b["readable"] and b["snapshots"] == 2, b
assert b["newest_checked"]["id"].startswith(s2[:8]) or s2.startswith(b["newest_checked"]["id"][:8]), b["newest_checked"]
assert b["newest_checked"]["sequence"] == 2, b["newest_checked"]
assert not b.get("unchecked"), b.get("unchecked")
runs = d["runs"]; assert len(runs) == 2 and all(r["exit"] == 0 for r in runs), runs
assert d.get("next_run"), d.get("next_run")
print("runs %d, newest checked %s sequence %s, next %s" % (len(runs), b["newest_checked"]["id"][:8], b["newest_checked"]["sequence"], d.get("next_run")))' "$R/bb5/status-2.json" "$s2" > "$R/logs/bb7-status-2.py" 2>&1; then
        ok "status after the runs: exit 0; $(tail -1 "$R/logs/bb7-status-2.py")"
    else
        bad "status after the runs: exit $s0 / --json $s0j: $(tail -2 "$R/logs/bb7-status-2.py" | tr '\n' ' ') $(head -4 "$R/logs/bb7-status-2.txt" | tr '\n' ' ')"
    fi
    sed 's/^/  status: /' "$R/logs/bb7-status-2.txt" | head -20 >> "$R/report.txt"
    # The recovery words open the repository, through bko-holt recovery-words.
    sshk "$gkey" "set -e; rm -rf /root/bb7-rec; install -d -m 700 /root/bb7-rec
        /usr/local/lib/backotter/bko-holt recovery-words /root/bb7-rec/pw --json < /root/bb7-words > /root/bb7-rec/out.json
        mount /dev/disk/by-uuid/$TUUID $TG
        RUSTIC_PASSWORD_FILE=/root/bb7-rec/pw $REAL -P /run/bb6-empty.toml -r $TG/backotter/machines/$ID/repo --no-progress --no-cache cat config | tr -d ' \n' | sed -n 's/.*\"id\":\"\([0-9a-f]\{64\}\)\".*/\1/p'; echo
        RUSTIC_PASSWORD_FILE=/root/bb7-rec/pw $REAL -P /run/bb6-empty.toml -r $TG/backotter/machines/$ID/repo --no-progress --no-cache snapshots --json | tr -d ' \n' | grep -o '\"tree\":\"' | wc -l
        umount $TG" > "$R/logs/bb7-recovery.txt" 2> "$R/logs/bb7-recovery.err"
    if [[ $(sed -n 1p "$R/logs/bb7-recovery.txt") == "$RID" ]]; then
        ok "recovery words: bko-holt recovery-words made a password from the 12 words that opens repository $RID (rustic-bko cat config; snapshots listed: $(sed -n 2p "$R/logs/bb7-recovery.txt") ids)"
    else
        bad "recovery words: $(tr '\n' ' ' < "$R/logs/bb7-recovery.txt") $(tail -3 "$R/logs/bb7-recovery.err" | tr '\n' ' ')"
    fi
    # F11: the recovered password joins the secrets; then the sampler's verdict, then the files and the journal.
    sshk "$gkey" "cat /root/bb7-rec/pw; echo" | grep . >> "$R/bb5/secrets"
    scpk "$gkey" "$R/bb5/secrets" root@127.0.0.1:/run/bb6-secrets
    bb7_f11_stop "$R/logs/bb7-f11-sampler.txt"
    sshk "$gkey" "M=$TG/backotter/machines/$ID; mount /dev/disk/by-uuid/$TUUID $TG
        echo \"files \$(grep -rlaFf /run/bb6-secrets /var/log /var/lib/backotter /run/backotter /etc/backotter /etc/systemd/system/bko-backup.service /etc/systemd/system/bko-backup.timer /root/bb7-answers-one.json /root/bb7-answers-two.json \$M/logs \$M/README.txt \$M/backups.txt $TG/backotter/README.txt $TG/backotter/store.json --exclude=password 2>/dev/null | tr '\n' ' ')\"
        echo \"journal \$(journalctl -b --no-pager -o cat 2>/dev/null | grep -caFf /run/bb6-secrets)\"
        echo \"journal-lines \$(journalctl -b --no-pager -o cat 2>/dev/null | wc -l)\"
        echo \"logs-read \$(find /var/log/backotter \$M/logs -type f | wc -l)\"
        echo \"run-files \$(find /run/bko-backup /var/lib/backotter -name '*password*' -o -name 'recovery*' 2>/dev/null | tr '\n' ' ')\"
        umount $TG" > "$R/logs/bb6-f11-after.txt" 2>&1
    local hits samples host_hits
    hits=$(grep -c '^HIT' "$R/logs/bb7-f11-sampler.txt") samples=$(sed -n 's/^samples \([0-9]*\).*/\1/p' "$R/logs/bb7-f11-sampler.txt")
    host_hits=$(grep -laFf "$R/bb5/secrets" "$R"/logs/bb6-* "$R"/logs/bb7-* "$R"/bb5/run*.json "$R"/bb5/status-*.json 2>/dev/null | tr '\n' ' ')
    if [[ $hits == 0 && ${samples:-0} -gt 10 ]] && grep -qx 'files ' "$R/logs/bb6-f11-after.txt" && grep -qx 'journal 0' "$R/logs/bb6-f11-after.txt" && [[ -z $host_hits ]]; then
        ok "F11: no secret ($(grep -c . "$R/bb5/secrets") lines: the repository password$([[ -n $gpass ]] && echo ', the LUKS passphrase'), the recovery words as one line (spaces, dashes), the password they give) in any process's cmdline or environ over $(tail -1 "$R/logs/bb7-f11-sampler.txt") of both setups and both runs, nor in /var/log, /var/lib/backotter (but its password), the units, the answers files, the store's logs and files, the journal ($(sed -n 's/^journal-lines //p' "$R/logs/bb6-f11-after.txt") lines), setup's, status's and the runs' output; $(sed -n 's/^run-files /password or recovery files left: /p' "$R/logs/bb6-f11-after.txt")"
    else
        bad "F11: sampler: $hits hits ($(grep '^HIT' "$R/logs/bb7-f11-sampler.txt" | sort -u | head -4 | tr '\n' ' '); $(tail -1 "$R/logs/bb7-f11-sampler.txt")), after: $(tr '\n' ' ' < "$R/logs/bb6-f11-after.txt"), host: ${host_hits:-none}"
    fi
    sshk "$gkey" 'rm -f /run/bb6-secrets /run/bb7-f11.py /run/bb7-f11-stop /run/bb6-f11.sh /run/bb6-f11-stop; rm -rf /root/bb7-rec'
    # The repository into the share; the system.json of both.
    sshk "$gkey" "mount /dev/disk/by-uuid/$TUUID $TG"
    echo "$s2" > "$R/bb5/snapshot"
    if timeout 3600 scp -q -r -i "$gkey" -P "$PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null "root@127.0.0.1:$TG/backotter/machines/$ID/repo" "$S/" && [[ -f $S/repo/config ]]; then ok "live: repository copied to the share ($(du -sh "$S/repo" | cut -f1))"
    else bad "live: copy the repository out of the guest"; vm_down "$gkey"; return; fi
    local r why
    for r in "1 $s1" "2 $s2"; do
        set -- $r
        if why=$(bb6_sysjson "$2" "$1" "$R/bb5/system-run$1.json"); then ok "live: run $1's system.json: $why"
        else bad "live: run $1's system.json: $why"; fi
    done
    if python3 -I -c 'import json, sys
d = json.load(open(sys.argv[1])); k = (d.get("keyboard") or {}).get("at_setup"); h = (d.get("backup") or {}).get("password_hint") or d.get("password_hint")
print("keyboard.at_setup %s, hint %r" % (json.dumps(k), h)); sys.exit(0 if k and h == "the blue notebook" else 1)' "$R/bb5/system-run2.json" > "$R/logs/bb7-sysjson-setup.txt" 2>&1; then
        ok "live: run 2's system.json carries setup's answers: $(cat "$R/logs/bb7-sysjson-setup.txt")"
    else
        bad "live: run 2's system.json and setup's answers: $(tail -1 "$R/logs/bb7-sysjson-setup.txt")"
    fi
    sshk "$gkey" "sync; umount $TG" >/dev/null 2>&1
    vm_down "$gkey"
    [[ -z $(ht_qemus "$R") ]] || { bad "live: the source didn't power off"; return; }
    rm -f "$R/bb5/target.qcow2"
    # The layout the restore plans from: the snapshot's own (as BB6).
    rm -rf "$R/bb5/sl"; mkdir -m 700 "$R/bb5/sl"
    if "$S/bko-holt" snapshot-layout "$R/bb5/sl/layout.json" --repo "$S/repo" --password-file "$S/repo-password" --archiver "$BB6_BIN/rustic-bko" --snapshot "$s2" --install-id "$ID" > "$R/logs/bb5-snapshot-layout.log" 2>&1; then
        cp "$R/bb5/sl/layout.json" "$S/layout.json"
        ok "live: the restore's layout is run 2's snapshot's own (bko-holt snapshot-layout --install-id)"
        if python3 -I -c 'import json, sys; sys.exit(0 if json.load(open(sys.argv[1]))["storage"].get("luks_headers") else 1)' "$S/layout.json"; then
            rm -rf "$R/bb5/sl/hdr"
            if "$S/bko-holt" luks-headers "$S/layout.json" "$R/bb5/sl/hdr" --repo "$S/repo" --password-file "$S/repo-password" --archiver "$BB6_BIN/rustic-bko" --snapshot "$s2" > "$R/logs/bb6-luks-headers.log" 2>&1 &&
                    mv "$R/bb5/sl/hdr"/luks2-header-*.img "$S/" && rmdir "$R/bb5/sl/hdr"; then
                ok "live: the kept LUKS2 headers fetched from run 2's snapshot (bko-holt luks-headers): $(cd "$S" && ls luks2-header-*.img 2>/dev/null | tr '\n' ' ')"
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

# --- faults: the source under --snapshot ------------------------------
bb7_state_sum() { sshk "$gkey" "$MANI" > "$1" 2>&1; }

bb7_x_another() {  # another install ID: setup refuses (exit 3), twice
    local old=$ID new rootu d
    new=$(cat /proc/sys/kernel/random/uuid)
    # (a) The machine's folder holds another machine's backups: its newest snapshot names OLD, this machine's state NEW.
    sshk "$gkey" "set -e; mount /dev/disk/by-uuid/$TUUID $TG; mv $TG/backotter/machines/$old $TG/backotter/machines/$new; umount $TG; echo $new > /var/lib/backotter/install-id" 2> "$R/logs/bb7-x1-setup.err" ||
        { bad "another-id (a): setup of the case: $(tail -1 "$R/logs/bb7-x1-setup.err")"; return; }
    bb7_state_sum "$R/logs/bb7-x1-before.txt"
    bb7_answers xa ', "recovery_key": false'
    bb7_setup xa
    local rc=$?
    bb7_state_sum "$R/logs/bb7-x1-after.txt"
    d=$(diff "$R/logs/bb7-x1-before.txt" "$R/logs/bb7-x1-after.txt")
    if [[ $rc == 3 && -z $d ]] && bb7_said xa | grep -qiE "another_machine|another machine|$old"; then
        ok "another install ID (a: the folder machines/$new holds machine $old's backups): setup exit 3, nothing changed: $(bb7_said xa | grep -v '^ *$' | tail -1 | cut -c1-300)"
    else
        bad "another install ID (a): exit $rc (want 3); changed: $(echo "$d" | grep '^[<>]' | head -4 | tr '\n' ';'); said: $(bb7_said xa | tail -2 | tr '\n' ' ')"
    fi
    # (b) A reinstalled machine (no state) whose store has root-<uuid> holding another machine's backups.
    rootu=$(sshk "$gkey" "findmnt -n -o UUID /")
    sshk "$gkey" "set -e; mount /dev/disk/by-uuid/$TUUID $TG; mv $TG/backotter/machines/$new $TG/backotter/machines/root-$rootu; umount $TG; rm -rf /root/bb7-state; mv /var/lib/backotter /root/bb7-state" 2> "$R/logs/bb7-x2-setup.err" ||
        { bad "another-id (b): setup of the case: $(tail -1 "$R/logs/bb7-x2-setup.err")"; return; }
    bb7_answers xb ', "recovery_key": false'
    bb7_setup xb
    rc=$?
    local st; st=$(sshk "$gkey" "ls -A /var/lib/backotter 2>/dev/null | tr '\n' ' '; test -e /var/lib/backotter && echo '(there)' || echo '(none)'")
    if [[ $rc == 3 && -n $rootu ]] && bb7_said xb | grep -qiE "another_machine|another machine|$old|new-id"; then
        ok "another install ID (b: no state, the store's root-$rootu holds machine $old's backups): setup exit 3; /var/lib/backotter after: $st: $(bb7_said xb | grep -v '^ *$' | tail -1 | cut -c1-300)"
    else
        bad "another install ID (b: root-$rootu): exit $rc (want 3); /var/lib/backotter $st; said: $(bb7_said xb | tail -3 | tr '\n' ' ')"
    fi
    # Put it back.
    sshk "$gkey" "set -e; rm -rf /var/lib/backotter; mv /root/bb7-state /var/lib/backotter; echo $old > /var/lib/backotter/install-id
        mount /dev/disk/by-uuid/$TUUID $TG; mv $TG/backotter/machines/root-$rootu $TG/backotter/machines/$old; umount $TG" 2> "$R/logs/bb7-x-back.err" ||
        bad "another install ID: put back: $(tail -1 "$R/logs/bb7-x-back.err")"
}

bb7_x_header() {  # FH: the kept header swapped between the dump and rustic-bko's read
    local rc s
    bb6_fault FH
    bb6_run FH
    rc=$?
    s=$(bb5_field FH snapshot)
    say "  FH planted: $(bb6_done | tr '\n' ' ')"
    if [[ $(bb6_done) != "FH swapped"* ]]; then bad "FH: the wrapper didn't swap a header: $(bb6_done | tr '\n' ' ')"; sshk "$gkey" "rm -f /run/bb6-fault"; return; fi
    bb6_want FH $rc 1 header_mismatch "LUKS2 header"
    sshk "$gkey" "mount /dev/disk/by-uuid/$TUUID $TG"
    bb6_snaps "$R/bb5/snaps-FH"
    if [[ -n $s && $s != None && ,$(bb6_tags "$R/bb5/snaps-FH" "$s"), == *,bko-unchecked,* ]]; then ok "FH: its snapshot $s stays bko-unchecked ($(bb6_tags "$R/bb5/snaps-FH" "$s"))"
    else bad "FH: its snapshot ${s:-none}: tags $(bb6_tags "$R/bb5/snaps-FH" "$s")"; fi
    sshk "$gkey" "umount $TG"
    bb6_run FH-next
    bb6_want FH-next $? 0 checked "" && ok "FH: the next run (no fault) checked, snapshot $(bb5_field FH-next snapshot)"
}

bb7_x_token() {  # a token-only LUKS2 volume: setup exit 3 before anything is written (state moved away: a first setup)
    local dev
    dev=$(sshk "$gkey" "blkid -t TYPE=crypto_LUKS -o device | head -1")
    [[ -n $dev && -n $gpass ]] || { bad "token-only: no LUKS volume or passphrase"; return; }
    printf '%s' "$(cat "$gpass")" > "$R/bb5/pass"; chmod 600 "$R/bb5/pass"
    scpk "$gkey" "$R/bb5/pass" root@127.0.0.1:/run/bb6-pass; rm -f "$R/bb5/pass"
    local how="systemd-cryptenroll --tpm2-device=auto --wipe-slot=password (swtpm)"
    if ! sshk "$gkey" "set -e; ls /dev/tpmrm0 >/dev/null; systemd-cryptenroll --unlock-key-file=/run/bb6-pass --tpm2-device=auto --wipe-slot=password $dev" > "$R/logs/bb7-token-enroll.txt" 2>&1; then
        say "note: token-only: systemd-cryptenroll refused ($(tail -1 "$R/logs/bb7-token-enroll.txt")): the token-only header planted with cryptsetup instead"
        how="cryptsetup: a random-key keyslot, a systemd-tpm2 token (token import) holding it, every other keyslot killed"
        sshk "$gkey" "set -e; d=$dev; ks() { cryptsetup luksDump \$d | sed -n '/^Keyslots:/,/^Tokens:/p' | sed -n 's/^  \([0-9]*\): luks2.*/\1/p'; }
            old=\$(ks); head -c 32 /dev/urandom > /run/bb6-k
            cryptsetup luksAddKey -q --key-file /run/bb6-pass \$d /run/bb6-k
            new=\$(ks | grep -vxF \"\$old\")
            [ -n \"\$new\" ]
            printf '{\"type\":\"systemd-tpm2\",\"keyslots\":[\"%s\"],\"tpm2-blob\":\"AAAA\",\"tpm2-pcrs\":[7],\"tpm2-pcr-bank\":\"sha256\",\"tpm2-primary-alg\":\"ecc\",\"tpm2-policy-hash\":\"00\"}' \$new | cryptsetup token import \$d
            for s in \$old; do cryptsetup -q luksKillSlot \$d \$s; done
            rm -f /run/bb6-k" >> "$R/logs/bb7-token-enroll.txt" 2>&1 ||
            { sshk "$gkey" "rm -f /run/bb6-pass /run/bb6-k"; bad "token-only: planting: $(tail -2 "$R/logs/bb7-token-enroll.txt" | tr '\n' ' ')"; return; }
    fi
    sshk "$gkey" "rm -f /run/bb6-pass; cryptsetup luksDump $dev | sed -n '/^Keyslots:/,/^Digests:/p' | grep -E '^  [0-9]+: '; cryptsetup luksDump $dev | sed -n '/^Tokens:/,/^Digests:/p' | grep -E '^  [0-9]+: |Keyslot'" > "$R/logs/bb7-token-setup.txt" 2>&1
    say "  token-only planted on $dev by $how: $(tr '\n' ' ' < "$R/logs/bb7-token-setup.txt" | tr -s ' ')"
    local u; u=$(sshk "$gkey" "blkid -s UUID -o value $dev")
    sshk "$gkey" "set -e; rm -rf /root/bb7-state; mv /var/lib/backotter /root/bb7-state"
    sshk "$gkey" "$MANI" > "$R/logs/bb7-token-before.txt" 2>&1
    bb7_answers tok ', "recovery_words_file": "/root/bb7-words-tok"'
    bb7_setup tok
    local rc=$?
    sshk "$gkey" "$MANI; echo \"words-file \$(test -e /root/bb7-words-tok && echo there || echo none)\"" > "$R/logs/bb7-token-after.txt" 2>&1
    local d; d=$(diff "$R/logs/bb7-token-before.txt" <(grep -v '^words-file ' "$R/logs/bb7-token-after.txt"))
    if [[ $rc == 3 && -z $d ]] && grep -qx 'words-file none' "$R/logs/bb7-token-after.txt" && bb7_said tok | grep -qiE "${dev#/dev/}|$u|tpm2|token"; then
        ok "token-only LUKS2 ($dev): setup exit 3, nothing written (no /var/lib/backotter, the bundle and units as they were, no words file): $(bb7_said tok | grep -v '^ *$' | tail -1 | cut -c1-300)"
    else
        bad "token-only LUKS2: exit $rc (want 3); changed: $(echo "$d" | grep '^[<>]' | head -4 | tr '\n' ';'); $(tail -1 "$R/logs/bb7-token-after.txt"); said: $(bb7_said tok | tail -2 | tr '\n' ' ')"
    fi
}

phase_faults() {
    say "== faults (BB7): another install ID, FH (header swapped), token-only LUKS2"
    mkdir -p "$R/bb5"
    rm -f "$R/bb5/target.qcow2"; rm -rf "$R/bb5/f14-tpm"
    qemu-img create -q -f qcow2 "$R/bb5/target.qcow2" "${BB5_TARGET_GIB:-24}G"
    local more=() luks=
    [[ -n $gpass ]] && { luks=1; mkdir -p "$R/bb5/f14-tpm"; more=(--tpm "$R/bb5/f14-tpm"); }
    [[ -s $S/repo-password ]] || { head -c 24 /dev/urandom | base64 > "$S/repo-password"; chmod 600 "$S/repo-password"; }
    bb6_boot "$R/logs/faults-serial.log" --snapshot "${more[@]}" || { bad "faults: the source boots (no SSH)"; vm_down "$gkey"; return; }
    bb7_bundle 1 || { bad "faults: the bundle ($(tail -2 "$R/logs/bb7-bundle.err" | tr '\n' ' '))"; vm_down "$gkey"; return; }
    bb7_target || { bad "faults: the target ($(tail -2 "$R/logs/bb7-target.err" | tr '\n' ' '))"; vm_down "$gkey"; return; }
    bb7_answers f ', "recovery_key": false'
    if ! bb7_setup f; then bad "faults: setup (rustic-bko the test wrapper): $(bb7_said f | tail -2 | tr '\n' ' ')"; vm_down "$gkey"; return; fi
    ID=$(sshk "$gkey" "cat /var/lib/backotter/install-id")
    ok "faults: setup with the test wrapper's bundle, install ID $ID, target UUID $TUUID"
    bb6_run fx
    bb6_want fx $? 0 checked "" || { vm_down "$gkey"; return; }
    bb7_x_another
    if [[ -n $luks ]]; then
        bb7_x_header
        bb7_x_token
    else
        say "note: faults: no LUKS on this guest: FH and token-only not run here"
    fi
    vm_down "$gkey"
    rm -rf "$R/bb5/target.qcow2" "$R/bb5/f14-tpm"
}
