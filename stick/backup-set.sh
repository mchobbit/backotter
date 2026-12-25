# backup-set.sh: what a whole backup-bin set is (docs/design/bko-backup.md,
# decision 4 and BB13).  Sourced (bash) by stick/img-refresh-backup.sh, which
# writes the set, and stick/backup-tarball.sh; testvm/promote-bins.sh sends it
# to the source host with its own script.  img_round.py's backup_check is the
# same rule for the image round's plan, with the commits' ancestry, which
# needs the repository.
#
#   backup_set_lines SET ARCH
#       SET/SHA256SUMS' lines for ARCH (linux-amd64 or linux-arm64).  Fails,
#       and says why on stderr, unless they are bko-backup's, bko-holt's and
#       rustic-bko's, once each.  It reads no program.
#   backup_set_check SET [HOLT_BIN BKO_BIN]
#       0 when SET is one round's sealed bundle: for each linux-ARCH/ in it,
#       those three lines, COMMIT, HOLT_COMMIT, rustic-commit and VERSION;
#       for linux-arm64 its own SHA256SUMS, the same three sums under plain
#       names (an arm64 host gets that folder alone, and bko-backup setup
#       reads it there); the same COMMIT, HOLT_COMMIT, rustic-bko revision
#       and VERSION in both architectures; and, given HOLT_BIN and BKO_BIN,
#       bko-holt and rustic-bko the very ones there now (one of them missing
#       there refuses too: the set they came from was replaced).  A set with
#       one architecture alone passes, and says so on stderr.  4 when SET has
#       no linux-ARCH/ at all; 1 otherwise, each reason on stderr.  The
#       programs' own sums are the caller's to check (sha256sum -c).
# shellcheck shell=bash
BACKUP_SET_AGAIN="rerun stick/img-refresh-backup.sh"

backup_set_lines() {
    local names
    names=$(awk -v d="$2/" 'index($2, d) == 1 { print substr($2, length(d) + 1) }' "$1/SHA256SUMS" 2>/dev/null | LC_ALL=C sort | tr '\n' ' ')
    [ "$names" = "bko-backup bko-holt rustic-bko " ] || {
        echo "$1/SHA256SUMS names ${names:-nothing }for $2, not bko-backup, bko-holt and rustic-bko ($BACKUP_SET_AGAIN)" >&2; return 1; }
    awk -v d="$2/" 'index($2, d) == 1' "$1/SHA256SUMS"
}

# A rustic-commit FILE's revision: rustic's commit, and rustic_core's when it is named.
backup_set_rustic() {
    awk 'NR == 1 { r = $1 } $1 == "rustic_core" { c = " " $2 } END { if (r ~ /^[0-9a-f]+$/ && length(r) == 40) print r c }' "$1" 2>/dev/null
}

backup_set_check() {
    local set_=$1 holt=${2:-} bko=${3:-} a p n f s w v lines own bad=0 seen="" first=""
    # shellcheck disable=SC2034  # (read through eval)
    local was_COMMIT="" was_HOLT_COMMIT="" was_rustic_commit="" was_VERSION=""
    for a in linux-amd64 linux-arm64; do
        [ -d "$set_/$a" ] || continue
        [ -f "$set_/SHA256SUMS" ] || { echo "$set_ has $a and no SHA256SUMS (a refresh cut short: $BACKUP_SET_AGAIN)" >&2; return 1; }
        seen="$seen $a" p=$a
        [ "$a" != linux-amd64 ] || p=linux
        lines=$(backup_set_lines "$set_" "$a") || { bad=1; continue; }
        if [ "$a" = linux-arm64 ]; then
            own=$(awk '{ n = $2; sub(/^\*?(\.\/)?/, "", n); print $1 "  linux-arm64/" n }' "$set_/$a/SHA256SUMS" 2>/dev/null | LC_ALL=C sort)
            [ "$own" = "$(printf '%s\n' "$lines" | LC_ALL=C sort)" ] ||
                { echo "$set_/$a/SHA256SUMS isn't $set_/SHA256SUMS' three lines for it ($BACKUP_SET_AGAIN)" >&2; bad=1; }
        fi
        for n in COMMIT HOLT_COMMIT rustic-commit VERSION; do
            f=$set_/$a/$n
            case $n in
                *COMMIT) v=$(grep -xE '[0-9a-f]{40}' "$f" 2>/dev/null) ;;
                rustic-commit) v=$(backup_set_rustic "$f") ;;
                *) v=$(grep -xE '[0-9][0-9A-Za-z.+-]*' "$f" 2>/dev/null) ;;
            esac
            [ -n "$v" ] || { echo "$set_/$a has no $n ($BACKUP_SET_AGAIN)" >&2; bad=1; continue; }
            if [ -z "$first" ] || [ "$first" = "$a" ]; then
                first=$a; eval "was_${n//-/_}=\$v"
            else
                eval "w=\$was_${n//-/_}"
                [ -z "$w" ] || [ "$w" = "$v" ] ||
                    { echo "$set_: $first's $n is $w, $a's $v: two rounds' bundles in one set ($BACKUP_SET_AGAIN for both)" >&2; bad=1; }
            fi
        done
        [ -n "$holt$bko" ] || continue
        for f in "$holt/$p/bko-holt" "$bko/$p/rustic-bko"; do
            n=${f##*/}
            [ -f "$f" ] || { echo "no $f to check $set_/$a/$n by: the set it came from was replaced since (refresh that set, then $BACKUP_SET_AGAIN)" >&2; bad=1; continue; }
            s=$(sha256sum "$f" | cut -d' ' -f1)
            w=$(printf '%s\n' "$lines" | awk -v f="$a/$n" '$2 == f { print $1 }')
            [ "$s" = "$w" ] || { echo "$set_/$a/$n isn't $f's (another round's: $BACKUP_SET_AGAIN)" >&2; bad=1; }
        done
    done
    [ -n "$seen" ] || return 4
    case $seen in " linux-amd64 linux-arm64") ;; *) echo "note: $set_ has$seen alone" >&2 ;; esac
    return $bad
}
