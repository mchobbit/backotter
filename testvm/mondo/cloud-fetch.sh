#!/usr/bin/env bash
# Downloads one image of clouds.tsv into DIR, over https and only from the hosts that the
# table names, and holds it against the maker's own checksum:
#
#   cloud-fetch.sh NAME DIR
#
# It ends by saying the image's SHA-256, for the table.  A server that sends it on to a
# host that isn't in the table ends it: whether that one is the maker's too is for a
# person to say, who then adds it there.  The list of checksums never comes from anywhere
# but the host in its address.
set -eu -o pipefail
[ $# = 2 ] || { sed -n '2,/^set /s/^# \{0,1\}//p' "$0" >&2; exit 2; }
IFS=$'\t' read -r _ image sums hosts pin < <(grep "^$1"$'\t' "$(dirname "$0")/clouds.tsv") || { echo "$1 isn't in clouds.tsv" >&2; exit 2; }
cd "$2"; f=${image##*/}

# get URL FILE HOSTS
get() {
    local url=$1 to said code
    for _ in 1 2 3 4; do
        to=${url#https://}; to=${to%%/*}
        [[ $url == https://* && ",$3," == *",$to,"* ]] || { echo "not from the hosts in the table ($3): $url" >&2; return 1; }
        said=$(curl -sS --proto '=https' --max-redirs 0 --connect-timeout 30 -o "$2" -w '%{http_code} %{redirect_url}' "$url") || return 1
        code=${said%% *}
        case $code in 200) return ;; 30[12378]) url=${said#* } ;; *) echo "$url: $code" >&2; return 1 ;; esac
    done
    echo "sent on too often: $image" >&2; return 1
}
to=${sums#https://}; get "$sums" "$f.sums" "${to%%/*}"
# "HASH  NAME", or as Rocky has it "SHA256 (NAME) = HASH".
hash=$(awk -v f="$f" '$2 == f || $2 == "*" f {print $1} $2 == "(" f ")" && $3 == "=" {print $4}' "$f.sums")
case $hash in *[!0-9a-f]*) hash="" ;; esac
case ${#hash} in 64) sum=sha256sum ;; 128) sum=sha512sum ;; *) echo "no checksum of $f in $sums" >&2; exit 1 ;; esac
[ -f "$f" ] || { get "$image" "$f.part" "$hosts" && mv "$f.part" "$f"; } || exit 1
echo "$hash  $f" | "$sum" -c || exit 1
now=$(sha256sum "$f" | cut -d' ' -f1); echo "$1: SHA-256 $now"
[ "$pin" = - ] && echo "put it into clouds.tsv" || [ "$pin" = "$now" ] || { echo "clouds.tsv has another: $pin" >&2; exit 1; }
