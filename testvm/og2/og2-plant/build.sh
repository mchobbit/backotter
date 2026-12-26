#!/bin/sh
# Cross-build og2-plant (OtterGrind2 S3's planter, docs/design/ottergrind2.md §4.3, §7.2) for
# the guests' OSes, offline: CGO off, no -race, golang.org/x/sys from og2's own fetch (§7.3 step
# 3: `go mod download` in this dir on Chopin into /bkoscratch/og2/cache/gomod, rsynced to the
# grind hosts; that fetch also writes go.sum, committed with it).  No PATH lookup of a planter
# afterwards: og2lib/guestrt.py takes OUTDIR/GOOS/og2-plant by its absolute path.
#
# Usage: build.sh OUTDIR [GOOS...]    (default: linux freebsd netbsd openbsd dragonfly illumos)
# Env: GO (default: go on PATH), OG2_GOMODCACHE (/bkoscratch/og2/cache/gomod), OG2_GOCACHE
# (/bkoscratch/og2/cache/gobuild).  Exit 0 all built, 1 one failed (its output on stderr).
set -u
[ $# -ge 1 ] || { sed -n '2,12p' "$0" >&2; exit 2; }
out=$1; shift
mkdir -p "$out" && out=$(cd "$out" && pwd) || exit 1
[ $# -gt 0 ] || set -- linux freebsd netbsd openbsd dragonfly illumos
here=$(cd "$(dirname "$0")" && pwd)
GO=${GO:-go}
export CGO_ENABLED=0 GOARCH=amd64 GOPROXY=off GOSUMDB=off GOFLAGS=-mod=mod GOTOOLCHAIN=local
export GOMODCACHE=${OG2_GOMODCACHE:-/bkoscratch/og2/cache/gomod}
export GOCACHE=${OG2_GOCACHE:-/bkoscratch/og2/cache/gobuild}
# A copy of the sources: a build with no go.sum yet writes one (from the module cache), never
# into the checkout.
src=$out/.src
rm -rf "$src" && mkdir -p "$src" && cp "$here"/*.go "$here"/go.mod "$src"/ || exit 1
[ -f "$here/go.sum" ] && cp "$here/go.sum" "$src"/
status=0
for os in "$@"; do
    mkdir -p "$out/$os"
    if (cd "$src" && GOOS=$os "$GO" build -trimpath -ldflags=-s -o "$out/$os/og2-plant.part" .); then
        mv "$out/$os/og2-plant.part" "$out/$os/og2-plant"
    else
        echo "og2-plant: the $os build failed" >&2
        rm -f "$out/$os/og2-plant.part"
        status=1
    fi
done
exit $status
