# DI1's QEMU proof (docs/design/distribution.md, "Built (DI1)"), sourced by
# a copy of ht1.sh patched by bb5-patch.sh (BB5_LIVE=this file).  It takes
# bb7-live.sh's and bb6-live.sh's helpers and replaces the two phases.
#
# Two bundles are made in the guest: the first is the real programs
# (PROOF_BIN's), the second the same with a line appended to each, so their
# sums tell them apart (the kernel runs an ELF file by its headers, and
# passes over what is after its last part; each is run with --version, and
# run B, the timer's runs and D's last run are backups made with them).
#
#   live    the source (ht1.sh's overlay, after its source phase) booted
#           again with a blank target disk; the first bundle put in
#           /usr/libexec/backotter as a package would, and its `bko-backup
#           setup --answers`.  Then three runs, each watched by di1-watch.py
#           and judged by di1-judge.py:
#             A        once rustic-bko copies data, the whole bundle is
#                      replaced with the second (temporary files, renamed)
#             B        the next run: the second bundle's
#             E        the same, started by the timer's service
#           The repository copied into the share; the rebuild restores run
#           A's snapshot from its own layout; verify judges.
#   faults  on the source under --snapshot (nothing kept), all of DI1's
#           installs removed first:
#             C        the tarball's folder, /usr/local/lib/backotter: during
#                      the run the second bundle's own `setup` is tried (exit
#                      4: the run has the lock), then the folder is replaced
#                      in one step, as setup does it
#             C-setup  the first bundle put back in that folder, then the
#                      second's setup, with no run going on: it must replace
#                      the folder (another inode, "installed the bundle")
#             C-timer  a run by the timer's service from that folder
#             D        the package's folder again, half replaced: a run while
#                      dpkg's (rpm's) lock is held, exit 4; one without,
#                      exit 1; nothing new in the repository; then the rest
#                      replaced, and a run: checked
#
# After every run: nothing mounted, in no process's mount namespace either;
# no copy, snapshot or process left (LEFT).
# After every run by the timer: the service's main process was bko-backup, not
# the env that starts it, and the journal names its lines so.  With SELinux
# enforcing: its programs ran in unconfined_service_t (di1_how).
# On a guest that should have SELinux enforcing, it must have, and no denial
# may name BackOtter.

DI1_HERE=$(dirname "$(realpath "${BASH_SOURCE[0]}")")
. "$DI1_HERE/bb7-live.sh"
PKG=/usr/libexec/backotter
LOC=/usr/local/lib/backotter
B1=/root/di1-b1 B2=/root/di1-b2

# More than bb6's: a private mount namespace that some process still has, a
# process that runs a copy (or a file deleted since), and an end, so a
# listing cut short never passes.
LEFT=$LEFT'
echo "ns-bko $(cat /proc/[0-9]*/mountinfo 2>/dev/null | grep -c " /run/bko-backup")"
echo "exe-bko $(ls -l /proc/[0-9]*/exe 2>/dev/null | grep -cE -e "-> .*(/run/bko-backup/|/program-[0-9]+/|/(bko-backup|bko-holt|rustic-bko)( .deleted.)?$)")"
echo "left-end 0"'
bb5_left_ok() {  # FILE: every count there and 0, the dir listing empty, the end reached
    grep -qx 'left-end 0' "$1" &&
        awk '$1 == "run-bko-backup" { if (NF > 1) bad = 1; next } NF != 2 || $2 != 0 { bad = 1 } END { exit bad }' "$1"
}

# --- the two bundles ------------------------------------------------------
DI1_BUNDLES='set -e; IN=/run/di1-in
command -v systemctl >/dev/null && [ -d /run/systemd/system ] || { echo "no systemd here: no timer to prove" >&2; exit 1; }
rm -rf /root/di1-b1 /root/di1-b2
install -d -m 755 -o root -g root /usr/local/lib/bb6
install -m 755 -o root -g root $IN/rustic-bko /usr/local/lib/bb6/rustic-bko.real
for b in 1 2; do
    B=/root/di1-b$b; install -d -m 700 -o root -g root $B $B/linux-amd64
    for p in bko-backup bko-holt rustic-bko; do
        install -m 755 -o root -g root $IN/$p $B/linux-amd64/$p
        [ $b = 1 ] || printf "\nbko-di1, the second bundle: %s\n" $p >> $B/linux-amd64/$p
        v=$($B/linux-amd64/$p --version); [ -n "$v" ]
        echo "version-$b $p $(echo "$v" | head -n 1)"
    done
    (cd $B && sha256sum linux-amd64/bko-backup linux-amd64/bko-holt linux-amd64/rustic-bko > SHA256SUMS)
    (cd $B/linux-amd64 && sha256sum bko-backup bko-holt rustic-bko) > $B/flat
    chmod 644 $B/SHA256SUMS $B/flat
done
for p in bko-backup bko-holt rustic-bko; do
    s=$(stat -c %s /root/di1-b1/linux-amd64/$p); t=$(stat -c %s /root/di1-b2/linux-amd64/$p)
    [ $t -gt $s ]; cmp -n $s /root/di1-b1/linux-amd64/$p /root/di1-b2/linux-amd64/$p
done
install -m 600 -o root -g root $IN/pw /root/bb7-pw
: > /run/bb6-empty.toml
rm -rf $IN'

