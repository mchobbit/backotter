#!/bin/bash
# Makes the fixtures beside it with the real programs.  See README.
# usage: AFIO=/path/to/afio STAR=/path/to/star make.sh
# It runs itself again in a user namespace, for files of other owners.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
AFIO=${AFIO:-$(command -v afio)}
STAR=${STAR:-$(command -v star)}
export AFIO STAR TZ=UTC
if [ "${1:-}" != inside ]; then
  exec unshare -Urm --map-auto "$here/make.sh" inside
fi
umask 022
mount -t tmpfs -o mode=755 none /mnt
mkdir /mnt/t /mnt/work
cd /mnt/t

# afio: Mondo gives absolute names, which afio stores without the slash.
# Relative ones are stored the same, so no root is needed here.
mkdir -p a/dir
printf 'hello\n' > a/small
seq 1 4000 > a/text
printf 'stored, though it ends in .z\n' > a/x.z
head -c 5000 /dev/zero | tr '\0' 'g' > a/y.gz
: > a/empty
printf 'linked' > a/h1; ln a/h1 a/h2; ln a/h1 a/h3
: > a/e1; ln a/e1 a/e2
ln -s /nonexistent/x a/abs; ln -s ../../up a/up
ln -s same a/s1; ln a/s1 a/s2
mkfifo a/fifo
python3 -c 'import socket; socket.socket(socket.AF_UNIX).bind("a/sock")'
printf 'odd\n' > $'a/tab\there \xff'
printf 'old\n' > a/1960
printf 'late\n' > a/2050
printf 'su\n' > a/setuid
chown 1:4 a/setuid a/text; chmod 4755 a/setuid; chmod 1777 a/dir
chown -h 3:3 a/abs
find a -exec touch -h -d '2020-02-03 04:05:06.789' {} +
touch -d '1960-01-02 03:04:05' a/1960
touch -d '2050-01-02 03:04:05' a/2050
# h3 is left out: a name in another set.
find . -mindepth 0 | sed 's,^\./,,' | grep -av 'a/h3' | LC_ALL=C sort > ../work/afio.list
mkdir -p "$here/afio"
for p in gzip:gz bzip2:bz2 lzma:lzma xz:xz; do
  "$AFIO" -o -b 5120 -M 16m -Z -P "${p%:*}" -G 3 -T 3k "$here/afio/tree.afio.${p#*:}" < ../work/afio.list
done
"$AFIO" -o -b 5120 "$here/afio/tree.afio.none" < ../work/afio.list

# A file that got smaller between afio's two passes over it: the first
# gives the size, the second the data.
cat > ../work/shrinks <<'END'
#!/bin/sh
gzip -c
if [ ! -e /mnt/work/second ]; then : > /mnt/work/second; head -c 40 /dev/zero; fi
END
chmod +x ../work/shrinks
echo a/text | "$AFIO" -o -b 5120 -M 1k -Z -P /mnt/work/shrinks -T 3k "$here/afio/zero-tail.afio.gz" 2>/dev/null || true

# A real file with the trailer's name, at the top.
printf 'not the end\n' > 'TRAILER!!!'; printf 'after\n' > z
touch -d '2020-02-03 04:05:06' 'TRAILER!!!' z
printf '%s\n' 'TRAILER!!!' z | "$AFIO" -o -b 5120 "$here/afio/fake-trailer.afio.none"

# star.  -xattr-linux is what star 1.6 calls Mondo's -xattr.
rm -rf /mnt/t/*
mkdir -p s/dir
printf 'hello\n' > s/small
truncate -s 1M s/hole-both; printf 'data' | dd of=s/hole-both bs=4096 seek=73 conv=notrunc status=none
truncate -s 5000000 s/all-hole
truncate -s 65536 s/no-end-hole; printf '12345' >> s/no-end-hole
for i in $(seq 0 49); do printf 'r%02d' "$i" | dd of=s/regions bs=4096 seek=$((i * 3)) conv=notrunc status=none; done
long=$(printf 'd%.0s' $(seq 60))
mkdir -p "s/$long/$long"
printf 'split\n' > "s/$long/$long/file"
name=$(printf 'n%.0s' $(seq 150))
printf 'long\n' > "s/$name"
ln -s "/$long/$long/$long" s/long-link
ln "s/$name" s/long-hard
printf 'linked' > s/h1; ln s/h1 s/h2
ln -s target s/l1; ln s/l1 s/l2
mkfifo s/fifo
printf 'x\n' > 's/café'
printf 'y\n' > $'s/bad\xffx'
printf 'z\n' > "s/$name-é"
printf 'early\n' > "s/é-$name"
printf 'before 1970\n' > s/old
printf 'attributes\n' > s/attrs
setfattr -n user.nl -v 0x0a003d0a s/attrs
setfattr -n user.empty s/attrs
setfattr -n user.a=b -v q s/attrs
printf 'acl\n' > s/acl
setfacl -m u:daemon:rwx,g:adm:r--,u:4001:r--,m::r-x s/acl
setfacl -d -m u:daemon:rwx,g:4002:r-x s/dir
chown 1:4 s/small; chmod 2755 s/small
find s -exec touch -h -d '2020-02-03 04:05:06.123456789' {} +
touch -d '1969-12-31 23:59:58.5' s/old
find "$PWD/s" | LC_ALL=C sort > ../work/star.list
mkdir -p "$here/star"
# In the C locale star complains of the names, and that is its status.
make() { "$STAR" H=exustar "list=$1" -c -sparse -acl -xattr-linux "file=$2" "${@:3}" 2>/dev/null || true; }
export LC_ALL=C.UTF-8
# Mondo's -G: the name says gzip, star packs with bzip2.
make ../work/star.list "$here/star/tree.star.gz" -bz
cp ../work/star.list "$here/star/tree.list"
grep -a -e nn -e caf -e bad -e 'small$' ../work/star.list > "$here/star/c-locale.list"
LC_ALL=C make "$here/star/c-locale.list" "$here/star/c-locale.star.none"

# The lists, for names and values with every escape.
rm -rf /mnt/t/*
mkdir -p l/d
p=$'l/back\\slash nl\n cr\r tab\t \xff'
printf x > "$p"; printf x > l/plain; printf x > l/caps
setfattr -n user.x -v 0x00ff "$p"
setfattr -n $'user.a=b\\c\nd' -v 0x01 l/plain
setfattr -n user.empty l/plain
setfacl -m u:daemon:rwx,g:4002:r--,m::r-- "$p"
setfacl -d -m g:adm:r-x l/d
chmod 7755 l/d
ln -s plain l/link
mkdir -p "$here/lists"
export LC_ALL=C.UTF-8
each() { for f in l "$p" l/plain l/caps l/link l/d; do "$@" "/mnt/t/$f" 2>/dev/null; done; }
each getfattr --en=hex -m - -h -d > "$here/lists/xattr"
each getfattr --en=text -m - -h -d > "$here/lists/xattr-text"
each getfattr --en=base64 -m - -h -d > "$here/lists/xattr-base64"
each getfacl --all-effective -P > "$here/lists/acl"
