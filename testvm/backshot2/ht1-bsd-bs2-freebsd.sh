# BackShot2's case mode in ht1-bsd.sh (HT_VARIANT=bs2) for FreeBSD's, GhostBSD's and HardenedBSD's guests: what
# the four BSDs share is in bs2-bsd.sh (docs/design/bs2-all.md, "A4's tiers 1 and 2, built").
# shellcheck source=bs2-bsd.sh
. "$T/backshot2/bs2-bsd.sh" || { echo "ht1-bsd: no $T/backshot2/bs2-bsd.sh" >&2; exit 2; }