di1_bundles() {  # WHERE (live, faults): one PASS or FAIL line
    local f log=$R/logs/di1-bundles-$1 why=""
    [[ $GARCH == amd64 ]] || { bad "$1: di1 is for amd64 guests"; return 1; }
    sshk "$gkey" "command -v python3 >/dev/null || { echo 'no python3 on this guest: nothing could watch the run' >&2; exit 1; }; rm -rf /run/di1-in; mkdir -m 700 /run/di1-in" 2> "$log.err" ||
        { bad "$1: the guest: $(tail -1 "$log.err")"; return 1; }
    for f in bko-backup bko-holt rustic-bko; do gput "$gkey" "$BB6_BIN/$f" /run/di1-in/$f || { bad "$1: $f into the guest"; return 1; }; done
    gput "$gkey" "$S/repo-password" /run/di1-in/pw && gput "$gkey" "$DI1_HERE/di1-watch.py" /run/di1-watch.py && gput "$gkey" "$DI1_HERE/di1-lock.py" /run/di1-lock.py ||
        { bad "$1: the proof's files into the guest"; return 1; }
    sshk "$gkey" "$DI1_BUNDLES" > "$log.txt" 2>> "$log.err" || { bad "$1: the two bundles: $(tail -2 "$log.err" | tr '\n' ' ')"; return 1; }
    for f in 1 2; do sshk "$gkey" "cat /root/di1-b$f/flat" > "$R/bb5/di1-sums-$f"; done
    (cd "$BB6_BIN" && sha256sum bko-backup bko-holt rustic-bko) | cmp -s - "$R/bb5/di1-sums-1" || why+="the first bundle isn't $BB6_BIN's; "
    [[ $(grep -c . "$R/bb5/di1-sums-2") == 3 && -z $(comm -12 <(sort "$R/bb5/di1-sums-1") <(sort "$R/bb5/di1-sums-2")) ]] || why+="the second bundle's sums aren't three others; "
    [[ $(grep -c '^version-2 ' "$log.txt") == 3 ]] &&
        cmp -s <(sed -n 's/^version-1 //p' "$log.txt") <(sed -n 's/^version-2 //p' "$log.txt") || why+="the second bundle's programs don't answer --version as the first's; "
    [[ -z $why ]] || { bad "$1: the two bundles: $why"; return 1; }
    ok "$1: two bundles (bko-backup $(cut -c1-12 "$BB6_BIN/backup-commit"), bko-holt $(cut -c1-12 "$BB6_BIN/holt-commit"), $("$BB6_BIN/rustic-bko" --version | head -1)): the second's programs are the first's with a line appended, other sums, and each runs (--version, the same answer)"
}

# Random data for the runs that are to last: a backup of a small guest could
# end before the bundle is replaced (the judge fails then).
di1_ballast() {
    sshk "$gkey" "head -c ${DI1_BALLAST_MIB:-512}M /dev/urandom > /root/di1-ballast && sync" 2> "$R/logs/di1-ballast.err" ||
        { bad "$1: ${DI1_BALLAST_MIB:-512} MiB of random data in the guest: $(tail -1 "$R/logs/di1-ballast.err")"; return 1; }
}

# Bundle N where a package has it, with the package's link and, on SELinux,
# the labels rpm gives.
di1_package() {  # N
    sshk "$gkey" "set -e; B=/root/di1-b$1; P=$PKG
        [ -d /usr/libexec ] || install -d -m 755 -o root -g root /usr/libexec
        install -d -m 755 -o root -g root \$P
        for p in bko-backup bko-holt rustic-bko; do install -m 755 -o root -g root \$B/linux-amd64/\$p \$P/\$p; done
        install -m 644 -o root -g root \$B/flat \$P/SHA256SUMS
        ln -sfn \$P/bko-backup /usr/sbin/bko-backup
        if command -v restorecon >/dev/null; then restorecon -RF \$P /usr/sbin/bko-backup; ls -Z \$P; fi" > "$R/logs/di1-package.txt" 2>&1
}

# The package's own setup, as a person types it: NAME (bb7_answers wrote its file).
di1_setup() {
    local name=$1 rc
    TMO=${BB7_TMO:-3600} sshk "$gkey" "/usr/sbin/bko-backup setup --answers /root/bb7-answers-$name.json" > "$R/logs/bb7-setup-$name.out" 2> "$R/logs/bb7-setup-$name.err"
    rc=$?
    sleep 1
    sshk "$gkey" "$LEFT" > "$R/logs/bb6-setup-$name-left.txt" 2>&1
    say "  setup $name: exit $rc: $(bb7_said "$name" | grep -v '^ *$' | tail -2 | tr '\n' ' ' | cut -c1-400)"
    return $rc
}

