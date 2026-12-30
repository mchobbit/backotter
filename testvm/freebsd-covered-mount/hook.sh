# shellcheck shell=bash disable=SC2154,SC2034  # ht1-bsd.sh's variables
# HT_BSD_HOOK of ht1-bsd.sh, for a FreeBSD source: a file system mounted by hand over one that
# fstab mounts through a link (docs/design/freebsd-covered-mount-test.md).  Read by ht1-bsd.sh
# before its first phase; it wraps four of its functions:
#
#   source_state    first prepares the source (in-guest.sh prep, logs/fcm-src.txt)
#   phase_backup    not run when that failed
#   mount_script    mounts B at /data, as the dump's own mounts say, where fstab has A: for the
#                   backup, so that it has at /data what a backup of the running system has, and
#                   for the verify's comparison of the restored files with it
#   restored_state  after its own checks of the restored system, as booted, looks at both file
#                   systems there and mounts B by hand, as in the source, so that the dumps are
#                   of the same state (in-guest.sh look, logs/fcm-dst.txt)
[[ $PLAT == freebsd && $n == 2 ]] || { echo "hook.sh: a FreeBSD guest with a second disk (fcm.sh guest)" >&2; return 1; }
FCM=$(dirname "$HT_BSD_HOOK") FCM_BROKEN=""
for f in source_state phase_backup mount_script restored_state; do
    [[ $(declare -f "$f") == "$f ()"* ]] || { echo "hook.sh: ht1-bsd.sh has no $f" >&2; return 1; }
    eval "fcm_plain_$(declare -f "$f")"
done

# WORD FILE: in-guest.sh WORD in the guest, its output in FILE; 1: it failed (FCM_WHY).
fcm_guest() {
    FCM_WHY=""
    if ! ask "$gkey" "set -- $1
$(cat "$FCM/in-guest.sh")" "$2"; then FCM_WHY=$ASK_WHY
    elif [[ $ASK_RC != 0 || $(tail -n 1 "$2") != END ]]; then FCM_WHY="exit $ASK_RC: $(tail -n 1 "$2")"; fi
    [[ -z $FCM_WHY ]]
}
source_state() {
    if fcm_guest prep "$R/logs/fcm-src.txt"; then ok "source prepared: B mounted by hand over A at /data"
    else FCM_BROKEN=1; harness "preparing the source: $FCM_WHY (logs/fcm-src.txt)"; fi
    fcm_plain_source_state
}
phase_backup() {
    [[ -z $FCM_BROKEN ]] || { BACKUP_STATE=failed; say "note: backup not run: the source wasn't prepared"; return; }
    fcm_plain_phase_backup
}
mount_script() {  # LAYOUT FIRST MP
    python3 -I "$FCM/as-mounted.py" "$1" >"$R/dumps/fcm-as-mounted.json" || return 1
    fcm_plain_mount_script "$R/dumps/fcm-as-mounted.json" "$2" "$3"
}
restored_state() {
    fcm_plain_restored_state
    if fcm_guest look "$R/logs/fcm-dst.txt"; then ok "both file systems of the restored system read, B mounted by hand again"
    else bad "reading both file systems of the restored system: $FCM_WHY (logs/fcm-dst.txt)"; fi
}