# What a setup left: the bundle in DIR is sums N, none in OTHER, the timer
# starts DIR's bko-backup; ID and RID set.  NAME: the setup, for messages.
di1_after_setup() {  # NAME DIR N OTHER
    local f=$R/logs/di1-after-$1.txt
    sshk "$gkey" "echo \"id \$(cat /var/lib/backotter/install-id)\"
        echo \"rid \$(python3 -I -c 'import json; print(json.load(open(\"/var/lib/backotter/config.json\"))[\"repository_id\"])')\"
        echo \"other \$(ls -A $4 2>/dev/null | wc -l)\"
        echo \"exec \$(systemctl cat bko-backup.service 2>/dev/null | sed -n 's/^ExecStart=//p')\"
        echo \"timer \$(systemctl is-enabled bko-backup.timer 2>&1) \$(systemctl is-active bko-backup.timer 2>&1)\"
        echo \"local-link \$(readlink /usr/local/sbin/bko-backup || echo none)\"
        cd $2 && sha256sum bko-backup bko-holt rustic-bko | sed 's/^/sum /'" > "$f" 2>&1
    local v; v() { sed -n "s/^$1 //p" "$f" | head -1; }
    ID=$(v id) RID=$(v rid)
    local link=none; [[ $2 != "$LOC" ]] || link=$LOC/bko-backup
    if [[ -n $ID && ${#RID} == 64 && $(v other) == 0 && $(v exec) == "/usr/bin/env $2/bko-backup run" && $(v timer) == "enabled active" && $(v local-link) == "$link" ]] &&
            cmp -s <(sed -n 's/^sum //p' "$f") "$R/bb5/di1-sums-$3" && bb5_left_ok "$R/logs/bb6-setup-$1-left.txt"; then
        ok "setup $1: exit 0; the bundle in $2 as put there, nothing in $4, /usr/local/sbin/bko-backup $link; the timer enabled and active, its service runs $(v exec); install ID $ID; nothing left"
    else
        bad "setup $1: what it left (logs/di1-after-$1.txt): $(grep -v '^sum ' "$f" | tr '\n' ';'); left: $(tr '\n' ' ' < "$R/logs/bb6-setup-$1-left.txt")"
        return 1
    fi
}

# --- a watched run --------------------------------------------------------
# di1-watch.py started for run NAME of the bundle in DIR.  HOW it is replaced:
# none, files or folder (di1-watch.py); ANSWERS: the second bundle's setup is
# tried first, with that answers file.
di1_watch() {  # NAME DIR HOW [ANSWERS]
    local swap=null setup=null
    [[ -z ${4:-} ]] || setup="[\"$B2/linux-amd64/bko-backup\", \"setup\", \"--answers\", \"/root/bb7-answers-$4.json\"]"
    [[ $3 == none ]] || swap="{\"how\": \"$3\", \"from\": \"$B2/linux-amd64\", \"sums\": \"$B2/flat\", \"mib\": 16, \"setup\": $setup}"
    printf '{"dir": "%s", "swap": %s}\n' "$2" "$swap" > "$R/bb5/watch-$1.conf"
    rm -f "$R/bb5/watch-$1.json"
    scpk "$gkey" "$R/bb5/watch-$1.conf" root@127.0.0.1:/run/di1-watch.conf &&
        sshk "$gkey" 'rm -f /run/di1-watch.ready /run/di1-watch.stop /run/di1-watch.json
            setsid -f python3 -I /run/di1-watch.py /run/di1-watch.conf > /run/di1-watch.log 2>&1 < /dev/null
            for i in $(seq 100); do [ -e /run/di1-watch.ready ] && exit 0; sleep 0.2; done
            tail -n 3 /run/di1-watch.log >&2; exit 1' 2> "$R/logs/di1-watch-$1.err" ||
        { bad "$1: the watcher didn't start: $(tail -1 "$R/logs/di1-watch-$1.err")"; return 1; }
}
di1_unwatch() {  # NAME
    sshk "$gkey" 'touch /run/di1-watch.stop; for i in $(seq 900); do [ -e /run/di1-watch.json ] && break; sleep 0.2; done
        cat /run/di1-watch.log >&2; cat /run/di1-watch.json' > "$R/bb5/watch-$1.json" 2> "$R/logs/di1-watch-$1.err"
}
di1_judge() {  # NAME N [di1-judge.py's options]: which programs ran, one PASS or FAIL line
    local name=$1 first=$2 why; shift 2
    if why=$(python3 -I "$DI1_HERE/di1-judge.py" "$R/bb5/watch-$name.json" "$R/bb5/di1-sums-$first" "$@" 2>&1); then
        ok "$name: one bundle's programs to the end: $why"
    else
        bad "$name: which programs ran (bb5/watch-$name.json): $(tr '\n' ';' <<<"$why" | cut -c1-1500)"
        return 1
    fi
}

# Run NAME by hand, watched (di1_watch's arguments); BK is its folder.
di1_run() {  # NAME HOW [ANSWERS]
    local rc
    di1_watch "$1" "$BK" "$2" "${3:-}" || return 1
    bb6_run "$1"; rc=$?
    di1_unwatch "$1"
    di1_checked "$1" $rc
}

# NAME ended with RC: it must be 0, checked, its snapshot in the repository
# with no tag that says otherwise, and nothing left.
di1_checked() {  # NAME RC
    local s tags
    bb6_left "$1"
    s=$(bb5_field "$1" snapshot)
    if [[ $2 != 0 || $(bb5_field "$1" code) != checked || $(bb5_field "$1" checked) != True || -z $s || $s == None ]]; then
        bad "$1: exit $2, code $(bb5_field "$1" code): $(bb5_field "$1" text | head -3 | tr '\n' ' ')$(tail -2 "$R/logs/bb6-$1.err" 2>/dev/null | tr '\n' ' ')"
        grep '^bko-backup: ' "$R/logs/bb6-$1.err" 2>/dev/null | tail -15 | sed 's/^/  /' >> "$R/report.txt"
        return 1
    fi
    sshk "$gkey" "mount /dev/disk/by-uuid/$TUUID $TG" || { bad "$1: the target mounted for the checks"; return 1; }
    bb6_snaps "$R/bb5/snaps-$1"
    sshk "$gkey" "umount $TG" || bad "$1: the target unmounted after the checks"
    tags=$(bb6_tags "$R/bb5/snaps-$1" "$s")
    if [[ ,$tags, == *,bko-backup,* && ,$tags, != *,bko-unchecked,* && ,$tags, != *,partial:* && ,$tags, != *,bko-damaged,* && ,$tags, != *,inconsistent:* ]]; then
        ok "$1: exit 0, checked, snapshot $s, tagged as checked (tags: $tags)"
    else
        bad "$1: snapshot $s's tags: '${tags:-not listed}' ($(tail -1 "$R/bb5/snaps-$1.err"))"
        return 1
    fi
}

# The timer itself made to elapse in 5 s, by a drop-in in /run, taken away
# after; waits for the service's run to end.  Meanwhile, each second, what the
# service's processes are, to /run/di1-looks (tabs between the fields):
#   main PID LABEL PROGRAM   its main process
#   proc PID LABEL PROGRAM   each one in its cgroup
# "?" is what couldn't be read of a process still there.  One that has gone or
# is ending (it has no memory left), or just starts another program, is skipped.
DI1_TIMER='D=/run/systemd/system/bko-backup.timer.d
p() { systemctl show "$1" -p "$2" --value; }
look() {
    e=$(readlink "/proc/$2/exe" 2>/dev/null); c=$({ tr -d "\0" < "/proc/$2/attr/current"; } 2>/dev/null)
    [ "$e" = "$(readlink "/proc/$2/exe" 2>/dev/null)" ] && grep -q "^VmSize:" "/proc/$2/status" 2>/dev/null || return 0
    printf "%s\t%s\t%s\t%s\n" "$1" "$2" "${c:-?}" "${e:-?}" >> /run/di1-looks
}
looks() {
    m=$(p bko-backup.service MainPID); g=$(p bko-backup.service ControlGroup)
    [ "${m:-0}" = 0 ] || look main "$m"
    [ -n "$g" ] || return 0
    for q in $(cat "/sys/fs/cgroup$g/cgroup.procs" 2>/dev/null); do look proc "$q"; done
}
: > /run/di1-looks
ls /var/log/backotter 2>/dev/null | sort > /run/di1-logs
s0=$(p bko-backup.service ExecMainStartTimestampMonotonic); l0=$(p bko-backup.timer LastTriggerUSec)
mkdir -p $D && printf "[Timer]\nOnActiveSec=5s\nAccuracySec=1s\nRandomizedDelaySec=0\n" > $D/di1.conf && systemctl daemon-reload && systemctl restart bko-backup.timer || echo "arm failed"
n=0
while :; do
    s=$(p bko-backup.service ExecMainStartTimestampMonotonic); a=$(p bko-backup.service ActiveState)
    if [ "$s" != "$s0" ]; then case $a in inactive|failed) break ;; esac
    elif [ $n -gt 120 ]; then echo "the timer started nothing in 2 minutes"; break; fi
    n=$((n + 1)); [ $n -lt 5000 ] || { echo "the run did not end"; break; }
    looks
    sleep 1
done
l1=$(p bko-backup.timer LastTriggerUSec)
echo "triggered $([ "$l1" != "$l0" ] && [ -n "$l1" ] && [ "$l1" != n/a ] && echo yes || echo no) ($l0 to $l1)"
echo "started $([ "$s" != "$s0" ] && echo yes || echo no)"
echo "service $(systemctl show bko-backup.service -p Result -p ExecMainStatus -p ExecMainCode --no-pager | tr "\n" " ")"
echo "exec $(systemctl cat bko-backup.service | sed -n "s/^ExecStart=//p")"
rm -rf $D; systemctl daemon-reload; systemctl restart bko-backup.timer
new=$(ls /var/log/backotter 2>/dev/null | sort | comm -13 /run/di1-logs -)
echo "log $new"'

# After a run by the timer: what was seen of its processes, SELinux's mode, the
# label of the program in $BK and what a relabel would change there, and whose
# lines the journal has (an error of the search for env's counts as a line).
DI1_HOW='cat /run/di1-looks
m=none; if command -v getenforce >/dev/null; then m=$(getenforce 2>/dev/null) || m=unreadable; fi
echo "mode $m"
echo "label $(stat -c %C "$BK/bko-backup" 2>&1)"
r=$(restorecon -nRv "$BK" 2>&1); echo "relabel-exit $?"
[ -z "$r" ] || printf "%s\n" "$r" | sed "s/^/relabel /"
j() { journalctl -b -u bko-backup.service -q --no-pager -o cat "$@"; }
echo "journal-own $(j -t bko-backup 2>/dev/null | grep -c .)"
echo "journal-env $(j -t env 2>&1 | grep -c .)"
echo "sleep-held $(j 2>/dev/null | grep -c "holding sleep, idle and the lid switch off")"
echo "not-started $(j 2>&1 | grep -c "didn.t start")"
echo end'

DI1_DOMAIN=system_u:system_r:unconfined_service_t:s0
# The looks in FILE judged: one line of what was seen, or (exit 1) why not.
di1_main() {  # FILE PROGRAM: the main process was PROGRAM, once it had started
    awk -F '\t' -v want="$2" '$1 != "main" { next }
        pid != "" && $2 != pid { no = no "another main process, pid " $2 "; " }
        { pid = $2 }
        $4 == want { n++; next }
        n || $4 == "?" { no = no "pid " $2 " was " $4 "; " }
        { before = " (before that: " $4 ")" }
        END { if (!n) no = no "never seen as " want before "; "
              if (no != "") { print no; exit 1 }
              print want ", pid " pid ", in " n " looks" before }' "$1"
}
di1_domain() {  # FILE: each of our programs was in DI1_DOMAIN; bko-backup and rustic-bko were seen
    awk -F '\t' -v want="$DI1_DOMAIN" '$1 != "proc" { next }
        $4 == "?" { no = no "pid " $2 " (" $3 "): its program is not known; "; next }
        { p = $4; sub(/ \(deleted\)$/, "", p); sub(/.*\//, "", p) }
        p != "bko-backup" && p != "bko-holt" && p != "rustic-bko" { next }
        !(($2, p, $3) in had) { had[$2, p, $3]; n[p]++; if ($3 != want) no = no p " (pid " $2 ") in " $3 "; " }
        END { if (!n["bko-backup"]) no = no "no bko-backup seen; "
              if (!n["rustic-bko"]) no = no "no rustic-bko seen; "
              if (no != "") { print no; exit 1 }
              print n["bko-backup"] " bko-backup, " n["rustic-bko"] " rustic-bko, " n["bko-holt"] + 0 " bko-holt" }' "$1"
}

# How the timer's run NAME ran.  Of SELinux only where it is enforcing: the
# domain; and from the tarball's folder, that it isn't due to a label set there.
di1_how() {  # NAME
    local name=$1 f=$R/logs/di1-how-$1.txt why mode
    sshk "$gkey" "BK=$BK; $DI1_HOW" > "$f" 2>&1
    [[ $(tail -1 "$f") == end ]] || { bad "$name: how the service ran: the facts are cut short: $(tail -1 "$f")"; return 1; }
    local h; h() { sed -n "s/^$1 //p" "$f" | head -1; }
    if why=$(di1_main "$f" "$BK/bko-backup"); then ok "$name: the service's main process: $why"
    else bad "$name: the service's main process (logs/di1-how-$name.txt): ${why:0:600}"; fi
    if [[ $(h journal-own) =~ ^[1-9][0-9]*$ && $(h journal-env) == 0 ]]; then ok "$name: the journal names the service's lines bko-backup ($(h journal-own)), none env"
    else bad "$name: the journal has '$(h journal-own)' lines of the service named bko-backup, '$(h journal-env)' named env"; fi
    mode=$(h mode)
    if [[ $mode =~ ^(none|Disabled|Permissive)$ ]] && ! di1_enforces; then
        say "note: $name: SELinux: $mode on this guest: the service's domain isn't judged"
        return 0
    fi
    [[ $mode == Enforcing ]] || { bad "$name: SELinux: '$mode', want Enforcing: the service's domain isn't proved"; return 1; }
    if why=$(di1_domain "$f"); then ok "$name: each of the service's programs seen was in $DI1_DOMAIN: $why"
    else bad "$name: the service's programs, want $DI1_DOMAIN (logs/di1-how-$name.txt): ${why:0:600}"; fi
    [[ $BK == "$LOC" ]] || return 0
    if [[ $(h label) == *:lib_t:* && $(h relabel-exit) == 0 ]] && ! grep -q '^relabel ' "$f"; then ok "$name: $BK/bko-backup is $(h label), and a relabel would change nothing in $BK"
    else bad "$name: the labels in $BK: bko-backup '$(h label)', want lib_t; restorecon -nRv: exit '$(h relabel-exit)': $(grep '^relabel ' "$f" | head -3 | tr '\n' ';')"; fi
    if [[ $(h sleep-held) =~ ^[1-9][0-9]*$ && $(h not-started) == 0 ]]; then ok "$name: the journal says that sleep, idle and the lid switch were held off"
    else bad "$name: sleep held off: '$(h sleep-held)' lines in the journal say so, '$(h not-started)' say that something didn't start"; fi
}

di1_timer() {  # NAME: a run by the timer's service, watched; BK is its folder
    local name=$1 rc=1 log f=$R/logs/di1-timer-$1.txt
    di1_watch "$name" "$BK" none || return 1
    TMO=${BB6_TMO:-5400} sshk "$gkey" "$DI1_TIMER" > "$f" 2>&1
    sleep 1
    sshk "$gkey" "$LEFT" > "$R/logs/bb6-$name-left.txt" 2>&1
    di1_unwatch "$name"
    sshk "$gkey" "journalctl -u bko-backup.service -b --no-pager -o cat 2>/dev/null | tail -40" > "$R/logs/bb6-$name.err" 2>&1
    log=$(sed -n 's/^log //p' "$f")
    [[ -z $log ]] || sshk "$gkey" "cat /var/log/backotter/$log/result.json" > "$R/bb5/$name.json" 2>> "$f"
    if grep -q '^triggered yes' "$f" && grep -qx 'started yes' "$f" && grep -q '^service .*Result=success' "$f" && grep -q '^service .*ExecMainStatus=0 ' "$f" &&
            grep -qx "exec /usr/bin/env $BK/bko-backup run" "$f" && [[ -n $log ]]; then
        ok "$name: the timer elapsed and started its service, $(sed -n 's/^exec //p' "$f"): $(sed -n 's/^service //p' "$f")"
        rc=0
    else
        bad "$name: a run by the timer: $(tr '\n' ';' < "$f" | cut -c1-600); journal: $(tail -3 "$R/logs/bb6-$name.err" | tr '\n' ' ')"
    fi
    di1_how "$name"
    di1_checked "$name" $rc
}

# Whether this guest is built with SELinux enforcing.
di1_enforces() { case $G in fedora*|rocky*|kinoite*|alma*|leap16*) ;; *) return 1 ;; esac; }

# SELinux, after the runs of WHERE: enforcing on the guests that are built so,
# and no denial that names BackOtter.
di1_selinux() {  # WHERE
    local f=$R/logs/di1-selinux-$1.txt must="" mode
    di1_enforces && must=1
    sshk "$gkey" 'echo "mode $(getenforce 2>/dev/null || echo none)"
        { cat /var/log/audit/audit.log 2>/dev/null; journalctl -b --no-pager -o cat 2>/dev/null; } > /run/di1-audit
        echo "lines $(grep -ac . /run/di1-audit)"
        echo "denied $(grep -aE "avc: +denied" /run/di1-audit | grep -acE "bko|backotter|program-[0-9]")"
        grep -aE "avc: +denied" /run/di1-audit | grep -aE "bko|backotter|program-[0-9]" | head -n 5 | sed "s/^/avc /"
        rm -f /run/di1-audit' > "$f" 2>&1
    mode=$(sed -n 's/^mode //p' "$f")
    if [[ -z $must && $mode != Enforcing ]]; then
        say "note: $1: SELinux: ${mode:-unknown} on this guest: DI1's SELinux question isn't answered here"
    elif [[ $mode == Enforcing && $(sed -n 's/^lines //p' "$f") -gt 10 ]] && grep -qx 'denied 0' "$f"; then
        ok "$1: SELinux enforcing, no denial names BackOtter ($(sed -n 's/^lines //p' "$f") lines of the audit log and journal)"
    else
        bad "$1: SELinux: $(tr '\n' ';' < "$f" | cut -c1-900)"
    fi
}

phase_live() {
    say "== live (DI1): the package's folder: a run whose bundle is replaced, the next run, a run by the timer"
    mkdir -p "$R/bb5"; rm -f "$R/bb5/snapshot" "$R/bb5/t0" "$R/bb5/churn.txt" "$R/bb5/src-meta-orig.json.zst"
    rm -f "$R/bb5/target.qcow2"; qemu-img create -q -f qcow2 "$R/bb5/target.qcow2" "${BB5_TARGET_GIB:-24}G"
    rm -rf "$S/repo"; head -c 24 /dev/urandom | base64 > "$S/repo-password"; chmod 600 "$S/repo-password"
    bb6_boot "$R/logs/live-serial.log" || { bad "live: the source boots with the target disk (no SSH)"; vm_down "$gkey"; return; }
    di1_bundles live && di1_ballast live || { vm_down "$gkey"; return; }
    bb7_target || { bad "live: the target formatted ($(tail -2 "$R/logs/bb7-target.err" | tr '\n' ' '))"; vm_down "$gkey"; return; }
    di1_package 1 || { bad "live: the first bundle in $PKG: $(tail -2 "$R/logs/di1-package.txt" | tr '\n' ' ')"; vm_down "$gkey"; return; }
    BK=$PKG
    bb7_answers live ', "recovery_key": false'
    di1_setup live || { bad "setup live: $(bb7_said live | tail -3 | tr '\n' ' ')"; vm_down "$gkey"; return; }
    di1_after_setup live "$PKG" 1 "$LOC" || { vm_down "$gkey"; return; }
    # A: the bundle replaced while rustic-bko copies.
    sshk "$gkey" 'date +%s' > "$R/bb5/t0"
    di1_run A files || { vm_down "$gkey"; return; }
    di1_judge A 1 --second "$R/bb5/di1-sums-2"
    # B: the next one.
    di1_run B none || { vm_down "$gkey"; return; }
    di1_judge B 2
    # E: by the timer.
    di1_timer E || { vm_down "$gkey"; return; }
    di1_judge E 2
    di1_selinux live
    # The repository into the share (A's snapshot is the oldest, which the
    # keep policy keeps; B's may be forgotten by E, of the same day).
    local sa; sa=$(bb5_field A snapshot)
    [[ -n $(bb6_tags "$R/bb5/snaps-E" "$sa") ]] || { bad "live: run A's snapshot $sa isn't in the repository after run E"; vm_down "$gkey"; return; }
    echo "$sa" > "$R/bb5/snapshot"
    sshk "$gkey" "mount /dev/disk/by-uuid/$TUUID $TG"
    if timeout 3600 scp -q -r -i "$gkey" -P "$PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null "root@127.0.0.1:$TG/backotter/machines/$ID/repo" "$S/" && [[ -f $S/repo/config ]]; then ok "live: repository copied to the share ($(du -sh "$S/repo" | cut -f1))"
    else bad "live: copy the repository out of the guest"; vm_down "$gkey"; return; fi
    local why
    if why=$(bb6_sysjson "$sa" 1 "$R/bb5/system-A.json"); then ok "live: run A's system.json: $why"
    else bad "live: run A's system.json: $why"; fi
    sshk "$gkey" "sync; umount $TG" >/dev/null 2>&1
    vm_down "$gkey"
    [[ -z $(ht_qemus "$R") ]] || { bad "live: the source didn't power off"; return; }
    rm -f "$R/bb5/target.qcow2"
    # The layout the restore plans from: the snapshot's own (as BB7).
    rm -rf "$R/bb5/sl"; mkdir -m 700 "$R/bb5/sl"
    if "$S/bko-holt" snapshot-layout "$R/bb5/sl/layout.json" --repo "$S/repo" --password-file "$S/repo-password" --archiver "$BB6_BIN/rustic-bko" --snapshot "$sa" --install-id "$ID" > "$R/logs/bb5-snapshot-layout.log" 2>&1; then
        cp "$R/bb5/sl/layout.json" "$S/layout.json"
        ok "live: the restore's layout is run A's snapshot's own (bko-holt snapshot-layout --install-id)"
        if python3 -I -c 'import json, sys; sys.exit(0 if json.load(open(sys.argv[1]))["storage"].get("luks_headers") else 1)' "$S/layout.json"; then
            rm -rf "$R/bb5/sl/hdr"
            if "$S/bko-holt" luks-headers "$S/layout.json" "$R/bb5/sl/hdr" --repo "$S/repo" --password-file "$S/repo-password" --archiver "$BB6_BIN/rustic-bko" --snapshot "$sa" > "$R/logs/bb6-luks-headers.log" 2>&1 &&
                    mv "$R/bb5/sl/hdr"/luks2-header-*.img "$S/" && rmdir "$R/bb5/sl/hdr"; then
                ok "live: the kept LUKS2 headers fetched from run A's snapshot (bko-holt luks-headers)"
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
    ok "live: the source recorded offline after the runs; $(grep -c . "$R/bb5/churn.txt") paths changed since run A began ($t0)"
    cp "$BB6_BIN/rustic-bko" "$S/rustic-bko"; cp "$BIN"/*.deb "$S/" 2>/dev/null
    [[ -n $gpass ]] && printf '%s' "$(cat "$gpass")" > "$S/passphrase"
    chmod -R a+rX "$S"
}

# --- faults: the source under --snapshot ------------------------------
# Every file of the repository (path, size, mtime), and an end.
di1_repo() {  # OUT
    sshk "$gkey" "set -e; mount /dev/disk/by-uuid/$TUUID $TG
        (cd $TG/backotter/machines/$ID/repo && find . -type f -printf '%P %s %T@\n' | sort) && echo end; umount $TG" > "$1" 2> "$1.err"
}
di1_repo_same() {  # NAME: the repository as D's first look found it
    di1_repo "$R/bb5/repo-$1"
    if [[ $(tail -1 "$R/bb5/repo-$1") == end && $(grep -c '^snapshots/' "$R/bb5/repo-$1") -gt 0 ]] && cmp -s "$R/bb5/repo-D" "$R/bb5/repo-$1"; then
        ok "$1: nothing new in the repository ($(($(grep -c . "$R/bb5/repo-$1") - 1)) files, the same names, sizes and times)"
    else
        bad "$1: the repository's files before and after: $(diff "$R/bb5/repo-D" "$R/bb5/repo-$1" | grep '^[<>]' | head -4 | tr '\n' ';')$(tail -1 "$R/bb5/repo-$1.err")"
    fi
}
# FILES of the bundle in DIR replaced with bundle N's, each by a rename.
di1_replace() {  # N DIR FILE...
    local b=/root/di1-b$1 d=$2; shift 2
    sshk "$gkey" "set -e; for f in $*; do
        if [ \$f = SHA256SUMS ]; then install -m 644 $b/flat $d/\$f.dpkg-new; else install -m 755 $b/linux-amd64/\$f $d/\$f.dpkg-new; fi
        mv -f $d/\$f.dpkg-new $d/\$f; done; cd $d; sha256sum -c SHA256SUMS 2>/dev/null || true" > "$R/logs/di1-replace.txt" 2>&1
}

# $LOC as it is now, to FILE: its inode, what it holds, what an install left
# beside it, and the four files' sums (SHA256SUMS's own as "flat").
di1_loc() {  # FILE
    sshk "$gkey" "set -e; echo \"inode \$(stat -c %i $LOC)\"
        echo \"names \$(LC_ALL=C ls -A $LOC | tr '\n' ' ')\"
        echo \"beside \$(ls -A /usr/local/lib | grep -c '^\.backotter' || true)\"
        cd $LOC; sha256sum bko-backup bko-holt rustic-bko | sed 's/^/sum /'
        sed 's/^/flat /' SHA256SUMS; echo end" > "$1" 2>&1
}
di1_loc_is() {  # FILE N: bundle N's four files and nothing else, there or beside
    [[ $(tail -1 "$1") == end && $(sed -n 's/^inode //p' "$1") =~ ^[0-9]+$ ]] &&
        grep -qx 'names SHA256SUMS bko-backup bko-holt rustic-bko ' "$1" && grep -qx 'beside 0' "$1" &&
        cmp -s <(sed -n 's/^sum //p' "$1") "$R/bb5/di1-sums-$2" && cmp -s <(sed -n 's/^flat //p' "$1") "$R/bb5/di1-sums-$2"
}

# The second bundle's setup where the first is installed: it must replace the
# folder itself.  (During run C the watcher replaced it, so the first is put
# back: else setup finds its own bundle there and has nothing to do.)
di1_c_setup() {
    local a=$R/logs/di1-c-setup-before.txt b=$R/logs/di1-c-setup-after.txt i j said why=""
    di1_replace 1 "$LOC" SHA256SUMS bko-backup bko-holt rustic-bko; di1_loc "$a"
    di1_loc_is "$a" 1 || { bad "C-setup: the first bundle put back in $LOC: $(tr '\n' ';' < "$a" | cut -c1-600) $(tail -1 "$R/logs/di1-replace.txt")"; return 1; }
    BUN=$B2
    bb7_setup c2 || { bad "C-setup: the second bundle's setup after the run: $(bb7_said c2 | tail -3 | tr '\n' ' ')"; return 1; }
    di1_loc "$b"; said=$(bb7_said c2)
    i=$(sed -n 's/^inode //p' "$a") j=$(sed -n 's/^inode //p' "$b")
    [[ $said == *"installed the bundle (bko-backup, bko-holt, rustic-bko) in $LOC"* ]] || why+="it didn't say that it installed the bundle; "
    [[ $said != *"the bundle in $LOC is this one"* ]] || why+="it said that the bundle there was its own; "
    [[ $j =~ ^[0-9]+$ && $j != "$i" ]] || why+="$LOC is the same folder as before (inode $i, then ${j:-unknown}); "
    di1_loc_is "$b" 2 || why+="$LOC isn't the second bundle alone, or a folder is left beside it: $(tr '\n' ';' < "$b" | cut -c1-600); "
    [[ -z $why ]] || { bad "C-setup: the second bundle's setup, exit 0, over the first: $why"; return 1; }
    ok "C-setup: the second bundle's setup replaced the first's folder $LOC (inode $i, then $j; \"installed the bundle\"): the second's four files, nothing left beside it"
    di1_after_setup c2 "$LOC" 2 "$PKG"
}

di1_c() {  # the tarball's folder, replaced during a run
    BK=$LOC BUN=$B1
    bb7_answers c1 ', "recovery_key": false'
    bb7_setup c1 || { bad "setup c1: $(bb7_said c1 | tail -3 | tr '\n' ' ')"; return 1; }
    di1_after_setup c1 "$LOC" 1 "$PKG" || return 1
    bb7_answers c2 ', "recovery_key": false'
    di1_run C folder c2 || return 1
    di1_judge C 1 --second "$R/bb5/di1-sums-2" --setup
    # The new bundle's setup, now that no run has the lock.
    di1_c_setup || return 1
    di1_timer C-timer || return 1
    di1_judge C-timer 2
}

di1_d() {  # the package's folder, half replaced
    local id=$ID held
    # From the tarball to the package, as setup's own message says it.
    sshk "$gkey" "rm -rf $LOC /usr/local/sbin/bko-backup" && di1_package 1 || { bad "D: the first bundle in $PKG: $(tail -2 "$R/logs/di1-package.txt" | tr '\n' ' ')"; return 1; }
    BK=$PKG
    bb7_answers d ', "recovery_key": false'
    di1_setup d || { bad "setup d: $(bb7_said d | tail -3 | tr '\n' ' ')"; return 1; }
    di1_after_setup d "$PKG" 1 "$LOC" || return 1
    [[ $ID == "$id" ]] || { bad "setup d: install ID $ID, not the tarball's $id: the settings weren't kept"; return 1; }
    di1_repo "$R/bb5/repo-D"
    di1_replace 2 "$PKG" SHA256SUMS bko-backup
    if [[ $(grep -c ': OK$' "$R/logs/di1-replace.txt") == 1 && $(grep -c ': FAILED$' "$R/logs/di1-replace.txt") == 2 ]]; then
        ok "D: the bundle in $PKG half replaced: SHA256SUMS and bko-backup the second's, bko-holt and rustic-bko the first's"
    else
        bad "D: the bundle half replaced: $(tr '\n' ' ' < "$R/logs/di1-replace.txt")"; return 1
    fi
    # With a package manager's lock held.
    sshk "$gkey" 'rm -f /run/di1-lock.pid; setsid -f python3 -I /run/di1-lock.py > /run/di1-lock.log 2>&1 < /dev/null
        for i in $(seq 50); do [ -s /run/di1-lock.pid ] && break; sleep 0.2; done; [ -s /run/di1-lock.pid ] || { tail -n 1 /run/di1-lock.log; exit 1; }; cat /run/di1-lock.file' > "$R/logs/di1-lock.txt" 2>&1 ||
        { bad "D: a package manager's lock taken: $(tail -1 "$R/logs/di1-lock.txt")"; return 1; }
    held=$(tail -1 "$R/logs/di1-lock.txt")
    bb6_run D-locked
    # (By its name: /var/lib/rpm may be a link to rpm's folder.)
    bb6_want D-locked $? 4 busy "holds its lock [^ ]*/$(basename "$held") \(pid"
    if bb5_field D-locked text | grep -q "isn't the one installed"; then ok "D-locked: put off for the half-replaced bundle ($held held), which it names"
    else bad "D-locked: it doesn't name the bundle, so it may have been put off for the lock alone: $(bb5_field D-locked text | head -2 | tr '\n' ' ')"; fi
    di1_repo_same D-locked
    sshk "$gkey" 'p=$(cat /run/di1-lock.pid); kill $p; for i in $(seq 50); do [ -d /proc/$p ] || exit 0; sleep 0.2; done; exit 1' || { bad "D: the lock let go"; return 1; }
    # Without it.
    bb6_run D-unlocked
    bb6_want D-unlocked $? 1 bundle "isn't the one installed"
    di1_repo_same D-unlocked
    # The rest replaced: the upgrade has ended.
    di1_replace 2 "$PKG" bko-holt rustic-bko
    [[ $(grep -c ': OK$' "$R/logs/di1-replace.txt") == 3 ]] || { bad "D: the rest of the bundle replaced: $(tr '\n' ' ' < "$R/logs/di1-replace.txt")"; return 1; }
    di1_run D-whole none || return 1
    di1_judge D-whole 2
}

phase_faults() {
    say "== faults (DI1): the tarball's folder replaced during a run; a half-replaced package"
    mkdir -p "$R/bb5"
    rm -f "$R/bb5/target.qcow2"
    qemu-img create -q -f qcow2 "$R/bb5/target.qcow2" "${BB5_TARGET_GIB:-24}G"
    [[ -s $S/repo-password ]] || { head -c 24 /dev/urandom | base64 > "$S/repo-password"; chmod 600 "$S/repo-password"; }
    bb6_boot "$R/logs/faults-serial.log" --snapshot || { bad "faults: the source boots (no SSH)"; vm_down "$gkey"; return; }
    # What the live phase installed, removed: a machine without BackOtter.
    if ! sshk "$gkey" "systemctl disable --now bko-backup.timer >/dev/null 2>&1
            rm -rf $PKG /usr/sbin/bko-backup $LOC /usr/local/sbin/bko-backup /var/lib/backotter /var/cache/backotter /var/log/backotter /etc/systemd/system/bko-backup.service /etc/systemd/system/bko-backup.timer
            systemctl daemon-reload; [ ! -e $PKG ] && [ ! -e $LOC ] && [ ! -e /var/lib/backotter ]"; then
        bad "faults: the live phase's install removed"; vm_down "$gkey"; return
    fi
    di1_bundles faults && di1_ballast faults || { vm_down "$gkey"; return; }
    bb7_target || { bad "faults: the target ($(tail -2 "$R/logs/bb7-target.err" | tr '\n' ' '))"; vm_down "$gkey"; return; }
    di1_c && di1_d
    di1_selinux faults
    vm_down "$gkey"
    rm -f "$R/bb5/target.qcow2"
}
