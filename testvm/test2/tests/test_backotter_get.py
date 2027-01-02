"""stick/backotter-get.sh, the script behind https://kotter.dev/sh (docs/design/distribution.md, "The script").

Each case runs the script in a small world of its own: a folder with copies of the programs it needs, entered with a
user, mount and process namespace and chroot. There uid 0 is the test's own user, so nothing outside can be changed.
Files come from testvm/release-server.py on 127.0.0.1. The shell is dash, bash (as sh) or busybox's sh; busybox's world
has busybox's tools too. Stand-ins (small shell scripts) take the place of sudo, id, the package managers, systemctl,
sync and BackOtter's three programs; the packages' own scripts are the real ones. What a stand-in can't show: that root
and the user are truly apart (one uid here), real packages, and real signatures.

Off Linux, or where no such namespace can be made, only the script's form is tested.
"""

import concurrent.futures
import contextlib
import fcntl
import hashlib
import importlib.util
import io
import os
import re
import select
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import traceback
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
WT = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
SCRIPT = os.path.join(WT, "stick", "backotter-get.sh")
# The system's own programs come first: a stand-in earlier on the caller's PATH (Claude Code puts a script named rm there)
# needs what the small world doesn't have.
PATHS = os.pathsep.join(["/usr/bin", "/bin", "/usr/sbin", "/sbin", *filter(None, [os.environ.get("PATH")])])
SHELLS = [n for n in ("dash", "bash", "busybox") if shutil.which(n, path=PATHS)]
JOBS = int(os.environ.get("GET_TEST_JOBS") or os.cpu_count() or 2)

P, T = "/usr/libexec/backotter", "/usr/local/lib/backotter"
CACHE = "/var/cache/backotter/images"
SERVICE = "/etc/systemd/system/bko-backup.service"
TIMER = "/etc/systemd/system/bko-backup.timer"
WANTS = "/etc/systemd/system/timers.target.wants/bko-backup.timer"
CRON = "/etc/cron.d/bko-backup"
STATE = "/var/lib/backotter"
RUN_LOCK = "/run/backotter/bko-backup.lock"
D = "/home/u/.cache/backotter"
OFF = "daily backups are OFF"
CURL = "curl -fsSL https://kotter.dev/sh | sh"
KEY_FILE = "/usr/share/backotter/backotter-packages.asc"
SOURCES = {"deb": "/etc/apt/sources.list.d/backotter.sources", "dnf": "/etc/yum.repos.d/backotter.repo",
           "zypper": "/etc/zypp/repos.d/backotter.repo"}
KEY = "aaaa1111-10 BackOtter packages\n"   # a key as the stand-in of rpm lists it, and as KEY_FILE has it


def rd(path, mode="r"):
    with open(path, mode) as f:
        return f.read()


def sha(data):
    return hashlib.sha256(data).hexdigest()


TEXT = rd(SCRIPT)
_spec = importlib.util.spec_from_file_location("release_server", os.path.join(WT, "testvm", "release-server.py"))
server = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(server)


def shell_argv(shell, path=None):
    """The words that start SHELL (bash under the name sh)."""
    return [path or shutil.which(shell, path=PATHS)], {"dash": ["dash"], "bash": ["sh"], "busybox": ["busybox", "sh"]}[shell]


def with_lines(lines):
    """The site's script: LINES in its block."""
    head, mark, tail = TEXT.partition("    cat <<'END_RELEASE'\n")
    assert mark and tail.startswith("END_RELEASE\n")
    return head + mark + lines + tail


def root_text():
    """What root's shell gets."""
    return subprocess.run(["/bin/sh"], input=TEXT.rsplit("\n", 2)[0] + "\nroot_code\n", text=True, check=True,
                          capture_output=True).stdout


def both(jobs, work):
    """WORK(job) for each of JOBS, side by side: what each gave.  All failures are counted, and the first three shown."""
    jobs, wrong = list(jobs), []

    def one(job):
        try:
            return work(job)
        except Exception as e:
            wrong.append((job, "".join(traceback.format_exception(e)) if not isinstance(e, AssertionError) else str(e)))

    with concurrent.futures.ThreadPoolExecutor(JOBS) as pool:
        out = list(pool.map(one, jobs))
    if wrong:
        raise AssertionError(f"{len(wrong)} of {len(jobs)} failed: {[j for j, _ in wrong]}\n" +
                             "\n".join(f"== {j}\n{text}" for j, text in wrong[:3]))
    return out


# ---- Stand-ins ----

LOG = 'log() { echo "$*" >>/world/calls; }\n'
STANDINS = {
    "id": '[ -n "${ROOTED-}" ] && echo 0 || cat /world/uid\n',
    # The user's files are root's too here, so "of uid 1000" is asked as "of 0".  Another's are nobody's.
    "find": 'n=$#; last=""; while [ $n -gt 0 ]; do a=$1; shift; [ "$last" != -user ] || [ "$a" != 1000 ] || a=0\n'
            'last=$a; set -- "$@" "$a"; n=$((n - 1)); done; exec /tools/find "$@"\n',
    "uname": 'case $1 in -s) cat /world/uname-s ;; -m) cat /world/uname-m ;; esac\n',
    "sync": "exit 0\n",
    "systemd-detect-virt": 'cat /world/virt; [ "$(cat /world/virt)" != none ]\n',
    "systemctl": LOG + 'log "systemctl $*"\ncase $* in is-enabled*) cat /world/enabled ;; esac\n',
}
AS_ROOT = LOG + ('log "NAME $1"\n[ ! -e /world/refuse ] || { echo "NAME: you may not" >&2; exit 1; }\n'
                 'export ROOTED=1\nexec "$@"\n')

# The packages' database: /world/db/versions (a line for each that rpm lists) and /world/db/status (dpkg's word).
DB = LOG + 'V=/world/db/versions S=/world/db/status K=/world/db/keys\n'
PACKAGE_TOOLS = {
    "deb": {
        "dpkg": DB + 'cat /world/dpkg-arch\n',
        "dpkg-query": DB + 'case $* in "-W dpkg") exit 0 ;; esac\n[ -s $S ] || { echo "no packages found" >&2; exit 1; }\n'
                           'case $* in *Status-Status*) echo "$(cat $S)" ;; *Version*) cat $V ;; esac\n',
        "apt-get": DB + 'log "apt-get umask=$(umask) $*"\n[ "$DEBIAN_FRONTEND" = noninteractive ] || exit 100\ncase $* in\n'
                        '"-y -o APT::Sandbox::User=root -o DPkg::Lock::Timeout=600 --reinstall --allow-downgrades install /"*)\n'
                        '    for f; do :; done; . /world/put ;;\n'
                        '"-y -o DPkg::Lock::Timeout=600 remove backotter") . /world/drop ;;\n'
                        '*) echo "apt-get: not these options" >&2; exit 100 ;; esac\n',
    },
    "rpm": {
        # It lists, takes out and takes in keys.  /world/rpm-e-fails: as an rpm that no longer has that way.
        "rpm": DB + 'case $* in "-q rpm") exit 0 ;;\n'
                    '*PACKAGER*gpg-pubkey) [ -s $K ] || { echo "package gpg-pubkey is not installed"; exit 1; }; cat $K; exit ;;\n'
                    '"-e --allmatches gpg-pubkey-"*) log "rpm $*"; echo "rpm: an old way" >&2; [ ! -e /world/rpm-e-fails ] || exit 1\n'
                    '    grep -v "^${3#gpg-pubkey-} " $K >/world/keys.new; mv /world/keys.new $K; exit 0 ;;\n'
                    '"--import /"*) log "rpm umask=$(umask) $*"; [ ! -e /world/no-import ] || { echo "rpm: no import" >&2; exit 1; }\n'
                    '    grep "^[0-9a-f]*-" "$2" | sort -u - $K >/world/keys.new; mv /world/keys.new $K; exit ;;\nesac\n[ -s $V ] || { echo "package backotter is not installed"; exit 1; }\n'
                    'case $* in *--qf*) cat $V ;; *) sed "s/^/backotter-/" $V ;; esac\n',
        "rpmkeys": DB + 'log "rpmkeys $*"\n[ "$1" = --delete ] && [ ! -e /world/no-delete ] || { echo "rpmkeys: it stays" >&2; exit 1; }\n'
                        'grep -v "^$2-" $K >/world/keys.new; mv /world/keys.new $K\n',
        "rpm2cpio": 'exec tar -xOf "$1" key\n',
        "cpio": f'[ "$*" = "-i --quiet --to-stdout *{KEY_FILE}" ] && exec cat\nexit 1\n',
        # As the real ones: a wrong word for the version that is there changes nothing or fails.
        "dnf": DB + 'log "dnf umask=$(umask) $*"\nhave=$(sort -V $V | tail -n 1)\nfor f; do :; done\ncase $* in\n'
                    '"-y --disablerepo=* --enablerepo=backotter --setopt=backotter.skip_if_unavailable=0 makecache") exit "$(cat /world/refresh-status)" ;;\n'
                    '"-y --disablerepo=* install /"*) new=$(tar -xOf "$f" version)\n'
                    '    [ "$(printf "%s\\n" "$have" "$new" | sort -V | tail -n 1)" = "$new" ] && [ "$new" != "$have" ] || { echo "Nothing to do."; exit 0; }; . /world/put ;;\n'
                    '"-y --disablerepo=* reinstall /"*) [ "$(tar -xOf "$f" version)" = "$have" ] || exit 1; . /world/put ;;\n'
                    '"-y --disablerepo=* downgrade /"*) [ -n "$have" ] || exit 1; . /world/put ;;\n'
                    '"-y remove backotter") . /world/drop ;;\n*) echo "dnf: not these options" >&2; exit 1 ;; esac\n',
        "zypper": DB + 'log "zypper umask=$(umask) $*"\nhave=$(sort -V $V | tail -n 1)\nfor f; do :; done\n'
                       'i="--non-interactive --no-gpg-checks --no-refresh --no-remote install"\ncase $* in\n'
                       '"--non-interactive refresh backotter") exit "$(cat /world/refresh-status)" ;;\n'
                       '"$i /"*) new=$(tar -xOf "$f" version)\n'
                       '    [ "$(printf "%s\\n" "$have" "$new" | sort -V | tail -n 1)" = "$new" ] && [ "$new" != "$have" ] || { echo "Nothing to do."; exit 0; }; . /world/put ;;\n'
                       '"$i -f /"*) [ "$(tar -xOf "$f" version)" = "$have" ] || exit 1; . /world/put ;;\n'
                       '"$i --oldpackage /"*) . /world/put ;;\n'
                       '"--non-interactive remove backotter") . /world/drop ;;\n*) echo "zypper: not these options" >&2; exit 1 ;; esac\n',
    },
}
# The package's files, one by one as dpkg and rpm put them; then its script, which is DI2's own.
PUT = r"""new=$(tar -xOf "$f" version) old=$(sort -V $V | tail -n 1)
if [ -e /world/strict ] && ! grep -qxF "$(tar -xOf "$f" key | sed 1d)" $K; then echo "its key isn't known" >&2; exit 1; fi
rm -rf /world/unpacked; mkdir /world/unpacked; tar -C /world/unpacked -xf "$f" || exit 1
[ -e /world/rpm ] || { echo half-installed >$S; echo "$new" >$V; }
mkdir -p /usr/libexec/backotter
for n in bko-backup bko-holt rustic-bko SHA256SUMS backotter-get; do
    cp /world/unpacked/$n /usr/libexec/backotter/$n.new && mv /usr/libexec/backotter/$n.new /usr/libexec/backotter/$n || exit 1
done
ln -sfn ../libexec/backotter/bko-backup /usr/sbin/bko-backup
ln -sfn ../libexec/backotter/backotter-get /usr/bin/backotter-get
mkdir -p /usr/share/backotter; cp /world/unpacked/key /usr/share/backotter/backotter-packages.asc
if [ -e /world/rpm ]; then   # (it lists a package once its files are there, and the old one until the end)
    [ "$old" = "$new" ] || echo "$new" >>$V; [ -n "$old" ] && n=2 || n=1; sh /world/postinst $n; echo "$new" >$V
else echo unpacked >$S; sh /world/postinst configure "$old"; echo installed >$S; fi
rm -rf /world/unpacked
"""
DROP = r"""if [ -e /world/rpm ]; then sh /world/prerm 0 || exit 1; else sh /world/prerm remove || exit 100; echo half-installed >$S; fi
(cd /usr/libexec/backotter && rm -f bko-backup bko-holt rustic-bko SHA256SUMS backotter-get; rmdir /usr/libexec/backotter) 2>/dev/null
rm -f /usr/sbin/bko-backup /usr/bin/backotter-get /usr/share/backotter/backotter-packages.asc
rmdir /usr/share/backotter 2>/dev/null
: >$V; : >$S
"""

SERVICE_TEXT = "# Written by bko-backup setup\n[Service]\nType=oneshot\nExecStart=/usr/bin/env {exe} run\nNice=10\n"
CRON_TEXT = "# Written by bko-backup setup\nSHELL=/bin/sh\n5 3 * * * root {exe} run 2>&1 | logger -t bko-backup\n"

# bko-backup: its exits and words as backup/src has them; a signature is "KEY SUM-OF-THE-LIST".
BKO_BACKUP = LOG + r"""V=@V@
older='' list=''
case $1 in
--version) echo "bko-backup $V" ;;
--help)
    echo "usage: bko-backup stick"
    [ -e /world/no-stick-write ] || echo "       bko-backup stick write IMAGE"
    ;;
stick)
    log "$0 umask=$(umask) $*"
    [ -t 0 ] && echo "STICK HAS THE TERMINAL"
    [ ! -e /world/stick-waits ] || { trap : INT; echo "Type ERASE"; sleep 60; echo "the stick stopped"; exit 1; }
    exit "$(cat /world/stick-status)"
    ;;
verify-release)
    log "$0 umask=$(umask) $*"
    shift
    for a; do case $a in --older) older=1 ;; --list) list=1 ;; *) break ;; esac; shift; done
    [ ! -e /world/verify-status ] || exit "$(cat /world/verify-status)"
    [ ! -e /world/verify-busy ] || case $* in *.img) exit 4 ;; esac
    m=$1; shift
    case $m$* in *..* | /*) echo "not_closed: $m" >&2; exit 3 ;; esac
    ok=''
    for k in $(cat /world/keys); do [ "$(cat "$m.minisig")" != "$k $(sha256sum <"$m")" ] || ok=1; done
    [ -n "$ok" ] || { echo "$m isn't signed with BackOtter's release keys" >&2; exit 1; }
    read -r w n v r <"$m"
    seen=$(cat /var/lib/backotter/release-seen 2>/dev/null)
    if [ -z "$older" ] && { [ "$n" -lt "${seen:-0}" ] || [ "$(printf '%s\n' "$v" "$V" | sort -V | head -n 1)" != "$V" ]; }; then
        echo "an old release was offered as the newest. Nothing was accepted." >&2; exit 3
    fi
    [ "$n" -le "${seen:-0}" ] || { mkdir -p /var/lib/backotter; echo "$n" >/var/lib/backotter/release-seen; }
    for f; do
        set -- $(grep " ${f##*/} " "$m")
        [ "$(wc -c <"$f" | tr -d ' ') $(sha256sum <"$f")" = "$6 $7  -" ] || { echo "${f##*/} isn't the released file" >&2; exit 1; }
    done
    [ -z "$list" ] || cat "$m"
    ;;
install)
    log "$0 umask=$(umask) $*"
    [ ! -e /world/install-status ] || exit "$(cat /world/install-status)"
    d=/usr/local/lib/backotter n=/usr/local/lib/.backotter.new here=$(cd "${0%/*}" && pwd)
    ! [ -e /usr/libexec/backotter/bko-backup ] || [ "$2" = --switch ] || { echo package_installed >&2; exit 3; }
    mkdir -p /usr/local/lib /usr/local/sbin /usr/local/bin
    if [ "$here" != $d ]; then
        rm -rf $n; mkdir $n || exit 1
        for x in bko-backup bko-holt rustic-bko backotter-get; do cp "$here/$x" $n/$x || exit 1; done
        sed "s|linux-[a-z0-9]*/||" "$here/../SHA256SUMS" >$n/SHA256SUMS
        if [ -e $d ]; then /real/mv --exchange -T $n $d; else mv $n $d; fi || exit 1
    fi
    [ ! -e /usr/local/sbin/bko-backup ] || [ -L /usr/local/sbin/bko-backup ] || { echo "move it away" >&2; exit 1; }
    ln -sfn $d/bko-backup /usr/local/sbin/bko-backup
    [ -e /usr/local/bin/backotter-get ] && [ ! -L /usr/local/bin/backotter-get ] ||
        [ -n "$(find /usr/local/bin -prune -perm -020)" ] || ln -sfn $d/backotter-get /usr/local/bin/backotter-get
    rm -rf $n /usr/local/lib/.backotter.old
    ;;
setup)
    log "$0 umask=$(umask) $*"
    [ -t 0 ] && echo "SETUP HAS THE TERMINAL"
    exit "$(cat /world/setup-status)"
    ;;
*) echo "stand-in: $*" >&2; exit 2 ;;
esac
"""
BKO_HOLT = LOG + r"""log "$0 umask=$(umask) $*"
[ ! -e /world/dump-status ] || { echo "no layout here" >&2; exit "$(cat /world/dump-status)"; }
[ "$1" = dump ] && echo '{"layout": "@V@"}'
"""


def bundle(version):
    """The four files of a BackOtter (name to text), and its SHA256SUMS' lines without a folder."""
    files = {n: "#!/bin/sh\n" + t.replace("@V@", version) for n, t in
             (("bko-backup", BKO_BACKUP), ("bko-holt", BKO_HOLT), ("rustic-bko", "echo rustic @V@\n"))}
    files["backotter-get"] = TEXT
    return files


def sums(files, folder=""):
    return "".join(f"{sha(t.encode())}  {folder}{n}\n" for n, t in files.items())


def tar_of(files):
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w", format=tarfile.USTAR_FORMAT) as t:
        for name, data in files.items():
            data = data if isinstance(data, bytes) else data.encode()
            i = tarfile.TarInfo(name)
            i.size, i.mode = len(data), 0o644 if name.endswith(("SHA256SUMS", "version", "key")) else 0o755
            t.addfile(i, io.BytesIO(data))
    return out.getvalue()


class Release:
    """Release NUMBER, version V, on the site in FOLDER: its files in release/V, an image of an earlier version in that
    version's folder, and its list also in release/, as the newest; `lines` are the list's.  GPG: the packages' key."""

    def __init__(self, folder, v, number, key="key1", image=None, image_size=300_000, gpg=KEY):
        self.v, self.number, self.folder = v, number, folder
        image = image or v
        files = bundle(v)
        top = f"backotter-backup-{v}-linux-amd64"
        inside = {f"{top}/linux-amd64/{n}": t for n, t in files.items()}
        flat = {**files, "SHA256SUMS": sums(files), "version": v, "key": "the key file\n" + gpg}
        self.tar, self.deb, self.rpm = f"{top}.tar", f"backotter_{v}_amd64.deb", f"backotter-{v}-1.x86_64.rpm"
        self.image, self.xz = f"backotter-live-linux-{image}-amd64.img", f"backotter-live-freebsd-{image}-amd64.img.xz"
        self.image_version = image
        self.data = {
            self.tar: tar_of({**inside, f"{top}/SHA256SUMS": sums(files, "linux-amd64/")}),
            self.deb: tar_of(flat), self.rpm: tar_of(flat),
            self.image: (sha(image.encode()) * (image_size // 64 + 1)).encode()[:image_size],
            self.xz: b"xz " + image.encode() * 50,
        }
        rows = [("tar", "linux", v, self.tar), ("deb", "linux", v, self.deb), ("rpm", "linux", v, self.rpm),
                ("image", "linux", image, self.image), ("image", "freebsd", image, self.xz)]
        self.lines = f"release {number} {v} 2026-12-29\n" + "".join(
            f"file {k} {p} amd64 {ver} {len(self.data[n])} {sha(self.data[n])} {n} https://files.invalid/{n}\n"
            for k, p, ver, n in rows) + "no-image arm64\n"
        for n, data in self.data.items():
            os.makedirs(os.path.dirname(self.at(n)), exist_ok=True)
            with open(self.at(n), "wb") as f:
                f.write(data)
        self.sign(key)

    def at(self, name):
        return os.path.join(self.folder, "release", self.image_version if name in (self.image, self.xz) else self.v, name)

    def signature(self, key):
        return f"{key} {sha(self.lines.encode())}  -\n"

    def sign(self, key):
        for folder in (os.path.join(self.folder, "release"), os.path.join(self.folder, "release", self.v)):
            for name, text in (("latest.json", self.lines), ("latest.json.minisig", self.signature(key))):
                with open(os.path.join(folder, name), "w") as f:
                    f.write(text)

    @property
    def script(self):
        return with_lines(self.lines)


# ---- The world ----

TOOLS = ("basename cat chmod cp cut date df dirname du env find grep head ln ls mkdir mktemp mv readlink rm rmdir sed sha256sum "
         "sleep sort tail tar tee touch tr umount mount wc flock setsid").split()


def libraries(program):
    out = subprocess.run(["ldd", program], capture_output=True, text=True).stdout
    return set(re.findall(r"(/\S+)(?= \()", out))


class Base:
    """What every world of one shell shares: programs and their libraries, linked into each world."""

    made = {}
    lock = threading.Lock()

    @classmethod
    def of(cls, shell):
        with cls.lock:
            if shell not in cls.made:
                cls.made[shell] = cls(shell)
            return cls.made[shell]

    def __init__(self, shell):
        self.dir = os.path.join(TMP, "base-" + shell)
        real = os.path.join(self.dir, "real")
        os.makedirs(real)
        need = set()
        for n in (*TOOLS, "curl", "wget", "dash", "bash", "busybox"):
            src = shutil.which(n, path=PATHS)
            shutil.copy2(src, os.path.join(real, n))
            need |= libraries(src)
        for lib in need:
            to = self.dir + os.path.realpath(os.path.dirname(lib)) + "/" + os.path.basename(lib)
            os.makedirs(os.path.dirname(to), exist_ok=True)
            shutil.copy2(lib, to)
        os.makedirs(self.dir + "/usr/lib64", exist_ok=True)
        os.makedirs(self.dir + "/tools")
        for n in (*TOOLS, "wget"):
            if shell == "busybox" and n not in ("mount", "umount", "flock", "setsid"):   # (Debian's busybox has no flock)
                self.program("/tools/" + n, f'exec /real/busybox {n} "$@"\n')
            else:
                os.symlink("/real/" + n, self.dir + "/tools/" + n)

    def program(self, path, text):
        with open(self.dir + path, "w") as f:
            f.write("#!/real/dash\n" + text)
            os.fchmod(f.fileno(), 0o755)


class Ran:
    def __init__(self, status, err, out=""):
        self.status, self.err, self.out = status, err, out

    def __repr__(self):
        return f"exit {self.status}\n--- stderr\n{self.err}\n--- stdout\n{self.out}"


# Each call takes a number of its own, by a file that it is the first to make; the programs of a pipe call at once.
COUNTED = """#!/real/dash
read -r n </world/count
n=$((${n:-0} + 1))
set -C
while ! true >/world/ticks/$n; do n=$((n + 1)); done 2>/dev/null
set +C
echo $n >/world/count
read -r k </world/kill-at
[ $n -ne $k ] || kill -KILL 0
exec /tools/%s "$@"
"""


class World:
    def __init__(self, shell="dash", pkg="deb", get="curl", sudo=("sudo",), systemd=True, counted=False):
        base = Base.of(shell)
        self.shell, self.pkg = shell, pkg
        self.dir = tempfile.mkdtemp(prefix="w-", dir=TMP)
        shutil.copytree(base.dir, self.dir, symlinks=True, copy_function=os.link, dirs_exist_ok=True)
        for d in ("usr/bin usr/sbin usr/lib usr/libexec usr/local/lib usr/local/sbin usr/local/bin etc/cron.d "
                  "etc/systemd/system/timers.target.wants var/lib/systemd/timers var/cache run tmp dev proc root home/u mnt "
                  "world/db").split():
            os.makedirs(f"{self.dir}/{d}", exist_ok=True)
        for link, to in (("bin", "usr/bin"), ("sbin", "usr/sbin"), ("lib", "usr/lib"), ("lib64", "usr/lib64")):
            os.symlink(to, f"{self.dir}/{link}")
        for n in ("null", "zero", "full", "urandom", "tty"):
            self.write(f"/dev/{n}", "")
        os.symlink("/proc/self/fd", self.dir + "/dev/fd")
        for n in TOOLS:
            if counted:
                self.program("/usr/bin/" + n, COUNTED % n)
            else:
                os.symlink("/tools/" + n, self.dir + "/usr/bin/" + n)
        for n in get.split():
            os.symlink("/real/curl" if n == "curl" else "/tools/wget", self.dir + "/usr/bin/" + n)
        if shell == "busybox":
            os.symlink("/real/busybox", self.dir + "/usr/bin/sh")
        else:
            os.link(f"{self.dir}/real/{shell}", self.dir + "/usr/bin/sh")
        for n, text in STANDINS.items():
            self.standin(n, text)
        for n in sudo:
            self.standin(n, AS_ROOT.replace("NAME", n))
        for n, v in (("uid", 1000), ("uname-s", "Linux"), ("uname-m", "x86_64"), ("virt", "none"), ("enabled", "enabled"),
                     ("keys", "key1"), ("setup-status", 0), ("stick-status", 0), ("refresh-status", 0), ("dpkg-arch", "amd64"), ("count", 0), ("kill-at", -1)):
            self.write(f"/world/{n}", f"{v}\n")
        self.write("/world/calls", "")
        self.write("/world/put", PUT)
        self.write("/world/drop", DROP)
        for n in ("versions", "keys"):
            self.write(f"/world/db/{n}", "")
        if pkg in SOURCES:
            os.makedirs(self.dir + os.path.dirname(SOURCES[pkg]))
        self.write("/world/db/status", "")
        for n, script in (("postinst", "install"), ("prerm", "remove")):
            shutil.copy(os.path.join(WT, "stick", f"backup-package-{script}.sh"), f"{self.dir}/world/{n}")
        self.write("/etc/os-release", 'PRETTY_NAME="Test Linux 1"\nID=test\n')
        if systemd:
            os.makedirs(self.dir + "/run/systemd/system")
        for n, text in PACKAGE_TOOLS.get({"dnf": "rpm", "zypper": "rpm"}.get(pkg, pkg), {}).items():
            if n not in ("dnf", "zypper") or n == pkg:
                self.standin(n, text)
        if pkg in ("dnf", "zypper"):
            self.write("/world/rpm", "")
        os.makedirs(self.dir + "/run/backotter", exist_ok=True)
        self.write(RUN_LOCK, "")

    def __enter__(self):
        return self

    def __exit__(self, *_):
        shutil.rmtree(self.dir, ignore_errors=True)

    # Files, by the path that the world knows.
    def write(self, path, text, mode=0o644):
        at = self.dir + path
        os.makedirs(os.path.dirname(at), exist_ok=True)
        with contextlib.suppress(FileNotFoundError):
            os.unlink(at)  # (never through a link to a shared file)
        with open(at, "wb") as f:
            f.write(text if isinstance(text, bytes) else text.encode())
        os.chmod(at, mode)

    def program(self, path, text):
        self.write(path, text, 0o755)

    def standin(self, name, text):
        self.program("/usr/bin/" + name, "#!/real/dash\n" + text)

    def read(self, path):
        return rd(self.dir + path)

    def there(self, path):
        return os.path.lexists(self.dir + path)

    def names(self, path):
        return sorted(os.listdir(self.dir + path)) if self.there(path) else None

    def calls(self, word=""):
        return [line for line in self.read("/world/calls").splitlines() if word in line]

    def state(self):
        """Everything that the script may change: path to kind, mode and content.  (Not the scratch of the stand-ins.)"""
        out = {}
        for top in ("usr/local", "usr/libexec", "usr/sbin", "usr/share", "etc", "var", "home", "root", "run", "world/db"):
            for d, dirs, files in os.walk(f"{self.dir}/{top}"):
                for n in dirs + files:
                    at = os.path.join(d, n)
                    st = os.lstat(at)
                    what = os.readlink(at) if os.path.islink(at) else "" if os.path.isdir(at) else sha(rd(at, "rb"))
                    out[at[len(self.dir):]] = (oct(st.st_mode), what)
        return out

    # What is there before the script starts.
    def has_tarball(self, v):
        files = bundle(v)
        for n, text in files.items():
            self.program(f"{T}/{n}", text)
        self.write(f"{T}/SHA256SUMS", sums(files))
        for link, n in (("/usr/local/sbin/bko-backup", "bko-backup"), ("/usr/local/bin/backotter-get", "backotter-get")):
            os.symlink(f"{T}/{n}", self.dir + link)
        return self

    def has_package(self, v):
        files = bundle(v)
        for n, text in files.items():
            self.program(f"{P}/{n}", text)
        self.write(f"{P}/SHA256SUMS", sums(files))
        os.symlink("../libexec/backotter/bko-backup", self.dir + "/usr/sbin/bko-backup")
        os.symlink("../libexec/backotter/backotter-get", self.dir + "/usr/bin/backotter-get")
        self.write("/world/db/versions", v + "\n")
        self.write("/world/db/status", "installed\n")
        self.write(KEY_FILE, "the key file\n" + KEY)
        if self.pkg in SOURCES:
            self.write(SOURCES[self.pkg], rd(os.path.join(WT, "stick", os.path.basename(SOURCES[self.pkg]))))
        if self.pkg in ("dnf", "zypper"):
            self.write("/world/db/keys", KEY)
        return self

    def has_settings(self, folder=None, cron=False):
        """Setup was done; FOLDER's program is started daily."""
        for n in ("config.json", "password"):
            self.write(f"{STATE}/{n}", n, 0o600)
        self.write("/var/log/backotter/log", "a log")
        os.chmod(self.dir + STATE, 0o700)
        if folder and cron:
            self.write(CRON, CRON_TEXT.format(exe=folder + "/bko-backup"))
        elif folder:
            self.write(SERVICE, SERVICE_TEXT.format(exe=folder + "/bko-backup"))
            self.write(TIMER, "[Timer]\n")
            os.symlink(TIMER, self.dir + WANTS)
            self.write("/var/lib/systemd/timers/stamp-bko-backup.timer", "")
        return self

    # Running it.
    def _argv(self, args, how, before, env, killed):
        words = " ".join("'" + a.replace("'", "'\\''") + "'" for a in args)
        run = {"pipe": f"cat /world/script | sh -s -- {words}", "file": f"sh /world/script {words}",
               "installed": f"backotter-get {words}"}[how]
        # (The trap: else a Ctrl-C ends this shell too, and the status is its own.)
        self.write("/world/run", f"umask 022\ntrap : INT\ncd /home/u\n{run}\n")
        self.write("/world/start", ("setsid -w /bin/sh /world/run\n" if killed else ". /world/run\n") +
                   's=$?\n[ -z "$LINGER" ] || while [ ! -e "$LINGER" ]; do sleep 0.05; done\nexit $s\n')
        dev = "".join(f"mount --bind /dev/{n} {self.dir}/dev/{n} && " for n in ("null", "zero", "full", "urandom", "tty"))
        init = (f"mount --bind {self.dir} {self.dir} && mount -t proc proc {self.dir}/proc && {dev}"
                f"{before.replace('ROOT', self.dir) or ':'} && exec chroot {self.dir} /bin/sh /world/start")
        env = {"PATH": "/usr/local/bin:/usr/bin:/bin", "HOME": "/home/u", **(env or {})}
        # (A job that a shell put in the background ignores SIGINT, and so would all that it starts.)
        return ["env", "-i", "--default-signal=INT", *(f"{k}={v}" for k, v in env.items() if v is not None),
                "/usr/bin/unshare", "-rmpf", "/bin/sh", "-c", f"PATH=$PATH:/usr/sbin:/sbin; {init}"]

    def run(self, *args, script=None, base=None, how="pipe", before="", env=None, tty=None, kill_at=None, root=False,
            timeout=60):
        """The script with ARGS.  TTY: None for no terminal, else [(text to wait for, answer), ...]; the last answer may
        be "EOF" or "INT".  BEFORE: shell commands in the namespace, before the chroot (ROOT is the world's folder)."""
        if how != "installed":
            self.write("/world/script", script or TEXT)
        self.write("/world/uid", "0\n" if root else "1000\n")
        if kill_at is not None:
            self.write("/world/count", "0\n")
            shutil.rmtree(self.dir + "/world/ticks", ignore_errors=True)
            os.mkdir(self.dir + "/world/ticks")
            self.write("/world/kill-at", f"{kill_at}\n")
        env = {"BACKOTTER_BASE": base, **(env or {})}
        argv = self._argv(args, how, before, env, kill_at is not None)
        if tty is None:
            r = subprocess.run(argv, stdin=subprocess.DEVNULL, capture_output=True, start_new_session=True, timeout=timeout)
            return Ran(r.returncode, r.stderr.decode(errors="replace"), r.stdout.decode(errors="replace"))
        return self._on_tty(argv, tty, timeout)

    @staticmethod
    def _on_tty(argv, answers, timeout):
        fd, theirs = os.openpty()
        p = subprocess.Popen(["setsid", "-c", "-w", *argv], stdin=theirs, stdout=theirs, stderr=theirs)
        os.close(theirs)
        seen, start, answers = "", 0, list(answers)
        end = time.monotonic() + timeout
        while True:
            ready = select.select([fd], [], [], 0.2)[0]
            if ready:
                try:
                    data = os.read(fd, 65536)
                except OSError:
                    data = b""
                if not data:
                    break
                seen += data.decode(errors="replace").replace("\r\n", "\n")
            if answers and answers[0][0] in seen[start:]:
                want, answer = answers.pop(0)
                start = seen.index(want, start) + len(want)
                time.sleep(0.05)
                os.write(fd, {"EOF": b"\x04", "INT": b"\x03"}.get(answer, answer.encode() + b"\n"))
            if time.monotonic() > end:
                p.kill()
                p.wait()
                os.close(fd)
                raise AssertionError(f"no end in {timeout} s; waiting for {answers[:1]}\n{seen}")
        os.close(fd)
        r = Ran(p.wait(), seen)
        assert not answers, f"never asked: {answers}\n{r}"
        return r


def namespaces():
    if sys.platform != "linux" or "dash" not in SHELLS:
        return False
    return subprocess.run(["unshare", "-rmpf", "true"], capture_output=True).returncode == 0


LINUX = namespaces()
TMP = UMASK = None


def setUpModule():
    global TMP, UMASK
    # Many systems give a user 002; then the group could change every folder of the world, which the script rightly refuses.
    UMASK = os.umask(0o022)
    TMP = tempfile.mkdtemp(prefix="di4-get-")
    if LINUX:
        folder = os.path.join(TMP, "site")
        os.mkdir(folder)
        global R1, R2, R3, OLD
        OLD = Release(os.path.join(TMP, "old"), "1.0.0", 3)  # (what R1's folder held before R2)
        R1 = Release(folder, "1.0.0", 3)
        R2 = Release(folder, "1.2.0", 5)
        R3 = Release(os.path.join(TMP, "next"), "1.10.0", 6)  # (above 1.2.0 by its numbers, not as text)


def tearDownModule():
    os.umask(UMASK)
    shutil.rmtree(TMP, ignore_errors=True)


class Counted(server.Server):
    """It logs a request after its answer, so a client can be done before its line is there: all_lines() waits for that."""

    def __init__(self, *args, **options):
        self.open, self.change = 0, threading.Condition()
        super().__init__(*args, **options)

    def process_request(self, *args):
        with self.change:
            self.open += 1
        super().process_request(*args)

    def process_request_thread(self, *args):
        try:
            super().process_request_thread(*args)
        finally:
            with self.change:
                self.open -= 1
                self.change.notify_all()

    def all_lines(self):
        with self.change:
            if not self.change.wait_for(lambda: self.open == 0, 10):
                raise AssertionError(f"the test server is still busy with {self.open} request(s); its log: {self.lines}")
        return self.lines


@contextlib.contextmanager
def site(release=None, **options):
    """A server for RELEASE's folder; the address for BACKOTTER_BASE, with .lines (what was asked)."""
    s = Counted((release or R2).folder, **options)
    threading.Thread(target=s.serve_forever, args=(0.05,), daemon=True).start()

    class Address(str):
        lines = property(lambda _: s.all_lines())

    try:
        yield Address(f"http://127.0.0.1:{s.server_address[1]}/release")
    finally:
        s.shutdown()
        s.server_close()


class Case(unittest.TestCase):
    maxDiff = None

    def ok(self, r, status=0, *words, no=()):
        self.assertEqual(r.status, status, r)
        for w in words:
            self.assertIn(w, r.err, r)
        for w in no:
            self.assertNotIn(w, r.err, r)
        return r

    def is_whole(self, w, folder, v):
        files = bundle(v)
        self.assertEqual(w.read(f"{folder}/SHA256SUMS"), sums(files))
        for n, text in files.items():
            self.assertEqual(w.read(f"{folder}/{n}"), text, n)

    def in_shells(self, work, shells=SHELLS):
        """WORK(shell) in each shell, side by side."""
        both(shells, work)


@unittest.skipUnless(LINUX, "needs Linux with user namespaces")
class LinuxCase(Case):
    pass


# ---- 1. The form ----

class Form(Case):
    """The text itself.  These run on any system."""

    def test_the_block_is_empty_and_there_once(self):
        block = re.findall(r"^# RELEASE LINES: begin .*\nrelease_lines\(\) \{\n    cat <<'END_RELEASE'\nEND_RELEASE\n\}\n"
                           r"# RELEASE LINES: end$", TEXT, re.M)
        self.assertEqual(len(block), 1)

    def test_the_last_line_is_the_only_call(self):
        self.assertTrue(TEXT.endswith('\n{ main "$@" </dev/null; }\n'))
        self.assertTrue(root_text().endswith('\n{ root_main "$@" </dev/null; }\n'))
        # Without it nothing is started and nothing is said, whatever PATH has.
        for shell in SHELLS:
            for text in (TEXT, root_text()):
                (exe,), argv = shell_argv(shell)
                r = subprocess.run([*argv, "-s", "--", "install", "--yes"], executable=exe, input=text.rsplit("\n", 2)[0] + "\n",
                                   text=True, capture_output=True, env={"PATH": "/nowhere"})
                self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""), shell)

    def test_root_part_fits_a_pipe(self):
        self.assertLess(len(root_text()), 40_000)

    def test_syntax(self):
        for shell in SHELLS:
            for text in (TEXT, root_text()):
                (exe,), argv = shell_argv(shell)
                r = subprocess.run([*argv, "-n"], executable=exe, input=text, text=True, capture_output=True)
                self.assertEqual((r.returncode, r.stderr), (0, ""), shell)

    @unittest.skipUnless(shutil.which("shellcheck"), "no shellcheck here")
    def test_shellcheck(self):
        for text in (TEXT, root_text()):
            r = subprocess.run(["shellcheck", "-s", "sh", "-"], input=text, text=True, capture_output=True)
            self.assertEqual(r.stdout, "")

    def test_a_cut_script_does_nothing(self):
        """Cut at each 200th byte, at each line's end, and at each byte of the last line."""
        for text in (TEXT, root_text()):
            data = text.encode()
            last = data.rstrip(b"\n").rindex(b"\n") + 1
            cuts = {*range(0, last, 200), *(m.end() for m in re.finditer(b"\n", data[:last])), *range(last, len(data) - 1)}

            def one(job):
                shell, at = job
                with tempfile.TemporaryDirectory(dir=TMP) as d:
                    os.mkdir(d + "/bin")
                    os.mkdir(d + "/home")
                    # Any program that it could start by name says so.
                    for n in ("cat", "id", "uname", "sudo", "curl", "wget", "mkdir", "sh", "rm", "command", "sha256sum", "sed"):
                        with open(f"{d}/bin/{n}", "w") as f:
                            f.write(f"#!/bin/sh\necho {n} >>{d}/called\n")
                            os.fchmod(f.fileno(), 0o755)
                    (exe,), argv = shell_argv(shell)
                    r = subprocess.run([*argv, "-s", "--", "install", "--yes"], executable=exe, input=data[:at], cwd=d + "/home",
                                       capture_output=True, env={"PATH": d + "/bin", "HOME": d + "/home"}, start_new_session=True)
                    self.assertEqual((r.stdout, sorted(os.listdir(d)), os.listdir(d + "/home")), (b"", ["bin", "home"], []), (shell, at))

            both([(s, at) for s in SHELLS for at in sorted(cuts)], one)

    def test_versions_go_by_their_numbers(self):
        rows = ["1.2.0 1.10.0", "1.2.9 1.10.1", "0.9.9 1.0.0", "9.0.0 10.0.0", "1.2.9 1.2.10", "1.9.9 2.0.0"]
        text = 'eval "$(shared_code)"\nwhile read -r a b; do\n' \
               'lower $a $b && ! lower $b $a && ! lower $a $a && [ "$(printf "%s\\n" $b junk $a | highest)" = $b ] && echo "$a $b"\ndone\n'
        for shell in SHELLS:
            (exe,), argv = shell_argv(shell)
            r = subprocess.run([*argv, "-c", TEXT.rsplit("{ main", 1)[0] + text], executable=exe, input="\n".join(rows) + "\n",
                               text=True, capture_output=True)
            self.assertEqual((r.stdout.splitlines(), r.stderr), (rows, ""), shell)

    def test_the_source_files_are_those_of_the_site(self):
        """What root writes, with the site's address, is stick/backotter.sources and stick/backotter.repo."""
        for kind, name in (("deb", "backotter.sources"), ("rpm", "backotter.repo")):
            text = root_text().rsplit("\n", 2)[0] + f"\nKIND={kind} ADDRESS=https://kotter.dev\nsource_text\n"
            r = subprocess.run(["/bin/sh"], input=text, text=True, capture_output=True)
            self.assertEqual((r.stdout, r.stderr), (rd(os.path.join(WT, "stick", name)), ""))

    def test_every_code_of_special_rs_is_known(self):
        src = rd(os.path.join(WT, "backup", "src", "special.rs"))
        codes = set(re.findall(r'Some\(\(\s*"([a-z_]+)",', src.split("mod tests")[0]))
        self.assertGreater(len(codes), 10)
        ours = TEXT.split("refused_system() {")[1].split("\n}\n")[0]
        for c in codes:
            self.assertRegex(ours, rf"\b{c}\b")


# ---- 2. Words, exits and the terminal ----

class Words(LinuxCase):
    def test_usage(self):
        table = [
            (["foo"], "unknown: foo"), (["install", "remove"], "one word at a time"), (["install", "--yes", "--yes"], "given twice"),
            (["--yes"], "needs a word"), (["install", "--package", "--tarball"], "not both"), (["remove", "--package"], "doesn't take"),
            (["try", "--version", "1.2.3"], "doesn't take"), (["install", "--to", "/tmp"], "doesn't take"),
            (["install", "--version"], "needs a value"), (["install", "--version", "1.2"], "1.2.3"),
            (["install", "--version", "1.2.x"], "1.2.3"), (["install", "--version", "1.2.3.4"], "1.2.3"),
            (["image", "--platform", "windows"], "not windows"), (["image", "--arch", "i386"], "not i386"),
            (["image", "--to", "/nowhere"], "no folder"), ([], "usage:"),
        ]

        def one(job):
            shell, (args, words) = job
            with World(shell) as w:
                before = w.state()
                self.ok(w.run(*args, script=R2.script), 2, words, "usage:")
                self.assertEqual((w.state(), w.calls()), (before, []))

        both([(s, t) for s in SHELLS for t in table], one)

    def test_help_and_order(self):
        def one(shell):
            with World(shell) as w:
                r = self.ok(w.run("--help"), 0, "usage:")
                self.assertEqual(r.out, "")
                with site() as base:
                    self.ok(w.run("--yes", "--tarball", "install", script=R2.script, base=base), 0, "is installed")

        self.in_shells(one)

    def test_a_question_without_a_terminal(self):
        def one(shell):
            with World(shell) as w, site() as base:
                before = w.state()
                for word in ("install", "image", "try"):
                    self.ok(w.run(word, script=R2.script, base=base), 2, "--yes", "Nothing was changed")
                self.assertEqual((w.state(), base.lines), (before, []))

        self.in_shells(one)

    def test_menu(self):
        def one(shell):
            with World(shell) as w, site() as base:
                r = self.ok(w.run(script=R2.script, base=base, tty=[("Choice:", "7"), ("Choice:", "q")]), 0,
                            "Test Linux 1, amd64. BackOtter: not installed.", "1  Install BackOtter",
                            "2  Get the rescue image, and write it to a USB stick", "4  Remove BackOtter   (not installed)")
                self.assertEqual(r.err.count("Choice:"), 2)
                self.ok(w.run(script=R2.script, base=base, tty=[("Choice:", "EOF")]), 0)
                self.ok(w.run(script=R2.script, base=base, tty=[("Choice:", "INT")]), 130)
                before = w.state()
                self.ok(w.run(script=R2.script, base=base, tty=[("Choice:", "1"), ("Go on?", "n")]), 0, "Nothing was changed.")
                self.assertEqual(w.state(), before)
                self.ok(w.run(script=R2.script, base=base, tty=[("Choice:", "4")]), 0, "isn't installed here")
                w.has_package("1.0.0")
                self.ok(w.run(script=R2.script, tty=[("Choice:", "q")]), 0, "Upgrade BackOtter (1.0.0 is here, the package)")

        self.in_shells(one)

    def test_answers(self):
        def one(shell):
            with World(shell) as w, site() as base:
                asked = [("Go on? [Y/n]", "what"), ("Go on? [Y/n]", ""), ("Set up backups", "y"), ("Download it?", "n")]
                r = self.ok(w.run("install", script=R2.script, base=base, tty=asked), 0, "Nothing is backed up yet",
                            "As root: setting up the backups.", "SETUP HAS THE TERMINAL", "To get it later: backotter-get image")
                self.assertIn(f"{P}/bko-backup umask=0022 setup", w.calls())
                self.assertEqual(r.err.count("As root:"), 2)
            with World(shell) as w, site() as base:
                w.write("/world/setup-status", "3\n")
                self.ok(w.run("install", script=R2.script, base=base, tty=[("Go on?", "y"), ("Set up backups", "y")]), 3,
                        "Setup didn't finish", "sudo bko-backup setup")
                self.is_whole(w, P, "1.2.0")
            with World(shell) as w, site() as base:
                self.ok(w.run("install", script=R2.script, base=base, tty=[("Go on?", "INT")]), 130)
                self.assertEqual(base.lines, [])

        self.in_shells(one)

    def test_image_after_a_first_install(self):
        with World() as w, site() as base:
            self.ok(w.run("install", script=R2.script, base=base,
                          tty=[("Go on?", "y"), ("Set up backups", "n"), ("Download it?", "y"), ("Write it to a USB stick now?", "")]), 0,
                    "To write a stick later:")
            self.assertEqual(w.names(f"{CACHE}/1.2.0"), [R2.image, "latest.json", "latest.json.minisig"])


# ---- 3. What this computer is ----

class Recognition(LinuxCase):
    REFUSED = [
        ("container", {"/world/virt": "lxc\n"}), ("container", {"/run/.containerenv": ""}), ("container", {"/.dockerenv": ""}),
        ("deepin", {"/etc/os-release": "ID=deepin\n", "/run/ostree-booted": ""}), ("ostree", {"/run/ostree-booted": ""}),
        ("abroot", {"/usr/share/abroot/abroot.json": ""}), ("abroot", {"/etc/abroot/abroot.json": ""}),
        ("steamos", {"/etc/os-release": 'ID="steamos"\n'}), ("sysupdate", {"/etc/os-release": "ID=org.gnome.os\n"}),
        ("sysupdate", {"/etc/os-release": "ID=kde-linux\n"}), ("puppy", {"/etc/DISTRO_SPECS": ""}),
        ("puppy", {"/etc/rc.d/PUPSTATE": ""}), ("proxmox_boot", {"/etc/kernel/proxmox-boot-uuids": ""}),
        ("truenas", {"/data/freenas-v1.db": "", "/usr/local/bin/truenas-grub.py": ""}),
        ("snapcore", {"/etc/os-release": "ID=ubuntu-core\n"}), ("nixos", {"/etc/os-release": "ID=nixos\n"}),
        ("guix", {"/etc/os-release": "ID=guix\n"}), ("raw_volume", {"/etc/os-release": "ID=qubes\n"}),
        ("raw_volume", {"/etc/os-release": "ID='zimaos'\n"}),
    ]

    def test_refused(self):
        def one(job):
            shell, (code, files) = job
            with World(shell) as w, site() as base:
                for path, text in files.items():
                    if path == "/etc/os-release":
                        text += f'PRETTY_NAME="Some {code}"\n'
                    w.write(path, text)
                before = w.state()
                own = {"container": "a container", "proxmox_boot": "Proxmox with proxmox-boot-tool", "truenas": "TrueNAS"}
                name = own.get(code) or (f"Some {code}" if "/etc/os-release" in files else "Test Linux 1")
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 3, f"can't back up this system yet: {name}.",
                        "Nothing was installed", f"  {CURL} -s -- image\n", f"  {CURL} -s -- try\n", no=("backotter-get image",))
                self.assertEqual((w.state(), base.lines, w.calls()), (before, [], []))
                self.ok(w.run(script=R2.script, base=base, tty=[("Choice:", "q")]), 0, f"(not on this system yet: {name})")
                # (Which code it was isn't said, so it is asked of the function.)
                probe = TEXT.rsplit("\n", 2)[0] + "\nrefused_system\n"
                self.assertEqual(w.run(script=probe).out.strip(), code)
                self.ok(w.run("try", "--yes", script=R2.script, base=base), 0, "can read this computer's disk layout")

        both([(s, t) for s in SHELLS for t in self.REFUSED], one)

    def test_composefs(self):
        with World() as w:
            up = "mkdir -p ROOT.up ROOT.work && mount -t overlay composefs:/x -o lowerdir=ROOT,upperdir=ROOT.up,workdir=ROOT.work,userxattr ROOT"
            again = "mount -t proc proc ROOT/proc && mount --bind /dev/null ROOT/dev/null"
            self.ok(w.run("install", "--yes", script=R2.script, before=f"{up} && {again}"), 3, "can't back up this system yet")

    def test_which_kind(self):
        deb, rpm, tar = "a .deb package", "a .rpm package", "the plain programs"
        ro = "mount --bind ROOT/usr ROOT/usr && mount -o remount,ro,bind ROOT/usr"
        table = [  # (package tools, files, before the start, what is offered)
            ("deb", {}, "", deb), ("dnf", {}, "", rpm), ("zypper", {}, "", rpm), ("none", {}, "", tar),
            ("deb", {"/world/dpkg-arch": "i386\n"}, "", tar),                                      # a 32-bit userland
            ("dnf", {"/usr/bin/apt-get": "#!/real/dash\n"}, "", rpm),                              # an older PCLinuxOS
            ("deb", {"/usr/bin/dpkg-query": "#!/real/dash\nexit 1\n"}, "", tar),                   # apt added to Arch
            ("dnf", {"/usr/bin/rpm": "#!/real/dash\nexit 1\n"}, "", tar),                          # dnf added to Arch
            ("zypper", {"/usr/sbin/transactional-update": ""}, "", tar), ("deb", {}, ro, tar),    # MicroOS; a read-only /usr
            ("deb", {}, "mount --bind ROOT/home ROOT/home && mount -o remount,ro,bind ROOT/home", deb),
        ]

        def one(job):
            shell, (tools, files, before, kind) = job
            with World(shell, pkg=tools) as w:
                for path, text in files.items():
                    w.write(path, text, 0o755)
                self.ok(w.run("install", script=R2.script, before=before), 2, kind)
                if kind == tar:
                    self.ok(w.run("install", "--package", script=R2.script, before=before), 3, "No package of BackOtter fits",
                            f"{CURL} -s -- install --tarball")
                else:
                    self.ok(w.run("install", "--tarball", script=R2.script, before=before), 2, tar)

        both([(s, t) for s in SHELLS for t in table], one)

    def test_no_tar(self):
        # (As on a small Rocky Linux: said before the download, and before root does anything.)
        def one(shell):
            with World(shell, pkg="dnf") as w, site() as base:
                os.unlink(w.dir + "/usr/bin/tar")
                for words in (("try",), ("install", "--tarball")):
                    r = self.ok(w.run(*words, "--yes", script=R2.script, base=base), 1, "This needs tar")
                    self.assertNotIn("As root:", r.err)
                self.assertEqual((base.lines, w.calls()), ([], []))
                self.assertFalse(w.there("/var/cache/backotter"))

        self.in_shells(one)

    def test_not_linux_and_other_processors(self):
        def one(shell):
            with World(shell) as w, site() as base:
                w.write("/world/uname-s", "FreeBSD\n")
                w.write("/world/uname-m", "amd64\n")
                for word in (["install"], ["try"], ["remove"], []):
                    self.ok(w.run(*word, script=R2.script, base=base), 3, "This is FreeBSD")
                self.ok(w.run("image", "--yes", script=R2.script, base=base), 2, "--platform and --arch")
                self.ok(w.run("image", "--yes", "--platform", "freebsd", "--arch", "amd64", script=R2.script, base=base), 0,
                        f"xz -d {R2.xz}")
                self.assertEqual(rd(f"{w.dir}/home/u/{R2.xz}", "rb"), R2.data[R2.xz])
                self.assertEqual(w.calls(), [])
                os.unlink(w.dir + "/usr/bin/sha256sum")
                self.ok(w.run("image", "--yes", "--platform", "linux", "--arch", "amd64", script=R2.script, base=base), 1, "sha256sum")
            with World(shell) as w, site() as base:
                w.write("/world/uname-m", "riscv64\n")
                for word in ("install", "try"):
                    self.ok(w.run(word, "--yes", script=R2.script, base=base), 3, "riscv64")
                self.ok(w.run("image", "--yes", script=R2.script, base=base), 3, "--arch")
                w.write("/world/uname-m", "aarch64\n")
                self.ok(w.run("image", "--yes", script=R2.script, base=base), 0, "no rescue image for linux on arm64 yet")
                self.ok(w.run("install", "--yes", "--tarball", script=R2.script, base=base), 1, "no .tar file for arm64")

        self.in_shells(one)


# ---- 4. Downloads ----

class Downloads(LinuxCase):
    """By the image in the user's folder: no root, one file."""

    AT = "/home/u/"

    def jobs(self, work):
        both([(s, g) for s in SHELLS for g in ("curl", "wget")], lambda j: work(*j))

    def image(self, w, base, *args, status=0, words=(), **kw):
        r = self.ok(w.run("image", "--yes", *args, script=R2.script, base=base, **kw), status, *words)
        if status == 0:
            self.assertEqual(rd(w.dir + self.AT + R2.image, "rb"), R2.data[R2.image])
            self.assertEqual(w.names("/home/u"), [R2.image])
        return r

    def test_whole_then_kept(self):
        def one(shell, get):
            with World(shell, get=get) as w, site() as base:
                self.image(w, base, words=("checked", "USB stick"))
                self.assertEqual(len(base.lines), 1)
                self.image(w, base, words=("is here already, and checked",))
                self.assertEqual((len(base.lines), w.calls()), (1, []))

        self.jobs(one)

    def test_cut_and_resumed(self):
        def one(shell, get):
            with World(shell, get=get) as w, site(cuts=[(R2.image, 100_000, 1)]) as base:
                r = w.run("image", "--yes", script=R2.script, base=base)
                if r.status:   # (GNU wget tries again by itself)
                    self.ok(r, 1, "it goes on where it stopped")
                    self.assertEqual(w.names("/home/u"), [R2.image + ".part"])
                    self.assertGreater(os.path.getsize(w.dir + self.AT + R2.image + ".part"), 0)
                    self.image(w, base)
                self.assertRegex(base.lines[-1], r" bytes=[1-9]\d*- 206 ")

        self.jobs(one)

    def test_no_ranges(self):
        def one(shell, get):
            with World(shell, get=get) as w, site(ranges=False) as base:
                w.write(self.AT + R2.image + ".part", R2.data[R2.image][:5000])
                self.image(w, base)

        self.jobs(one)

    def test_the_servers_file_ends_before_the_part(self):
        """It answers 416: a part that would stop each later run is not kept."""
        short = os.path.join(TMP, "short")
        with open(short, "wb") as f:
            f.write(R2.data[R2.image][:4000])

        def one(shell):
            with World(shell) as w, site(swap=[(R2.image, short)]) as base:
                w.write(self.AT + R2.image + ".part", R2.data[R2.image][:5000])
                self.image(w, base, status=1, words=("Getting it whole", "isn't the released file"))
                self.assertEqual(w.names("/home/u"), [])

        self.in_shells(one)

    def test_a_wrong_part(self):
        def one(shell, get):
            for part in (b"x" * 5000, b"x" * len(R2.data[R2.image]), b"x" * 400_000):
                with World(shell, get=get) as w, site() as base:
                    w.write(self.AT + R2.image + ".part", part)
                    self.image(w, base)

        self.jobs(one)

    def test_altered_short_missing(self):
        bad = os.path.join(TMP, "bad")
        with open(bad, "wb") as f:
            f.write(R2.data[R2.image][:-1] + b"!")
        short = os.path.join(TMP, "short")
        with open(short, "wb") as f:
            f.write(R2.data[R2.image][:-1])

        def one(shell, get):
            for file in (bad, short):
                with World(shell, get=get) as w, site(swap=[(R2.image, file)]) as base:
                    self.image(w, base, status=1, words=("isn't the released file. Nothing was used.",))
                    self.assertEqual(w.names("/home/u"), [])
            with World(shell, get=get) as w, site(R3) as base:   # (R3's folder has no such file)
                w.write(self.AT + R2.image + ".part", R2.data[R2.image][:5000])
                self.image(w, base, status=1, words=("couldn't be downloaded", "404"))
                self.assertEqual(w.names("/home/u"), [R2.image + ".part"])

        self.jobs(one)

    def test_a_server_that_sends_too_much(self):
        """No more than the file's size is kept, so it can't fill the disk."""
        big = os.path.join(TMP, "big")
        with open(big, "wb") as f:
            f.truncate(200_000_000)
        small = "mount -t tmpfs -o size=60000k small ROOT/home/u"

        def one(shell, get):
            for name in (R2.deb, "latest.json", "latest.json.minisig"):
                with World(shell, get=get) as w, site(swap=[(name, big)]) as base:
                    if name != R2.deb:
                        w.has_package("1.0.0")
                    r = self.ok(w.run("install", "--yes", script=R2.script, base=base,
                                      before=small), 1,
                                f"{name} isn't the released file: the server sent more than it should", no=("space",))
                    self.assertEqual(w.calls("apt-get"), [], r)

        self.jobs(one)

    def test_files_that_are_not_the_callers(self):
        def one(job):
            shell, name = job
            with World(shell) as w, site() as base:
                w.write("/etc/mine", "keep")
                os.symlink("/etc/mine", w.dir + self.AT + name)
                self.image(w, base, status=1, words=("isn't a plain file of yours", name))
                self.assertEqual(w.read("/etc/mine"), "keep")
                os.unlink(w.dir + self.AT + name)
                os.symlink("/etc/nothing", w.dir + self.AT + name)
                self.image(w, base, status=1, words=("isn't a plain file of yours",))
                self.assertFalse(w.there("/etc/nothing"))
                os.unlink(w.dir + self.AT + name)
                w.write(self.AT + name, "")
                self.image(w, base, status=1, words=("isn't a plain file of yours",),
                           before=f"mount --bind /etc/hostname ROOT{self.AT}{name}")
            with World(shell) as w, site() as base:
                w.write(self.AT + R2.image, "another")
                self.image(w, base, status=1, words=("isn't the released file. Move it away",))
                self.assertEqual(w.read(self.AT + R2.image), "another")

        both([(s, n) for s in SHELLS for n in (R2.image, R2.image + ".part")], one)

    def test_room(self):
        def one(shell):
            with World(shell) as w, site() as base:
                small = "mount -t tmpfs -o size=33000k small ROOT/home/u"
                self.image(w, base, status=1, words=(f"Not enough room: {R2.image} needs", "in /home/u"), before=small)
                w.has_package("1.0.0")
                self.ok(w.run("image", "--yes", script=R2.script, base=base, before="mount -t tmpfs -o size=33000k small ROOT/var/cache"),
                        1, "Not enough room", "in /var/cache")
                self.assertEqual([x for x in base.lines if ".img" in x], [])

        self.in_shells(one)

    def test_only_https_without_the_setting(self):
        def one(shell):
            with World(shell, get="curl") as w, site() as base:
                text = R2.script.replace("https://files.invalid", str(base))
                self.ok(w.run("image", "--yes", script=text), 1, "isn't an https address")
                self.assertEqual((base.lines, w.names("/home/u")), ([], []))
            with World(shell, get="") as w, site() as base:
                self.image(w, base, status=1, words=("needs curl or wget",))

        self.in_shells(one)

    def test_curl_is_told_https_only(self):
        for base, want in ((None, "=https"), ("http://127.0.0.1:9", "=http,https")):
            with World(get="") as w:
                w.standin("curl", LOG + 'log "curl $*"\nexit 7\n')
                w.run("image", "--yes", script=R2.script, base=base)
                self.assertIn(f"--proto {want} --proto-redir {want} ", w.calls("curl")[0])

    def test_as_root(self):
        """`sudo sh` may keep the user's HOME: root downloads to a folder of its own."""
        def one(shell):
            with World(shell) as w, site() as base:
                w.has_package("1.0.0")
                self.ok(w.run("install", "--yes", script=R2.script, base=base, root=True), 0, "is installed")
                self.assertEqual((w.names("/home/u"), w.calls("sudo")), ([], []))
                self.assertEqual(w.names(CACHE), [".download", ".lock"])
                os.makedirs(w.dir + "/srv/pub/x")
                os.chmod(w.dir + "/srv/pub", 0o1777)
                for to in ("/srv/pub", "/srv/pub/x"):
                    self.ok(w.run("image", "--yes", "--to", to, script=R2.script, base=base, root=True), 3, f"Other users can change {to}")
                self.assertEqual(w.names("/srv/pub"), ["x"])
                self.ok(w.run("image", "--yes", "--to", "/srv", script=R2.script, base=base, root=True), 0, f"/srv/{R2.image}")

        self.in_shells(one)

    def test_other_releases_files_are_swept(self):
        with World() as w, site() as base:
            w.has_package("1.0.0")
            for n in ("backotter_0.9.0_amd64.deb", "backotter-live-linux-0.9.0-amd64.img.part", R2.image + ".part", "notes"):
                w.write(f"{D}/{n}", "x")
            self.ok(w.run("install", "--yes", script=R2.script, base=base), 0)
            self.assertEqual(w.names(D), [".lock", R2.image + ".part", "latest.json", "latest.json.minisig", "notes"])


# ---- 5. Install ----

KINDS = {"deb": (P, "apt-get", "deb"), "dnf": (P, "dnf", "rpm"), "zypper": (P, "zypper", "rpm"), "none": (T, "", "tar")}


class Install(LinuxCase):
    def everywhere(self, work, kinds=tuple(KINDS)):
        both([(s, k) for s in SHELLS for k in kinds], lambda j: work(*j))

    def has(self, w, kind, v):
        return w.has_tarball(v) if kind == "none" else w.has_package(v)

    def manager(self, w, kind):
        """The package manager's one call with a file, without that file's folder; its umask is 022 and its path root's own."""
        calls = [c for c in w.calls(KINDS[kind][1] + " umask=") if " /" in c]
        self.assertEqual(len(calls), 1, calls)
        self.assertIn("umask=0022", calls[0])
        self.assertIn(f" {CACHE}/.work/backotter", calls[0])
        return calls[0].replace(CACHE + "/.work/", "")

    def test_first(self):
        def one(shell, kind):
            with World(shell, pkg=kind) as w, site() as base:
                for d in ("lib", "sbin", "bin"):
                    os.rmdir(f"{w.dir}/usr/local/{d}")
                r = self.ok(w.run("install", "--yes", script=R2.script, base=base), 0, "BackOtter 1.2.0 is installed. Nothing is backed up yet.",
                            "To set up backups: sudo bko-backup setup", "The rescue image: backotter-get image", no=(OFF,))
                self.assertEqual("New versions come when you update your system. The rescue image doesn't: then run backotter-get image." in r.err, kind != "none")
                self.assertEqual(r.out, "")
                self.is_whole(w, KINDS[kind][0], "1.2.0")
                if kind == "none":
                    for d in ("lib", "sbin", "bin", "lib/backotter"):
                        self.assertEqual(os.stat(f"{w.dir}/usr/local/{d}").st_mode & 0o777, 0o755, d)
                    self.assertEqual(os.readlink(w.dir + "/usr/local/bin/backotter-get"), T + "/backotter-get")
                else:
                    self.manager(w, kind)
                self.assertEqual(w.names(CACHE), [".lock"])
                self.assertEqual(w.names(D), [".lock"])
                self.assertEqual(len(base.lines), 1)
                # Again, now by its name: the installed copy has no list, and asks the signed one.
                self.ok(w.run("install", "--yes", how="installed", base=base), 0, "BackOtter 1.2.0 of 2026-12-29 is up to date.")
                self.assertEqual([x.split()[0] for x in base.lines[1:]], ["/release/latest.json", "/release/latest.json.minisig"])

        self.everywhere(one)

    def test_upgrade(self):
        def one(shell, kind):
            for cron in (False, True):
                with World(shell, pkg=kind, systemd=not cron) as w, site() as base:
                    folder = KINDS[kind][0]
                    self.has(w, kind, "1.0.0").has_settings(folder, cron)
                    kept = {p: v for p, v in w.state().items() if p.startswith(("/etc", STATE))}
                    self.ok(w.run("install", "--yes", script=OLD.script, base=base), 0, "1.0.0 is here",
                            "BackOtter 1.2.0 is installed. Your settings and daily backups go on.", no=(OFF, "bko-backup setup"))
                    self.is_whole(w, folder, "1.2.0")
                    now = {p: v for p, v in w.state().items() if p.startswith(("/etc", STATE)) and not p.endswith("release-seen")}
                    self.assertEqual(now, kept)
                    checks = w.calls("verify-release")
                    self.assertTrue(checks and all(c.startswith(folder) for c in checks), checks)   # never the new one's

        self.everywhere(one)

    def test_versions_go_by_number(self):
        with World() as w, site(R3) as base:   # 1.10.0 after 1.2.0
            w.has_package("1.2.0")
            self.ok(w.run("install", "--yes", base=base), 0, "BackOtter 1.10.0 is installed.", no=("older",))
            self.is_whole(w, P, "1.10.0")

    def test_not_finished(self):
        """A killed install's leavings are mended, without a download where the package's state is good."""
        def one(job):
            shell, kind, fault = job
            with World(shell, pkg=kind) as w, site() as base:
                folder = KINDS[kind][0]
                self.has(w, kind, "1.2.0")
                good = w.state()
                download = False
                if fault == "state":
                    w.write("/world/db/status", "unpacked\n")
                    download = True
                elif fault.startswith("/"):
                    os.unlink(w.dir + fault)
                elif fault == "left":
                    w.write("/usr/local/lib/.backotter.new/bko-backup", "old")
                elif fault == "gone":
                    other = T if folder == P else P
                    w.has_settings(other)
                    good = None
                self.ok(w.run("install", script=R2.script, base=base), 2, "BackOtter 1.2.0 is here, but its install didn't finish.")
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 0, "BackOtter 1.2.0 is installed.")
                self.assertEqual(any("backotter" in x for x in base.lines), download, base.lines)
                if good:
                    now = {p: v for p, v in w.state().items() if not p.startswith(("/var", "/home"))}
                    self.assertEqual(now, {p: v for p, v in good.items() if not p.startswith(("/var", "/home"))})
                else:
                    self.assertIn(f" {folder}/bko-backup run\n", w.read(SERVICE))
                    self.assertIn("systemctl daemon-reload", w.calls())
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 0, "is up to date")

        table = [("deb", "state"), ("deb", "gone"), ("deb", "left"), ("none", "/usr/local/sbin/bko-backup"), ("none", "/usr/local/bin/backotter-get"),
                 ("none", "left"), ("none", "gone"), ("dnf", "gone")]
        both([(s, *t) for s in SHELLS for t in table], one)

    def test_an_own_file_at_the_links_place(self):
        with World(pkg="none") as w, site() as base:
            w.has_tarball("1.2.0")
            os.unlink(w.dir + "/usr/local/bin/backotter-get")
            w.write("/usr/local/bin/backotter-get", "mine")
            self.ok(w.run("install", "--yes", script=R2.script, base=base), 0, "up to date")

    def test_no_link_where_others_can_write(self):
        def one(shell):
            with World(shell, pkg="none") as w, site() as base:
                os.chmod(w.dir + "/usr/local/bin", 0o775)
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 0, "is installed")
                self.assertEqual(w.names("/usr/local/bin"), [])
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 0, "is up to date")

        self.in_shells(one)

    def test_dead_service(self):
        """An empty service or cron file: the install is done, and it says that no backups are made."""
        def one(shell, kind):
            for path in (SERVICE, CRON):
                with World(shell, pkg=kind) as w, site() as base:
                    self.has(w, kind, "1.0.0")
                    w.write(f"{STATE}/config.json", "{}")
                    w.write(path, "")
                    self.ok(w.run("install", "--yes", base=base), 0, OFF, "sudo bko-backup setup", no=("go on.", "now start"))
                    self.is_whole(w, KINDS[kind][0], "1.2.0")

        self.everywhere(one, ("deb", "none"))

    def test_after_a_removal(self):
        def one(shell, kind):
            with World(shell, pkg=kind) as w, site() as base:
                w.has_settings()
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 0, OFF, "BackOtter 1.2.0 is installed.",
                        no=("Nothing is backed up yet",))
                with World(shell, pkg=kind) as w2:
                    w2.has_settings()
                    self.ok(w2.run("install", script=R2.script, base=base,
                                   tty=[("Go on?", "y"), ("Start the daily backups again?", "y"), ("Download it?", "n")]), 0)

        self.everywhere(one, ("deb", "none"))

    def test_damaged(self):
        """The script's sums, and no program of the damaged copy is started."""
        def one(job):
            shell, kind, fault, old = job
            with World(shell, pkg=kind) as w, site() as base:
                folder = KINDS[kind][0]
                self.has(w, kind, old).has_settings(folder)
                trap = "#!/bin/sh\necho started >>/world/started\n"
                w.program(f"{folder}/bko-holt", trap)
                if fault == "missing":
                    os.unlink(f"{w.dir}{folder}/bko-backup")
                elif fault == "short":
                    w.program(f"{folder}/bko-backup", trap)
                elif fault == "folder":
                    shutil.rmtree(w.dir + folder)
                elif fault == "sums":
                    w.write(f"{folder}/SHA256SUMS", "")
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 0, "BackOtter 1.2.0 is installed.")
                self.assertFalse(w.there("/world/started"))
                self.is_whole(w, folder, "1.2.0")
                self.assertEqual([x.split()[0] for x in base.lines], ["/release/1.2.0/" + {"deb": R2.deb, "rpm": R2.rpm, "tar": R2.tar}[KINDS[kind][2]]])
                if kind in ("dnf", "zypper"):
                    word = {"1.0.0": "install", "1.2.0": "reinstall"}[old]
                    call = self.manager(w, kind)
                    self.assertIn({"zypper": " install -f " if word == "reinstall" else " install back",
                                   "dnf": f" {word} "}[kind], call)

        both([(s, k, f, v) for s in SHELLS for k in KINDS for f in ("missing", "short", "folder", "sums") for v in ("1.0.0", "1.2.0")], one)

    def test_the_shipped_copy_checks_nothing_by_itself(self):
        def one(shell):
            with World(shell) as w, site() as base:
                for word in ("install", "try", "image"):
                    self.ok(w.run(word, "--yes", base=base), 3, "Use the script from the site: curl -fsSL https://kotter.dev/sh | sh")
                w.has_package("1.0.0")
                w.write(f"{P}/rustic-bko", "bad")
                self.ok(w.run("install", "--yes", base=base), 3, "Use the script from the site")
                self.assertEqual((base.lines, w.calls()), ([], []))

        self.in_shells(one)

    def test_older_on_purpose(self):
        def one(shell, kind):
            with World(shell, pkg=kind) as w, site() as base:
                folder = KINDS[kind][0]
                self.has(w, kind, "1.2.0").has_settings(folder)
                w.write(f"{STATE}/release-seen", "5\n")
                asked = w.run("install", "--version", "1.0.0", base=base,
                              tty=[("Go on? [y/N]", "")])
                self.ok(asked, 0, "1.0.0 is older than the BackOtter here (1.2.0)", "Nothing was changed")
                self.is_whole(w, folder, "1.2.0")
                self.ok(w.run("install", "--version", "1.0.0", "--yes", base=base), 0, "Run now: sudo bko-backup status", "BackOtter 1.0.0 is installed.")
                self.is_whole(w, folder, "1.0.0")
                self.assertIn("/release/1.0.0/latest.json", base.lines[-3])
                if kind in ("dnf", "zypper"):
                    self.assertIn({"dnf": " downgrade ", "zypper": " --oldpackage "}[kind], self.manager(w, kind))
                self.ok(w.run("install", "--version", "1.1.1", "--yes", base=base), 1, "The list of BackOtter 1.1.1 couldn't be downloaded")
                # And up again.
                self.ok(w.run("install", "--yes", base=base), 0, "BackOtter 1.2.0 is installed.")

        self.everywhere(one)

    def test_another_version_than_asked_for(self):
        with World() as w, site(swap=[(n, R2.at(n)) for n in ("latest.json", "latest.json.minisig")]) as base:
            w.has_package("1.1.0")
            self.ok(w.run("install", "--version", "1.0.0", "--yes", base=base), 1, "The site gave version 1.2.0 where 1.0.0 was asked for")
            self.is_whole(w, P, "1.1.0")

    def test_older_by_accident(self):
        def one(shell):
            # The site offers an old one.
            with World(shell) as w, site(OLD) as base:
                w.has_package("1.2.0")
                before = w.state()
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 3, "an old release was offered", "Nothing was changed.")
                self.assertEqual({p: v for p, v in w.state().items() if not p.startswith(("/home", "/var/cache"))},
                                 {p: v for p, v in before.items() if not p.startswith(("/home", "/var/cache"))})
            # An old saved script, after a removal and with a damaged copy.
            for pkg in ("deb", "none"):
                with World(shell, pkg=pkg) as w, site(OLD) as base:
                    w.write(f"{STATE}/release-seen", "5\n")
                    if pkg == "none":
                        w.has_tarball("1.2.0")
                        w.write(f"{T}/bko-holt", "bad")
                    self.ok(w.run("install", "--yes", script=OLD.script, base=base), 3, "release 3, but this computer has already seen release 5",
                            "--version 1.0.0")
                    self.ok(w.run("install", "--yes", "--version", "1.0.0", script=OLD.script, base=base), 0, "BackOtter 1.0.0 is installed.")
                    w.write(f"{STATE}/release-seen", "many\n")
                    w.write(f"{KINDS[pkg][0]}/bko-holt", "bad")
                    self.ok(w.run("install", "--yes", script=OLD.script, base=base), 1, "release-seen isn't a whole number")
            # The package's database knows a newer one.
            with World(shell) as w, site(OLD) as base:
                w.has_package("1.2.0")
                w.write(f"{P}/bko-holt", "bad")
                self.ok(w.run("install", "--yes", script=OLD.script, base=base), 3, "has the package of 1.2.0")
            with World(shell) as w, site() as base:
                self.ok(w.run("install", "--yes", "--version", "9.9.9", script=R2.script, base=base), 3,
                        "can check only BackOtter 1.2.0", "https://kotter.dev/release/9.9.9/sh")

        self.in_shells(one)

    def test_switch(self):
        def one(job):
            shell, (kind, to_package, old, cron) = job
            with World(shell, pkg=kind, systemd=not cron) as w, site() as base:
                was, now = (T, P) if to_package else (P, T)
                (w.has_tarball if to_package else w.has_package)(old)
                w.has_settings(was, cron)
                self.ok(w.run("install", "--yes", "--package" if to_package else "--tarball", base=base), 0,
                        f"The daily backups now start {now}/bko-backup.", "Your settings and daily backups go on.", no=(OFF,))
                self.is_whole(w, now, "1.2.0")
                self.assertFalse(w.there(was))
                file = CRON if cron else SERVICE
                self.assertEqual(w.read(file), (CRON_TEXT if cron else SERVICE_TEXT).format(exe=now + "/bko-backup"))
                self.assertEqual(os.stat(w.dir + file).st_mode & 0o7777, 0o644)
                self.assertEqual(w.there(TIMER), not cron)
                self.assertEqual(w.there("/usr/sbin/bko-backup"), to_package)
                self.assertEqual(w.there("/usr/local/sbin/bko-backup"), not to_package)
                self.assertEqual(sorted(os.listdir(w.dir + os.path.dirname(file))),
                                 ["bko-backup"] if cron else ["bko-backup.service", "bko-backup.timer", "timers.target.wants"])
                self.assertEqual(w.calls("stop"), [])
                self.ok(w.run("install", "--yes", base=base), 0, "up to date")

        table = [(k, way, v, c) for k in ("deb", "dnf") for way in (True, False) for v in ("1.0.0", "1.2.0") for c in (False, True)]
        both([(s, t) for s in SHELLS for t in table], one)

    def test_switch_is_asked(self):
        def one(shell):
            with World(shell) as w, site() as base:
                w.has_tarball("1.0.0")
                r = self.ok(w.run("install", "--yes", base=base), 0)   # --yes never switches
                self.assertFalse(w.there(P), r)
                asked = "A package for this system exists too. New versions then come with your system's updates. Switch to it? [Y/n]"
                self.ok(w.run("install", base=base, tty=[(asked, "n"), ("Download it?", "n")]), 0, "up to date")
                self.assertFalse(w.there(P))
                self.ok(w.run("install", base=base, tty=[(asked, ""), ("Go on?", "y"), ("Download it?", "n")]), 0)
                self.assertFalse(w.there(T))
                self.is_whole(w, P, "1.2.0")

        self.in_shells(one)

    def test_both(self):
        def one(shell):
            for answer, kept, gone in (("", P, T), ("n", T, P)):
                with World(shell) as w, site() as base:
                    w.has_tarball("1.2.0").has_package("1.2.0").has_settings(gone)
                    before = w.state()
                    self.ok(w.run("install", "--yes", base=base), 3, "installed twice", "--package or --tarball")
                    self.assertEqual(w.state(), before)
                    self.ok(w.run("install", base=base, tty=[("Keep the package?", answer), ("Download it?", "n")]), 0)
                    self.assertFalse(w.there(gone))
                    self.is_whole(w, kept, "1.2.0")
                    self.assertIn(f"{kept}/bko-backup run", w.read(SERVICE))
                    self.assertFalse(any(".deb" in x or ".tar" in x for x in base.lines))

        self.in_shells(one)

    def test_failures(self):
        with World() as w, site() as base:
            w.standin("apt-get", LOG + 'echo "E: broken" >&2\nexit 100\n')
            self.ok(w.run("install", "--yes", script=R2.script, base=base), 1, "E: broken", "apt-get failed")
            self.assertEqual(w.names(D), [".lock", R2.deb])   # kept: the next run needn't download it again
        with World(pkg="none") as w, site() as base:
            for status, want in ((3, 3), (4, 4), (1, 1), (126, 1)):
                w.write("/world/install-status", f"{status}\n")
                self.ok(w.run("install", "--yes", script=R2.script, base=base), want, "isn't installed")
        with World() as w, site() as base:
            w.has_package("1.0.0")
            w.write("/world/enabled", "enabled\n")
            w.standin("systemctl", LOG + 'log "systemctl $*"\ncase $* in is-enabled*) cat /world/enabled; echo disabled >/world/enabled ;; esac\n')
            self.ok(w.run("install", "--yes", base=base), 1, 'The daily timer was "enabled" and isn\'t any more')

    def test_rpm_lists_it_twice(self):
        with World(pkg="dnf") as w, site() as base:
            w.has_package("1.2.0")
            w.write("/world/db/versions", "1.0.0\n1.2.0\n")
            w.write("/world/put", "exit 0\n")
            self.ok(w.run("install", "--yes", base=base), 1, "more than once", "sudo rpm -e backotter-")


# ---- The system's own updates ----

class Updates(LinuxCase):
    """The source file, rpm's keys, and what is said about new versions."""

    COMES = "New versions come when you update your system. The rescue image doesn't: then run backotter-get image."
    NOT_YET = "BackOtter 1.2.0 is installed, but your system doesn't get its updates yet. Run this again."
    ASKED = "Add them to your system's updates? [Y/n]"
    FETCH = {"dnf": "dnf umask=0022 -y --disablerepo=* --enablerepo=backotter --setopt=backotter.skip_if_unavailable=0 makecache",
             "zypper": "zypper umask=0022 --non-interactive refresh backotter"}

    def everywhere(self, work, kinds=tuple(SOURCES)):
        both([(s, k) for s in SHELLS for k in kinds], lambda j: work(*j))

    def source(self, kind, address):
        return rd(os.path.join(WT, "stick", os.path.basename(SOURCES[kind]))).replace("https://kotter.dev", address)

    def test_added_by_the_first_install(self):
        def one(shell, kind):
            with World(shell, pkg=kind) as w, site() as base:
                file = SOURCES[kind]
                manager = {"deb": "apt-get"}.get(kind, kind)
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 0, self.COMES,
                        f"then root installs it with {manager}, and adds BackOtter to your system's updates ({file}).")
                self.assertEqual(w.read(file), self.source(kind, base.removesuffix("/release")))
                self.assertEqual(os.stat(w.dir + file).st_mode & 0o7777, 0o644)
                self.assertEqual(w.names(os.path.dirname(file)), [os.path.basename(file)])
                self.assertEqual(w.read("/world/db/keys"), "" if kind == "deb" else KEY)
                self.assertEqual([c for c in w.calls() if c in self.FETCH.values()], [self.FETCH[kind]] if kind in self.FETCH else [])
                # An upgrade adds nothing, and doesn't say that it does.
                with site(R3) as new:
                    self.ok(w.run("install", "--yes", base=new), 0, "BackOtter 1.10.0 is installed.", self.COMES, no=("adds BackOtter",))
                self.assertEqual(w.read(file), self.source(kind, base.removesuffix("/release")))

        self.everywhere(one)

    def test_added_again(self):
        """The same version is here, and no source file, perhaps with a killed script's unfinished one."""
        def one(shell, kind):
            with World(shell, pkg=kind) as w, site() as base:
                file = SOURCES[kind]
                w.has_package("1.2.0").has_settings(P)
                os.unlink(w.dir + file)
                w.write(f"{os.path.dirname(file)}/.{os.path.basename(file)}.bko-new", "half")
                here = "BackOtter 1.2.0 is here, but your system doesn't get its new versions yet."
                before = {p: v for p, v in w.state().items() if p.startswith("/etc")}
                self.ok(w.run("install", base=base), 2, here, "--yes")
                self.ok(w.run("install", base=base, tty=[(self.ASKED, "n")]), 0, here, "Nothing was changed.")
                self.assertEqual({p: v for p, v in w.state().items() if p.startswith("/etc")}, before)
                self.ok(w.run("install", base=base, tty=[(self.ASKED, ""), ("Download it?", "n")]), 0,
                        "As root: adding BackOtter to your system's updates.", "Your settings and daily backups go on.", self.COMES)
                self.assertEqual((w.names(os.path.dirname(file)), w.read(file)),
                                 ([os.path.basename(file)], self.source(kind, base.removesuffix("/release"))))
                self.ok(w.run("install", "--yes", base=base), 0, "is up to date")
                os.unlink(w.dir + file)
                self.ok(w.run("install", "--yes", base=base), 0, self.COMES, no=("[Y/n]",))
                self.assertTrue(w.there(file))
                self.assertEqual([c for c in w.calls() if " /" in c and c.startswith(("apt-get", "dnf", "zypper"))], [])   # (no package)

        self.everywhere(one)

    def test_the_users_changes_stay(self):
        """Turned off in the file, or for dnf 5 in its own: nothing is asked or fetched, and the note says where."""
        over = "/etc/dnf/repos.override.d/99-config_manager.repo"
        table = [  # (kind, was and now in the source file, another file, whether it is on, the file that is named)
            ("deb", "Types:", "Enabled: no\nTypes:", None, False), ("deb", "Types:", "enabled:  False\nTypes:", None, False),
            ("deb", "Types:", "ENABLED: disable\nTypes:", None, False), ("deb", "Types:", "Enabled: without\nTypes:", None, False),
            ("deb", "\n", "\n#", None, False), ("dnf", "\n", "\n#", None, False),   # (each line a comment)
            ("deb", "Types:", "Enabled: yes\nTypes:", None, True), ("dnf", "enabled=1", "enabled=0", None, False),
            ("dnf", "enabled=1", "enabled = False", None, False), ("zypper", "enabled=1", "enabled=0", None, False),
            ("zypper", "gpgcheck=1\nrepo", "priority=90\ngpgcheck=1\nrepo", None, True),
            ("dnf", "", "", "[fedora]\nenabled=0\n[backotter]\npriority=3\nenabled=0\n[x]\nenabled=1\n", False),
            ("dnf", "", "", "[fedora]\nenabled=0\n\n[backotter]\npriority=3\n[x]\nenabled=0\n", True),
            ("dnf", "enabled=1", "enabled=0", "[backotter]\nenabled=1\n", True),
            ("dnf", "enabled=1", "enabled=0", "[backotter]\npriority=10\n", "the source file"),
        ]

        def one(job):
            shell, (kind, was, now, other, on) = job
            with World(shell, pkg=kind) as w, site() as base:
                file = SOURCES[kind]
                w.has_package("1.0.0")
                text = w.read(file).replace(was, now, -1 if was == "\n" else 1) if was else w.read(file)
                w.write(file, text)
                if other:
                    w.write(over, other)
                named, on = over if other and not on else file, on is True
                off = f"BackOtter's updates are turned off in {named}. To upgrade, run backotter-get install."
                self.ok(w.run("install", "--yes", base=base), 0, self.COMES if on else off, no=("adds BackOtter", off if on else self.COMES))
                self.assertEqual(w.read(file), text)
                self.assertEqual([c for c in w.calls() if c in self.FETCH.values()], [self.FETCH[kind]] if on and kind in self.FETCH else [])
                self.ok(w.run("install", "--yes", base=base), 0, "is up to date")

        both([(s, t) for s in SHELLS for t in table], one)

    def test_an_older_version(self):
        def one(shell, kind):
            with World(shell, pkg=kind) as w, site() as base:
                w.has_package("1.2.0")
                stop = {"deb": "Enabled: no"}.get(kind, "enabled=0")
                self.ok(w.run("install", "--yes", "--version", "1.0.0", base=base), 0, "Your system's next update brings the newest version again. "
                        f'To stay with 1.0.0, write "{stop}" in {SOURCES[kind]}.', no=(self.COMES,))

        self.everywhere(one)

    def test_where_none_fits(self):
        """No folder for the source file, or a package that has no key: the install is good, and adds nothing."""
        def one(shell, kind):
            folder = os.path.dirname(SOURCES[kind])
            with World(shell, pkg=kind) as w, site() as base:
                os.rmdir(w.dir + folder)
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 0,
                        "New versions don't come with your system's updates. To upgrade, run backotter-get install.", no=("adds BackOtter",))
                self.assertFalse(w.there(folder))
                self.ok(w.run("install", "--yes", base=base), 0, "is up to date")
            with World(shell, pkg=kind) as w, site() as base:
                w.write("/world/put", PUT + f"rm {KEY_FILE}\n")
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 0, "New versions don't come with")
                self.assertEqual(w.names(folder), [])
                self.ok(w.run("install", "--yes", base=base), 0, "is up to date")

        self.everywhere(one)

    def test_rpms_keys(self):
        """Every install leaves the package's keys alone in rpm, of those with our name; a removal leaves none."""
        others = "bbbb2222-10 BackOtter packages 2\ncccc3333-10 Another <a@b>\ndddd4444-10 My BackOtter packages\n"
        old = "eeee5555-10 BackOtter packages\nffff6666-10 BackOtter packages\n"
        caches = [f"/var/cache/{d}/backotter-1a2b" for d in ("dnf", "libdnf5")]

        def one(job):
            shell, kind, fails = job
            with World(shell, pkg=kind) as w, site() as base:
                w.has_package("1.0.0")
                w.write("/world/db/keys", old + others)
                for d in caches:
                    w.write(f"{d}/pubring/x", "x")
                w.write("/var/cache/dnf/fedora-1a2b/x", "x")
                if fails:
                    w.write("/world/rpm-e-fails", "")
                r = self.ok(w.run("install", "--yes", base=base), 0, self.COMES, no=("an old way",))
                self.assertEqual(sorted(w.read("/world/db/keys").splitlines()), sorted((KEY + others).splitlines()), r)
                self.assertEqual(bool(w.calls("rpmkeys")), fails)
                self.assertEqual([d for d in caches if w.there(d)], [])
                self.assertTrue(w.there("/var/cache/dnf/fedora-1a2b/x"))
                self.ok(w.run("remove", "--yes"), 0, "BackOtter is removed.")
                self.assertEqual(sorted(w.read("/world/db/keys").splitlines()), sorted(others.splitlines()))

        both([(s, k, f) for s in SHELLS for k in ("dnf", "zypper") for f in (False, True)], one)

    def test_rpm_keeps_or_takes_no_key(self):
        def one(shell, kind):
            with World(shell, pkg=kind) as w, site() as base:
                w.write("/world/no-import", "")
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 1, "rpm: no import", self.NOT_YET)
                self.is_whole(w, P, "1.2.0")
                self.assertFalse(w.there(SOURCES[kind]))
                os.unlink(w.dir + "/world/no-import")
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 0, self.COMES)
                for n in ("rpm-e-fails", "no-delete"):
                    w.write("/world/" + n, "")
                with site(R3) as new:
                    self.ok(w.run("install", "--yes", base=new), 1, "rpmkeys: it stays", self.NOT_YET.replace("1.2.0", "1.10.0"))
                    self.is_whole(w, P, "1.10.0")
                self.ok(w.run("remove", "--yes"), 0, "rpm still has BackOtter's key", "BackOtter is removed.")
            # Where the source file is there already, the next run also finds that rpm lacks the key.
            with World(shell, pkg=kind) as w, site() as base:
                w.has_package("1.0.0")
                w.write("/world/no-import", "")
                self.ok(w.run("install", "--yes", base=base), 1, self.NOT_YET)
                os.unlink(w.dir + "/world/no-import")
                self.ok(w.run("install", "--yes", base=base), 0, "is up to date", no=("doesn't get",))
                self.assertEqual(w.read("/world/db/keys"), KEY)

        self.everywhere(one, ("dnf", "zypper"))

    def test_an_old_key_beside_an_up_to_date_package(self):
        """The package manager alone brought the new version: the old key, perhaps a stolen one, goes all the same."""
        old = "eeee5555-10 BackOtter packages\n"

        def one(job):
            shell, kind, keys, off = job
            with World(shell, pkg=kind) as w, site() as base:
                w.has_package("1.2.0").has_settings(P)
                w.write("/world/db/keys", keys)
                if off:
                    w.write(SOURCES[kind], w.read(SOURCES[kind]).replace("enabled=1", "enabled=0"))
                before = {p: v for p, v in w.state().items() if p.startswith(("/etc", "/usr"))}
                with open(w.dir + RUN_LOCK) as f:
                    fcntl.flock(f, fcntl.LOCK_EX)
                    self.ok(w.run("install", "--yes", base=base), 4, "is running now")
                self.assertEqual(w.read("/world/db/keys"), keys)
                self.ok(w.run("install", base=base), 0, "BackOtter 1.2.0 of 2026-12-29 is up to date.", no=("doesn't get", "[Y/n]"))
                self.assertEqual(w.read("/world/db/keys"), KEY)
                self.assertEqual({p: v for p, v in w.state().items() if p.startswith(("/etc", "/usr"))}, before)
                self.assertEqual([c for c in w.calls() if c.startswith((kind, "apt-get"))], [] if off else [self.FETCH[kind]])
                w.write("/world/no-import", "")
                self.ok(w.run("install", "--yes", base=base), 1, "rpm: no import", self.NOT_YET, no=("is up to date",))

        both([(s, k, x, o) for s in SHELLS for k in ("dnf", "zypper") for x in (old, old + KEY) for o in (False, True)], one)

    def test_the_key_file_is_gone(self):
        """The same version is put in again, which brings the key file back."""
        def one(job):
            shell, kind, data = job
            with World(shell, pkg=kind) as w, site() as base:
                w.has_package("1.2.0").has_settings(P)
                os.unlink(w.dir + KEY_FILE)
                if data is not None:
                    w.write(KEY_FILE, data)
                self.ok(w.run("install", "--yes", base=base), 0, "BackOtter 1.2.0 is installed.", self.COMES, no=("is up to date",))
                self.assertIn(KEY, w.read(KEY_FILE))
                self.ok(w.run("install", "--yes", base=base), 0, "is up to date")

        both([(s, k, d) for s in SHELLS for k in SOURCES for d in (None, "")], one)

    def test_a_system_that_takes_only_known_keys(self):
        """rpm has the key before the package comes.  Without cpio the manager refuses; elsewhere nothing is lost."""
        def one(shell, kind):
            for strict, cpio in ((True, True), (True, False), (False, False)):
                with World(shell, pkg=kind) as w, site() as base:
                    if strict:
                        w.write("/world/strict", "")
                    if not cpio:
                        os.unlink(w.dir + "/usr/bin/cpio")
                    r = w.run("install", "--yes", script=R2.script, base=base)
                    if strict and not cpio:
                        self.ok(r, 1, "its key isn't known", f"{kind} failed")
                    else:
                        self.ok(r, 0, self.COMES, no=("cpio",))
                        self.assertEqual(w.read("/world/db/keys"), KEY)

        self.everywhere(one, ("dnf", "zypper"))

    def test_the_list_cannot_be_loaded(self):
        def one(shell, kind):
            with World(shell, pkg=kind) as w, site() as base:
                w.write("/world/refresh-status", "1\n")
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 0, "BackOtter's package list couldn't be loaded now", self.COMES)
                self.assertTrue(w.there(SOURCES[kind]))

        self.everywhere(one, ("dnf", "zypper"))

    def test_the_plain_programs(self):
        """To them the source file goes, and rpm's key; back to the package both come."""
        def one(shell, kind):
            with World(shell, pkg=kind) as w, site() as base:
                w.has_package("1.2.0")
                self.ok(w.run("install", "--yes", "--tarball", base=base), 0, no=(self.COMES, "your system's updates"))
                self.assertEqual((w.names(os.path.dirname(SOURCES[kind])), w.there(KEY_FILE), w.read("/world/db/keys")), ([], False, ""))
                self.ok(w.run("install", "--yes", "--package", base=base), 0, self.COMES)
                self.assertEqual((w.there(SOURCES[kind]), w.there(KEY_FILE)), (True, True))

        self.everywhere(one)


# ---- 6. What root trusts ----

class Root(LinuxCase):
    def test_a_file_swapped_after_the_copy(self):
        """The user's file is changed as soon as root has copied it: root goes on with its copy."""
        def one(job):
            shell, signed = job
            with World(shell) as w, site() as base:
                if signed:
                    w.has_package("1.0.0")
                w.standin("cp", '/tools/cp "$@" || exit 1\ncase $1 in /home/*.deb) echo swapped >"$1" ;; esac\n')
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 0, "BackOtter 1.2.0 is installed.")
                self.is_whole(w, P, "1.2.0")

        both([(s, g) for s in SHELLS for g in (True, False)], one)

    def test_a_file_swapped_before_the_copy(self):
        def one(job):
            shell, signed, pkg = job
            with World(shell, pkg=pkg) as w, site() as base:
                if signed:
                    (w.has_tarball if pkg == "none" else w.has_package)("1.0.0")
                before = w.state()
                w.standin("cp", 'case $1 in /home/*.json*) ;; /home/*) echo swapped >"$1" ;; esac\nexec /tools/cp "$@"\n')
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 1, "isn't the released file")
                self.assertEqual({p: v for p, v in w.state().items() if p.startswith(("/usr", "/world"))},
                                 {p: v for p, v in before.items() if p.startswith(("/usr", "/world"))})
                self.assertEqual(w.calls("apt-get"), [])

        both([(s, g, k) for s in SHELLS for g in (True, False) for k in ("deb", "none")], one)

    def test_a_false_list(self):
        def one(shell):
            with World(shell) as w, site() as base:
                w.has_package("1.0.0")
                w.write("/world/keys", "key2\n")
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 1, "isn't signed", "Nothing was changed")
                self.assertEqual(len(base.lines), 2)
                w.write("/world/keys", "key1\n")
                # Root checks again by itself: the list is swapped between its two steps.
                w.standin("curl", '/real/curl "$@"; s=$?\ncase $* in *.deb*) echo x >>/home/u/.cache/backotter/latest.json ;; esac\nexit $s\n')
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 1, "isn't signed")
                self.is_whole(w, P, "1.0.0")

        self.in_shells(one)

    def test_a_list_with_a_bad_line(self):
        def one(job):
            shell, (was, now) = job
            with World(shell) as w, site() as base:
                text = R2.script.replace(was, now)
                self.assertNotEqual(text, R2.script)
                self.ok(w.run("install", "--yes", script=text, base=base), 1, "a line that this script can't read")
                self.assertEqual((base.lines, w.calls()), ([], []))

        size, digest = len(R2.data[R2.deb]), sha(R2.data[R2.deb])
        table = [(f" {R2.deb} ", " ../../etc/x "), (f" {R2.deb} ", " a/../../x "), (f" {R2.deb} ", " -x "), (digest, digest[:-1]), (digest, digest[:-1] + "G"),
                 (f" {size} ", " 12x "), (f"amd64 1.2.0 {size}", f"amd64 1.2 {size}"), (f" https://files.invalid/{R2.deb}", "")]
        both([(s, t) for s in SHELLS for t in table], one)

    def test_root_takes_only_what_the_list_names(self):
        """Root's text alone, given other words than the user's part gives."""
        def one(shell):
            with World(shell) as w:
                w.has_package("1.0.0")
                folder = "/home/u/from"
                os.mkdir(w.dir + folder)
                for n in (R2.deb, R2.tar, R2.image, "latest.json", "latest.json.minisig"):
                    shutil.copy(R2.at(n), w.dir + folder)
                for words, said in (
                    (["install", "deb", folder, R2.image, "1.2.0", "no", "signed"], f"The release doesn't list {R2.image}"),
                    (["install", "deb", folder, R2.deb, "1.3.0", "no", "signed"], f"The release doesn't list {R2.deb}"),
                    (["image", folder, R2.deb, "1.2.0", "no"], f"The release doesn't list {R2.deb}"),
                    (["install", "deb", folder, f"../from/{R2.deb}", "1.2.0", "yes", "sum", sha(R2.data[R2.deb]), "5"], "not a file's name"),
                    (["image-kept", folder, "../../x", "1.2.0", "no"], "The release doesn't list ../../x"),
                    (["other"], "no such action"),
                ):
                    self.ok(w.run("", "https://kotter.dev", *words, script=root_text()), 9, said)
                    self.is_whole(w, P, "1.0.0")
                for address in ("http://x\nSigned-By: /tmp/k", "http://x y", "http://x/$y", "http://x%0a"):
                    self.ok(w.run("", address, "finish", "deb", script=root_text()), 9, "not an address")
                self.assertFalse([c for c in w.calls() if c.startswith("apt-get")])

        self.in_shells(one)

    def test_a_false_sh_in_path(self):
        with World() as w, site() as base:
            w.program("/home/u/bin/cat", '#!/real/dash\n[ -z "$ROOTED" ] || echo used >/world/false\nexec /tools/cat "$@"\n')
            w.program("/home/u/bin/sh", "#!/real/dash\necho used >/world/false\n")
            self.ok(w.run("install", "--yes", script=R2.script, base=base), 0)
            w.standin("sudo", AS_ROOT.replace("NAME", "sudo").replace("exec", "PATH=/home/u/bin:$PATH\nexport PATH\nexec"))
            self.ok(w.run("remove", "--yes", base=base), 0)
            self.assertFalse(w.there("/world/false"))

    def test_only_the_users_folder_is_named_to_root(self):
        """Root's part gets words, and one path of the user's: the folder of the downloads."""
        with World(pkg="none") as w, site() as base:
            w.standin("sudo", AS_ROOT.replace("NAME", "sudo").replace('$1"\n[', '$*"\n['))
            w.has_tarball("1.0.0")
            self.ok(w.run("install", "--yes", script=R2.script, base=base), 0)
            self.ok(w.run("image", "--yes", script=R2.script, base=base), 0)
            self.ok(w.run("try", "--yes", script=R2.script, base=base), 0)
            self.ok(w.run("remove", "--yes", script=R2.script, base=base), 0)
            calls = w.calls("sudo ")
            self.assertGreater(len(calls), 6)
            for c in calls:
                self.assertTrue(c.startswith("sudo /bin/sh -s -- sudo "), c)
                self.assertLessEqual(set(re.findall(r" (/\S*)", c)), {"/bin/sh", D}, c)

    def test_the_cache_must_be_roots(self):
        with World() as w, site() as base:
            os.makedirs(w.dir + "/var/cache/backotter")
            os.chmod(w.dir + "/var/cache/backotter", 0o777)
            self.ok(w.run("install", "--yes", script=R2.script, base=base), 1, "isn't a folder that only root can change")
            shutil.rmtree(w.dir + "/var/cache/backotter")
            os.symlink("/home/u", w.dir + "/var/cache/backotter")
            self.ok(w.run("install", "--yes", script=R2.script, base=base), 1, "or it is a link")
            self.assertFalse(w.there(P))

    def test_a_drive_mounted_in_the_work_folder(self):
        """rm would empty it."""
        def one(shell):
            with World(shell) as w, site() as base:
                w.has_package("1.0.0")
                w.write("/mnt/drive/precious", "x")
                os.makedirs(w.dir + CACHE + "/.work/try/mnt")
                os.chmod(w.dir + "/var/cache/backotter", 0o700)
                bind = f"mount --bind ROOT/mnt/drive ROOT{CACHE}/.work/try/mnt"
                self.ok(w.run("install", "--yes", base=base, before=bind), 1, f"Something is mounted on {CACHE}/.work/try/mnt",
                        "umount", "Nothing was removed")
                self.ok(w.run("remove", "--yes", base=base, before=bind), 1, "Something is mounted on")
                self.assertEqual(w.read("/mnt/drive/precious"), "x")
                self.is_whole(w, P, "1.0.0")
                self.ok(w.run("install", "--yes", base=base), 0)
                self.assertEqual(w.read("/mnt/drive/precious"), "x")
            for name in ("big disk", "back\\slash"):   # (the list of mounts writes these in another way)
                with World(shell) as w, site() as base:
                    w.write("/mnt/drive/precious", "x")
                    os.rmdir(w.dir + "/var/cache")
                    os.makedirs(f"{w.dir}/mnt/{name}/cache/backotter/images/.work/try/m", 0o700)
                    os.chmod(f"{w.dir}/mnt/{name}/cache/backotter", 0o700)
                    os.symlink(f"/mnt/{name}/cache", w.dir + "/var/cache")
                    bind = f"mount --bind ROOT/mnt/drive 'ROOT/mnt/{name}/cache/backotter/images/.work/try/m'"
                    self.ok(w.run("install", "--yes", script=R2.script, base=base, before=bind), 1, "a space or a backslash")
                    self.assertEqual((w.read("/mnt/drive/precious"), w.there(P)), ("x", False))

        self.in_shells(one)

    def test_noexec(self):
        with World(pkg="none") as w, site() as base:
            self.ok(w.run("install", "--yes", script=R2.script, base=base, before="mount -t tmpfs -o noexec,mode=755 x ROOT/var/cache"), 1,
                    "Programs can't be started from /var/cache/backotter")


    def test_settings_files_of_the_user(self):
        """The script as root, with the user's HOME: no program of root's obeys what that user can write."""
        def one(job):
            shell, get = job
            with World(shell, get=get) as w, site() as base:
                w.write("/home/u/.curlrc", f'url = "{base}/latest.json"\noutput = "/etc/evil"\n')
                w.write("/home/u/.config/curlrc", f'url = "{base}/latest.json"\noutput = "/etc/evil"\n')
                w.program("/home/u/pw", "#!/real/dash\necho used >/etc/evil\n")
                w.write("/home/u/.wgetrc", "use_askpass = /home/u/pw\n")
                w.write("/world/put", 'echo "HOME $HOME" >>/world/calls\n' + PUT)
                own = {"XDG_CONFIG_HOME": "/home/u/.config", "WGETRC": "/home/u/.wgetrc", "CURL_HOME": "/home/u"}
                for script in (R2.script, TEXT):   # by the sums, then by the signed list
                    self.ok(w.run("install", "--yes", script=script, base=base, root=True, env=own), 0)
                for n in (".curlrc", ".wgetrc", ".config/curlrc"):   # (the user's own programs do obey them)
                    os.unlink(w.dir + "/home/u/" + n)
                self.ok(w.run("install", "--yes", "--version", "1.0.0", script=TEXT, base=base), 0)
                self.assertFalse(w.there("/etc/evil"))
                self.assertEqual(w.calls("HOME "), ["HOME /root"] * 2)

        both([(s, g) for s in SHELLS for g in ("curl", "wget")], one)


# ---- The image ----

class Image(LinuxCase):
    def get(self, w, base, *words, status=0, args=(), no=(), **kw):
        return self.ok(w.run("image", "--yes", *args, base=base, **kw), status, *words, no=no)

    def is_kept(self, w, r):
        v = r.image_version
        self.assertEqual(w.names(f"{CACHE}/{v}"), [r.image, "latest.json", "latest.json.minisig"])
        self.assertEqual(rd(f"{w.dir}{CACHE}/{v}/{r.image}", "rb"), r.data[r.image])
        self.assertEqual(w.read(f"{CACHE}/{v}/latest.json"), r.lines)
        self.assertEqual(os.stat(f"{w.dir}{CACHE}/{v}").st_mode & 0o777, 0o700)
        self.assertEqual(os.stat(f"{w.dir}{CACHE}/{v}/{r.image}").st_mode & 0o777, 0o644)

    def test_kept_and_checked(self):
        def one(job):
            shell, kind = job
            with World(shell, pkg=kind) as w, site() as base:
                (w.has_tarball if kind == "none" else w.has_package)("1.2.0")
                self.get(w, base, "it belongs on a USB stick", f"To write a stick later: sudo bko-backup stick write {CACHE}/1.2.0/{R2.image}\n")
                self.is_kept(w, R2)
                self.assertEqual((w.names(CACHE), w.names(D)), ([".lock", "1.2.0"], [".lock", "latest.json", "latest.json.minisig"]))
                n = len(base.lines)
                self.get(w, base, "The rescue image 1.2.0 is here already, and checked.")
                self.assertEqual(len(base.lines), n + 2)
                self.ok(w.run("install", base=base, tty=[]), 0, "up to date", no=("Download it?",))

        both([(s, k) for s in SHELLS for k in ("deb", "none")], one)

    def test_a_damaged_one_is_fetched_again(self):
        def one(shell):
            with World(shell) as w, site() as base:
                w.has_package("1.2.0")
                self.get(w, base)
                w.write(f"{CACHE}/1.2.0/{R2.image}", "bad")
                self.get(w, base, "The kept image was damaged")
                self.is_kept(w, R2)
                # Another verify-release at work says nothing about the image: it stays.
                for name in ("verify-busy", "verify-status"):
                    w.write(f"/world/{name}", "4\n")
                    self.get(w, base, status=4)
                    self.is_kept(w, R2)

        self.in_shells(one)

    def test_one_of_another_release(self):
        """Signed and whole by the list beside it, but not the file that is released under this name now."""
        other = Release(os.path.join(TMP, "other"), "1.2.0", 4, image_size=1000)

        def one(shell):
            with World(shell) as w, site() as base:
                w.has_package("1.2.0")
                with site(other) as first:
                    self.get(w, first)
                self.is_kept(w, other)
                self.get(w, base, "The kept image was damaged")
                self.is_kept(w, R2)

        self.in_shells(one)

    def test_its_signature_is_renewed(self):
        """The key was changed: the same list, signed again, takes the old signature's place."""
        folder = os.path.join(TMP, "renewed")
        r = Release(folder, "1.2.0", 5, key="key2")

        def one(shell):
            with World(shell) as w:
                w.has_package("1.2.0")
                with site() as base:
                    self.get(w, base)
                w.write("/world/keys", "key2\n")
                with site(r) as base:
                    self.get(w, base, "is here already, and checked")
                    self.assertEqual([x for x in base.lines if ".img" in x], [])
                self.is_kept(w, r)
                self.assertEqual(w.read(f"{CACHE}/1.2.0/latest.json.minisig"), r.signature("key2"))

        self.in_shells(one)

    def test_one_of_an_earlier_version(self):
        """A release may offer an earlier one's image: it is fetched from that version's folder, and kept under it."""
        r = Release(os.path.join(TMP, "earlier"), "1.2.0", 5, image="1.0.0")

        def one(job):
            shell, installed = job
            with World(shell) as w, site(r) as base:
                if installed:
                    w.has_package("1.2.0")
                    self.get(w, base)
                    self.is_kept(w, r)
                else:
                    self.get(w, base, script=r.script)
                    self.assertEqual(rd(f"{w.dir}/home/u/{r.image}", "rb"), r.data[r.image])
                self.assertEqual(base.lines[-1].split()[0], f"/release/1.0.0/{r.image}")

        both([(s, i) for s in SHELLS for i in (True, False)], one)

    def test_two_are_kept(self):
        def one(shell):
            with World(shell) as w:
                w.has_package("1.0.0")
                w.write(f"{CACHE}/notes/mine", "x")
                os.chmod(w.dir + "/var/cache/backotter", 0o700)
                for r in (OLD, R2):
                    with site(r) as base:
                        self.get(w, base)
                with site() as base:   # the older one is used again, so it is no longer the oldest
                    self.get(w, base, "is here already", args=("--version", "1.0.0"))
                self.assertEqual(w.names(CACHE), [".lock", "1.0.0", "1.2.0", "notes"])
                with site(R3) as base:
                    self.get(w, base, "The older rescue image 1.2.0 is removed.")
                self.assertEqual(w.names(CACHE), [".lock", "1.0.0", "1.10.0", "notes"])
                self.is_kept(w, R3)

        self.in_shells(one)

    def test_the_one_just_got_stays_whatever_the_clock_says(self):
        def one(shell):
            with World(shell) as w:
                w.has_package("1.0.0")
                for n, r in enumerate((OLD, R2)):
                    with site(r) as base:
                        self.get(w, base)
                    ahead = time.time() + (n + 1) * 1e6
                    os.utime(f"{w.dir}{CACHE}/{r.v}", (ahead, ahead))
                with site(R3) as base:
                    self.get(w, base, "The older rescue image 1.0.0 is removed.")
                self.assertEqual(w.names(CACHE), [".lock", "1.10.0", "1.2.0"])
                self.is_kept(w, R3)

        self.in_shells(one)

    def test_a_failed_new_one_leaves_the_old(self):
        bad = os.path.join(TMP, "bad-image")
        with open(bad, "wb") as f:
            f.write(b"x" * len(R3.data[R3.image]))
        with World() as w:
            w.has_package("1.2.0")
            with site() as base:
                self.get(w, base)
            with site(R3, swap=[(R3.image, bad)]) as base:
                self.get(w, base, "isn't the released file", status=1)
            self.is_kept(w, R2)
            self.assertEqual(w.names(CACHE), [".lock", "1.2.0"])

    # The stick: asked for at a terminal only, and bko-backup's own answer is the script's.
    ASKED = "Write it to a USB stick now? That erases the stick. Plug it in first. [y/N]"
    LATER = "To write a stick later: sudo bko-backup stick write "

    def test_the_stick_is_offered(self):
        def one(job):
            shell, kind = job
            with World(shell, pkg=kind) as w, site() as base:
                (w.has_tarball if kind == "none" else w.has_package)("1.2.0")
                image = f"{CACHE}/1.2.0/{R2.image}"
                first = [("Download it?", "y")]
                for answer in ("", "n", "what", "EOF"):
                    asked = [*first, (self.ASKED, answer)] + ([(self.ASKED, "no")] if answer == "what" else [])
                    self.ok(w.run("image", base=base, tty=asked), 0, f"{self.LATER}{image}\n")
                    first = []
                self.get(w, base, f"{self.LATER}{image}\n", no=("[y/N]",))
                self.get(w, base, f"{self.LATER}{image}\n", no=("[y/N]",), tty=[])
                self.assertEqual(w.calls(" stick "), [])
                w.has_settings()
                self.ok(w.run("image", base=base, tty=[(self.ASKED, "y")]), 0, "As root: writing the USB stick.", "STICK HAS THE TERMINAL",
                        no=(self.LATER,))
                self.assertEqual(w.calls(" stick "), [f"{T if kind == 'none' else P}/bko-backup umask=0022 stick write {image}"])

        both([(s, k) for s in SHELLS for k in ("deb", "none")], one)

    def test_what_became_of_the_stick(self):
        def one(job):
            shell, status = job
            with World(shell) as w, site() as base:
                w.has_package("1.2.0")
                w.write("/world/stick-status", f"{status}\n")
                r = w.run("image", base=base, tty=[("Download it?", "y"), (self.ASKED, "yes")])
                self.ok(r, 1 if status == 5 else status)
                self.assertEqual(self.LATER in r.err, status not in (0, 5), r)
                self.is_kept(w, R2)

        both([(s, n) for s in SHELLS for n in (0, 1, 2, 3, 4, 5)], one)

    def test_ctrl_c_at_the_stick_is_bko_backups(self):
        def one(shell):
            with World(shell) as w, site() as base:
                w.has_package("1.2.0")
                w.write("/world/stick-waits", "")
                self.ok(w.run("image", base=base, tty=[("Download it?", "y"), (self.ASKED, "y"), ("Type ERASE", "INT")]), 1,
                        "the stick stopped", self.LATER)
                self.ok(w.run("image", base=base, tty=[(self.ASKED, "INT")]), 130, no=(self.LATER,))

        self.in_shells(one)

    def test_a_bko_backup_that_cannot_write_sticks(self):
        def one(shell):
            with World(shell) as w, site() as base:
                w.has_package("1.2.0")
                w.write("/world/no-stick-write", "")
                self.ok(w.run("image", base=base, tty=[("Download it?", "y")]), 0,
                        "can't write a stick yet. Upgrade it, then run this again: backotter-get install", no=("[y/N]", self.LATER))
                self.assertEqual(w.calls(" stick "), [])
                self.is_kept(w, R2)

        self.in_shells(one)

    def test_to_a_folder(self):
        def one(shell):
            with World(shell) as w, site() as base:
                w.has_package("1.0.0")
                os.makedirs(w.dir + "/home/u/a b")
                self.get(w, base, "is /home/u/a b/" + R2.image, args=("--to", "a b"))
                self.assertEqual(w.names("/home/u/a b"), [R2.image])
                itself = "can write the stick itself once it is installed: backotter-get image"
                self.get(w, base, "is here already", itself, args=("--to", "a b"))
                self.get(w, base, "xz -d", args=("--platform", "freebsd"), no=(itself,))
                self.get(w, base, "no rescue image for haiku on amd64 yet", args=("--platform", "haiku"))
                self.assertEqual((w.names(CACHE), w.names("/home/u")), ([".lock"], [".cache", "a b", R2.xz]))

        self.in_shells(one)


# ---- Try it ----

class Try(LinuxCase):
    def test_without_a_terminal(self):
        def one(job):
            shell, installed, dump = job
            with World(shell) as w, site() as base:
                if installed:
                    w.has_tarball("1.0.0")
                if dump:
                    w.write("/world/dump-status", "3\n")
                before = {p: v for p, v in w.state().items() if not p.startswith("/home")}
                r = self.ok(w.run("try", "--yes", script=R2.script, base=base), dump)
                self.assertEqual(r.out, "" if dump else '{"layout": "%s"}\n' % ("1.0.0" if installed else "1.2.0"))
                self.assertEqual({p: v for p, v in w.state().items() if not p.startswith("/home")}, before)
                self.assertEqual(len(base.lines), 0 if installed else 1)
                self.assertEqual(w.names(D), None if installed else [".lock"])

        both([(s, i, d) for s in SHELLS for i in (True, False) for d in (0, 3)], one)

    def test_shell(self):
        def one(shell):
            with World(shell) as w, site() as base:
                asks = [("Go on?", "y"), ("Open a shell as root", "y"), ("needs an install and setup", f"pwd; command -v rustic-bko; umask; flock -n {CACHE}/.lock true; echo lock-$?"),
                        ("lock-1", f"ls {CACHE}/.work/try"), ("shell", "exit")]
                r = self.ok(w.run("try", script=R2.script, base=base, tty=asks), 0, "As root: a shell to try the programs.", "\n/root\n", "\n0022\n",
                            f"{CACHE}/.work/try/programs/backotter-backup-1.2.0-linux-amd64/linux-amd64/rustic-bko", "layout.json")
                self.assertFalse(w.there("/var/cache/backotter"), r)
            with World(shell) as w, site() as base:
                self.ok(w.run("try", script=R2.script, base=base, tty=[("Go on?", "y"), ("Open a shell", "n")]), 0)
                self.assertFalse(w.there("/var/cache/backotter"))
                self.ok(w.run("try", script=R2.script, base=base, tty=[("Go on?", "y"), ("Open a shell", "INT")]), 130)
                self.assertFalse(w.there("/var/cache/backotter"))
                self.ok(w.run("try", script=R2.script, base=base, tty=[("Go on?", "n")]), 0, "Nothing was changed.")

        self.in_shells(one)

    def test_a_drive_mounted_from_the_shell(self):
        def one(shell):
            with World(shell) as w, site() as base:
                w.write("/mnt/drive/precious", "x")
                self.ok(w.run("try", script=R2.script, base=base, tty=[
                    ("Go on?", "y"), ("Open a shell", "y"), ("needs an install", f"mount --bind /mnt/drive {CACHE}/.work/try/programs && echo is-$((1+1))"),
                    ("is-2", "exit")]), 1, f"Something is mounted on {CACHE}/.work/try/programs", "Nothing was removed")
                self.assertEqual(w.read("/mnt/drive/precious"), "x")
                self.ok(w.run("try", "--yes", script=R2.script, base=base), 0)
                self.assertFalse(w.there("/var/cache/backotter"))

        self.in_shells(one)

    def test_images_stay(self):
        with World() as w, site() as base:
            w.write(f"{CACHE}/1.0.0/{OLD.image}", "x")
            w.write("/var/cache/backotter/rustic/x", "x")
            os.chmod(w.dir + "/var/cache/backotter", 0o700)
            self.ok(w.run("try", "--yes", script=R2.script, base=base), 0)
            self.assertEqual((w.names(CACHE), w.names("/var/cache/backotter")), ([".lock", "1.0.0"], ["images", "rustic"]))


# ---- 8. Remove ----

class Remove(LinuxCase):
    def test_the_package_leaves_files(self):
        with World() as w, site() as base:
            w.has_package("1.2.0")
            w.write("/world/drop", "exit 0\n")
            self.ok(w.run("remove", "--yes", base=base), 1, f"{P} still has BackOtter's files", no=("is removed",))

    def test_what_a_cut_rpm_left(self):
        """rpm writes NAME;NUMBER first; a killed one's stays, until the script has worked with rpm again."""
        left = [f"{P}/bko-holt;5f1c2d3e", f"{P}/SHA256SUMS;0a0b0c0d", "/usr/bin/backotter-get;5f1c2d3e", "/usr/sbin/bko-backup;5f1c2d3e",
                "/usr/share/licenses/backotter/LICENSE;5f1c2d3e", KEY_FILE + ";5f1c2d3e"]
        for pkg in ("dnf", "zypper"):
            with self.subTest(pkg=pkg), World(pkg=pkg) as w, site() as base:
                w.has_package("1.0.0")
                for p in left + [f"{P}/notes;1"]:
                    w.write(p, "x")
                self.ok(w.run("install", "--yes", base=base), 0)
                self.assertEqual([p for p in left if w.there(p)], [])
                self.assertTrue(w.there(f"{P}/notes;1"))   # (not a name of ours)
                os.remove(w.dir + f"{P}/notes;1")
                for p in left:
                    w.write(p, "x")
                self.ok(w.run("remove", "--yes"), 0, "BackOtter is removed.")
                self.assertEqual([p for p in [*left, P, "/usr/share/licenses/backotter", "/usr/share/backotter"] if w.there(p)], [])

    def test_what_goes_and_what_stays(self):
        def one(job):
            shell, kind, cron = job
            with World(shell, pkg=kind, systemd=not cron) as w:
                folder = KINDS[kind][0]
                before = w.state()
                (w.has_tarball if kind == "none" else w.has_package)("1.2.0")
                clean = {p: v for p, v in w.state().items() if p in before}
                w.has_settings()
                stay = {p: os.lstat(w.dir + p).st_mtime_ns for p in w.state() if p.startswith((STATE, "/var/log"))}
                kept = {p: v for p, v in w.state().items() if p in stay}
                w.has_settings(folder, cron)
                for p, t in stay.items():
                    os.utime(w.dir + p, ns=(t, t))
                self.ok(w.run("remove", script=TEXT, tty=[("Go on? [y/N]", "")]), 0, "Nothing was changed.")
                r = self.ok(w.run("remove", "--yes"), 0, "BackOtter 1.2.0", "backups are untouched", "backups are stopped", "BackOtter is removed.")
                self.assertEqual(r.err.count("without a password nobody can read them"), 1)
                self.assertEqual({p: v for p, v in w.state().items() if p not in kept},
                                 {**clean, **{p: v for p, v in before.items()}, **{p: w.state()[p] for p in ("/var/log",) if p in w.state() and p not in kept}})
                self.assertEqual({p: v for p, v in w.state().items() if p in kept}, kept)
                self.assertEqual({p: os.lstat(w.dir + p).st_mtime_ns for p in stay}, stay)
                if not cron:
                    self.assertEqual([c for c in w.calls("systemctl") if "is-enabled" not in c],
                                     ["systemctl --quiet stop bko-backup.timer", "systemctl daemon-reload",
                                      "systemctl --quiet reset-failed bko-backup.service"])
                self.ok(w.run("remove", "--yes"), 0, "isn't installed here")

        both([(s, k, c) for s in SHELLS for k in KINDS for c in (False, True)], one)

    def test_both_and_leftovers(self):
        def one(shell):
            for starts in (P, T):
                with World(shell) as w:
                    w.has_tarball("1.0.0").has_package("1.2.0").has_settings(starts)
                    self.ok(w.run("remove", "--yes"), 0, "both the package and the plain programs in")
                    for p in (P, T, SERVICE, TIMER, WANTS, "/usr/local/sbin/bko-backup", "/usr/local/bin/backotter-get"):
                        self.assertFalse(w.there(p), p)
            for fault in ("new", "service-t", "service-p", "damaged", "link"):
                with World(shell) as w:
                    if fault == "new":
                        w.write("/usr/local/lib/.backotter.new/bko-backup", "x")
                    elif fault.startswith("service"):
                        w.has_settings(T if fault[-1] == "t" else P)
                    elif fault == "damaged":
                        w.has_tarball("1.0.0")
                        w.write(f"{T}/bko-backup", "bad", 0o755)
                    else:
                        os.symlink(f"{T}/bko-backup", w.dir + "/usr/local/sbin/bko-backup")
                    self.ok(w.run("remove", "--yes"), 0, "BackOtter is removed.")
                    self.assertFalse(w.there(SERVICE))
                    self.assertEqual((w.names("/usr/local/lib"), w.names("/usr/local/sbin")), ([], []))
                    self.ok(w.run("remove", "--yes"), 0, "isn't installed here")

        self.in_shells(one)

    def test_a_key_that_the_package_manager_left(self):
        def one(shell):
            with World(shell, pkg="dnf") as w:
                w.write("/world/db/keys", KEY + "cccc3333-10 Another <a@b>\n")
                self.ok(w.run("remove", "--yes"), 0, "what is left of it here", "BackOtter is removed.")
                self.assertEqual(w.read("/world/db/keys"), "cccc3333-10 Another <a@b>\n")
                self.ok(w.run("remove", "--yes"), 0, "isn't installed here")
                w.write("/world/db/keys", KEY)
                for n in ("rpm-e-fails", "no-delete"):
                    w.write("/world/" + n, "")
                self.ok(w.run("remove", "--yes"), 0, "rpm still has BackOtter's key")

        self.in_shells(one)

    def test_files_of_others_stay(self):
        with World(pkg="none") as w:
            w.has_tarball("1.0.0")
            own = SERVICE_TEXT.format(exe="/opt/mine")
            w.write(SERVICE, own)
            w.write("/usr/local/bin/tool", "x")
            os.unlink(w.dir + "/usr/local/bin/backotter-get")
            w.write("/usr/local/bin/backotter-get", "mine")
            self.ok(w.run("remove", "--yes"), 0, f"{SERVICE} wasn't written for this copy and is left as it is")
            self.assertEqual((w.read(SERVICE), w.names("/usr/local/bin")), (own, ["backotter-get", "tool"]))

    def test_a_folder_of_the_users_own(self):
        """Files that aren't BackOtter's in /usr/local/lib/backotter: named, and nothing is done, or they are left alone."""
        own = f"{T}/hooks/dump-db.sh"

        def one(shell):
            for kind in ("deb", "none"):
                with World(shell, pkg=kind) as w, site() as base:   # no BackOtter in it
                    w.write(own, "mine")
                    self.ok(w.run("remove", "--yes"), 0, "isn't installed here")
                    if kind == "none":
                        self.ok(w.run("install", "--yes", script=R2.script, base=base), 3, "hooks", "Move them away")
                        self.assertEqual((base.lines, w.calls()), ([], []))
                    else:
                        self.ok(w.run("install", "--yes", script=R2.script, base=base), 0, "is installed")
                        self.ok(w.run("remove", "--yes"), 0, "BackOtter is removed")
                    self.assertEqual((w.names(T), w.read(own)), (["hooks"], "mine"))
                with World(shell, pkg=kind) as w, site() as base:   # one is
                    w.has_tarball("1.0.0").has_settings(T)
                    for n in range(7):
                        w.write(f"{T}/own-{n}", "mine")
                    skip = ("/home", "/var/cache", STATE + "/release-seen")
                    before = {p: v for p, v in w.state().items() if not p.startswith(skip)}
                    for words in (("remove",), ("install",), ("install", "--package")):
                        if kind == "deb" or words[-1] != "--package":
                            r = self.ok(w.run(*words, "--yes", script=R2.script, base=base), 3, "own-0", "own-4", "...", "Move them away", no=("own-5",))
                            now = {p: v for p, v in w.state().items() if not p.startswith(skip)}
                            self.assertEqual(now, before, r)
                    # Nothing to replace: nothing to refuse.
                    self.ok(w.run("install", "--yes", "--version", "1.0.0", base=base), 0, "is up to date")

        self.in_shells(one)

    def test_root_leaves_nothing_of_its_downloads(self):
        def one(shell):
            with World(shell) as w, site() as base:
                for words, script in ((("install",), R2.script), (("install",), TEXT), (("remove",), TEXT)):
                    self.ok(w.run(*words, "--yes", script=script, base=base, root=True), 0)
                self.assertEqual(w.names("/var/cache"), [])

        self.in_shells(one)

    def test_images_stay(self):
        def one(shell):
            with World(shell) as w:
                w.has_package("1.0.0")
                w.write(f"{CACHE}/1.0.0/{OLD.image}", b"x" * 3_000_000)
                os.chmod(w.dir + "/var/cache/backotter", 0o700)
                self.ok(w.run("remove", "--yes"), 0, f"The rescue images stay in {CACHE} (3 MB)", f"sudo rm -r {CACHE}")
                self.assertTrue(w.there(f"{CACHE}/1.0.0/{OLD.image}"))

        self.in_shells(one)

    def test_no_manager(self):
        with World(pkg="none") as w:
            w.has_package("1.0.0")
            self.ok(w.run("remove", "--yes"), 3, "not the package manager")
            self.is_whole(w, P, "1.0.0")


# ---- 9. Two at once, and a backup at work ----

class Busy(LinuxCase):
    def test_a_backup_runs(self):
        def one(job):
            shell, kind, words = job
            with World(shell, pkg=kind) as w, site() as base:
                (w.has_tarball if kind == "none" else w.has_package)("1.0.0").has_settings(KINDS[kind][0])
                before = w.state()
                with open(w.dir + RUN_LOCK) as f:
                    fcntl.flock(f, fcntl.LOCK_EX)
                    self.ok(w.run(*words, "--yes", base=base), 4, "is running now (sudo bko-backup status shows it)", "Nothing was changed")
                now = w.state()
                for p, v in before.items():
                    self.assertEqual(now[p], v, p)
                self.assertLessEqual({p for p in now if p not in before and not p.startswith(("/home", "/var/cache"))}, {f"{STATE}/release-seen"})

        words = [["install"], ["install", "--version", "1.2.0"], ["remove"]]
        jobs = [(s, k, x) for s in SHELLS for k in ("deb", "none") for x in words]
        both([*jobs, *((s, "deb", ["install", "--tarball"]) for s in SHELLS)], one)

    def test_a_backup_runs_and_an_install_is_not_finished(self):
        for kind in ("deb", "none"):
            with World(pkg=kind) as w, site() as base, open(w.dir + RUN_LOCK) as f:
                (w.has_tarball if kind == "none" else w.has_package)("1.2.0").has_settings(P if kind == "none" else T)
                fcntl.flock(f, fcntl.LOCK_EX)
                self.ok(w.run("install", "--yes", base=base), 4, "didn't finish", "is running now")

    def test_a_backup_does_not_stop_the_image(self):
        with World() as w, site() as base, open(w.dir + RUN_LOCK) as f:
            w.has_package("1.2.0")
            fcntl.flock(f, fcntl.LOCK_EX)
            self.ok(w.run("image", "--yes", base=base), 0)

    def test_a_backup_begins_meanwhile(self):
        """After the first look at the lock, and before the copy goes."""
        def one(shell):
            with World(shell) as w, site() as base:
                w.has_tarball("1.2.0").has_settings(T)
                w.standin("flock", f"""if [ "$*" = "-n 8" ]; then
    if [ -e /world/looked ]; then until [ -e /world/taken ]; do sleep 0.05; done
    else /tools/flock -n 8 || exit; : >/world/looked; /tools/flock {RUN_LOCK} sh -c ': >/world/taken; exec sleep 5' 8>&- 9>&- >/dev/null 2>&1 & exit 0; fi
fi
exec /tools/flock "$@"
""")
                self.ok(w.run("remove", "--yes", base=base), 4, "A backup, a check or setup has begun")
                self.is_whole(w, T, "1.2.0")

        self.in_shells(one)

    def test_two_plain_images(self):
        def one(shell):
            with World(shell) as w, site() as base:
                folder = os.open(w.dir + "/home/u", os.O_RDONLY)
                try:
                    fcntl.flock(folder, fcntl.LOCK_EX)
                    self.ok(w.run("image", "--yes", script=R2.script, base=base), 4, "Another backotter-get is downloading now")
                finally:
                    os.close(folder)
                self.assertEqual((base.lines, w.names("/home/u")), ([], []))

        self.in_shells(one)

    def test_two_scripts(self):
        """One waits in its package manager; the other ends with 4 and changes nothing."""
        def one(shell):
            with World(shell) as w, site() as base:
                w.write("/world/put", "touch /world/there; while [ ! -e /world/go ]; do sleep 0.05; done\n" + PUT)
                with concurrent.futures.ThreadPoolExecutor(1) as pool:
                    first = pool.submit(w.run, "install", "--yes", script=R2.script, base=base)
                    try:
                        for _ in range(400):
                            if w.there("/world/there"):
                                break
                            time.sleep(0.05)
                        self.assertTrue(w.there("/world/there"))
                        # The same user: stopped at the download.  Another one: at root's step.
                        text = R2.script
                        r = World.run(w, "install", "--yes", script=text, base=base)
                        self.ok(r, 4, "Another backotter-get is downloading now")
                        self.ok(w.run("install", "--yes", script=text, base=base, env={"HOME": "/tmp"}), 4, "Another backotter-get is at work")
                    finally:
                        w.write("/world/go", "")
                    self.ok(first.result(), 0, "is installed")
                self.is_whole(w, P, "1.2.0")

        self.in_shells(one)


# ---- 10. Becoming root ----

class BecomingRoot(LinuxCase):
    def test_each_tool(self):
        def one(job):
            shell, tool = job
            with World(shell, sudo=(tool,)) as w, site() as base:
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 0, f"To set up backups: {tool} bko-backup setup")
                self.assertEqual(w.calls(tool + " "), [f"{tool} /bin/sh"])
                self.ok(w.run("image", "--yes", base=base), 0, f"later: {tool} bko-backup stick write")

        both([(s, t) for s in SHELLS for t in ("sudo", "doas", "run0")], one)

    def test_none(self):
        def one(shell):
            with World(shell, sudo=()) as w, site() as base:
                self.ok(w.run("install", "--yes", "--tarball", script=R2.script, base=base), 1, "sudo, doas and run0 aren't here",
                        "  curl -fsSL https://kotter.dev/sh | sh -s -- install --yes --tarball", "downloads as root too")
                self.assertEqual(base.lines, [])
                w.has_package("1.0.0")
                self.ok(w.run("install", "--yes", how="file", base=base), 1, "  /world/script install --yes")
                self.ok(w.run("install", "--yes", base=base, root=True), 0, "is installed.")

        self.in_shells(one)

    def test_refused(self):
        def one(shell):
            with World(shell, sudo=("sudo", "doas")) as w, site() as base:
                w.write("/world/refuse", "")
                self.ok(w.run("install", "--yes", script=R2.script, base=base), 1, "sudo: you may not", "sudo didn't let you become root",
                        "su -", "sh -s -- install --yes")
                self.assertEqual(w.calls("doas"), [])   # (the next tool isn't tried)
                self.assertFalse(w.there(P))

        self.in_shells(one)

    def test_root_fails_or_dies(self):
        """A failure of root's own step isn't taken for a refusal, and an odd end is said."""
        with World() as w, site() as base:
            w.standin("apt-get", "exit 1\n")
            self.ok(w.run("install", "--yes", script=R2.script, base=base), 1, "apt-get failed", no=("didn't let you",))
            w.standin("sudo", "exit 137\n")
            self.ok(w.run("install", "--yes", script=R2.script, base=base), 1, "ended early (status 137)")


# ---- 7. A cut or a kill at any point ----

class Killed(LinuxCase):
    """The programs of these worlds count their calls, and one of them kills the script, its root step and itself.  Then
    the same command runs again, and the end must be that of an uncut run."""

    # name: (package tools, what is there, the words, the release served)
    CASES = {
        "first deb": ("deb", lambda w: w, ["install"], "R2"),
        "first tarball": ("none", lambda w: w, ["install"], "R2"),
        "first rpm": ("zypper", lambda w: w, ["install"], "R2"),
        "its source file": ("dnf", lambda w: Killed.no_source(w.has_package("1.2.0")), ["install"], "R2"),
        "an old key": ("dnf", lambda w: Killed.old_key(w.has_package("1.2.0")), ["install"], "R2"),
        "upgrade deb": ("deb", lambda w: w.has_package("1.0.0").has_settings(P), ["install"], "R2"),
        "upgrade rpm": ("dnf", lambda w: w.has_package("1.0.0").has_settings(P), ["install"], "R2"),
        "upgrade tarball": ("none", lambda w: w.has_tarball("1.0.0").has_settings(T), ["install"], "R2"),
        "to the package": ("deb", lambda w: w.has_tarball("1.0.0").has_settings(T), ["install", "--package"], "R2"),
        "to the tarball": ("deb", lambda w: w.has_package("1.0.0").has_settings(P), ["install", "--tarball"], "R2"),
        "cron, to the package": ("deb", lambda w: w.has_tarball("1.2.0").has_settings(T, True), ["install", "--package"], "R2"),
        "remove deb": ("deb", lambda w: w.has_package("1.2.0").has_settings(P), ["remove"], "R2"),
        "remove rpm": ("dnf", lambda w: w.has_package("1.2.0").has_settings(P), ["remove"], "R2"),
        "remove tarball": ("none", lambda w: w.has_tarball("1.2.0").has_settings(T), ["remove"], "R2"),
        "remove both": ("deb", lambda w: w.has_tarball("1.2.0").has_package("1.2.0").has_settings(T), ["remove"], "R2"),
        "image": ("deb", lambda w: Killed.images(w.has_package("1.2.0")), ["image"], "R2"),
        "image renewed": ("deb", lambda w: Killed.old_signature(w.has_package("1.2.0")), ["image"], "R2"),
        "try": ("deb", lambda w: w, ["try"], "R2"),
    }

    @staticmethod
    def no_source(w):
        os.unlink(w.dir + SOURCES[w.pkg])
        return w

    @staticmethod
    def old_key(w):
        w.write("/world/db/keys", "eeee5555-10 BackOtter packages\n")
        return w

    @staticmethod
    def images(w):
        for i, v in enumerate(("0.8.0", "0.9.0")):
            w.write(f"{CACHE}/{v}/backotter-live-linux-{v}-amd64.img", "x")
            os.utime(f"{w.dir}{CACHE}/{v}", (i + 1, i + 1))
        os.chmod(w.dir + "/var/cache/backotter", 0o700)
        return w

    @staticmethod
    def old_signature(w):
        for n, data in ((R2.image, R2.data[R2.image]), ("latest.json", R2.lines), ("latest.json.minisig", R2.signature("key0"))):
            w.write(f"{CACHE}/1.2.0/{n}", data)
        os.chmod(w.dir + "/var/cache/backotter", 0o700)
        os.chmod(f"{w.dir}{CACHE}/1.2.0", 0o700)
        return w

    def end(self, w, r):
        """The end state.  (Which list was asked last, and seen, may differ: a second run asks the signed one.)"""
        self.assertEqual(r.status, 0, r)
        state = {p: v for p, v in w.state().items() if not p.startswith(D + "/latest.json") and p != f"{STATE}/release-seen"}
        if STATE + "/config.json" not in state:
            state.pop(STATE, None)
        for p in SOURCES.values():   # (each run's server has another port)
            if p in state:
                state[p] = state[p][0], re.sub(r":\d+/", ":PORT/", w.read(p))
        # A removal that was killed at its very end leaves root's empty folder: the next one finds nothing to remove.
        if w.names(CACHE) in ([], [".lock"]) or w.names("/var/cache/backotter") == []:
            state = {p: v for p, v in state.items() if not p.startswith("/var/cache/backotter")}
        return state

    def world(self, shell, name):
        pkg, make, words, release = self.CASES[name]
        return make(World(shell, pkg=pkg, counted=True)), words + ["--yes"], globals()[release]

    def uncut(self, shell, name):
        """The end of an uncut run, and how many calls it made."""
        w, words, release = self.world(shell, name)
        with w, site(release) as base:
            end = self.end(w, w.run(*words, script=release.script, base=base, kill_at=0))
            return end, len(w.names("/world/ticks"))

    def killed(self, shell, name, at, want):
        """Whether the kill came before the end."""
        w, words, release = self.world(shell, name)
        with w, site(release) as base:
            cut = w.run(*words, script=release.script, base=base, kill_at=at)
            self.assertIn(cut.status, (0, 137, -9), cut)
            half = w.state()
            for p in (STATE + "/config.json", STATE + "/password"):   # never touched, not even for a moment
                self.assertEqual(half.get(p), want.get(p), (name, at))
            if "remove" not in name and SERVICE in want:
                exe = re.search(r"env (\S+) run", w.read(SERVICE))
                self.assertTrue(exe, f"{name}, killed at {at}: an empty service file")
                self.assertTrue(w.there(TIMER))
            r = w.run(*words, script=release.script, base=base, kill_at=0)
            now = self.end(w, r)
            self.assertEqual({p: (now.get(p), want.get(p)) for p in now.keys() | want.keys() if now.get(p) != want.get(p)}, {},
                             f"{name}, killed at call {at} in {shell}\n{r}")
            return cut.status != 0

    def test_at_each_call(self):
        ends = dict(zip(self.CASES, both(self.CASES, lambda n: self.uncut("dash", n))))
        jobs = [(n, at) for n, (_, calls) in ends.items() for at in range(1, calls + 1)]
        self.assertGreater(len(jobs), 14 * 25, {n: c for n, (_, c) in ends.items()})
        cut = both(jobs, lambda j: self.killed("dash", *j, ends[j[0]][0]))
        self.assertGreater(sum(cut), 0.98 * len(jobs))   # (a pipe's programs don't always all start)

    def test_other_shells(self):
        """Once uncut, and once with a kill in the middle."""
        def one(job):
            shell, name = job
            end, calls = self.uncut(shell, name)
            self.killed(shell, name, calls // 2, end)

        both([(s, n) for s in SHELLS if s != "dash" for n in self.CASES], one)

    def test_a_download_is_cut(self):
        """The connection ends in each file, and at each place where the script asks for one."""
        def one(job):
            name, file = job
            end, _ = self.uncut("dash", name)
            w, words, release = self.world("dash", name)
            with w, site(release, cuts=[(file, 500, 2)]) as base:
                for _ in range(3):
                    r = w.run(*words, script=release.script, base=base, kill_at=0)
                    if r.status == 0:
                        break
                    self.assertEqual(r.status, 1, r)
                self.assertEqual(self.end(w, r), end)

        both([("first deb", R2.deb), ("first tarball", R2.tar), ("upgrade rpm", R2.rpm), ("upgrade deb", "latest.json"),
              ("upgrade deb", "latest.json.minisig"), ("image", R2.image)], one)

    def test_only_the_users_part_is_killed(self):
        """Root's step goes on to its end."""
        with World() as w, site() as base:
            w.write("/world/put", "kill -KILL $(cat /world/user)\nsleep 0.3\n" + PUT + "touch /world/done\n")
            text = R2.script.replace("\nset -u\n", "\nset -u\necho $$ >/world/user\n", 1)
            # (The world ends with its first process, so that one waits for root's step.)
            r = w.run("install", "--yes", script=text, base=base, how="file", env={"LINGER": "/world/done"})
            self.assertEqual(r.status, 137, r)
            self.ok(w.run("install", "--yes", script=R2.script, base=base), 0)
            self.is_whole(w, P, "1.2.0")


# ---- The test server ----

class Server(Case):
    def test_command(self):
        with tempfile.TemporaryDirectory(dir=TMP) as d:
            for n, text in (("a", "0123456789"), ("b", "bee"), ("log", "")):
                with open(f"{d}/{n}", "w") as f:
                    f.write(text)
            p = subprocess.Popen([sys.executable, os.path.join(WT, "testvm", "release-server.py"), d, "--cut", "a:4", "--swap", f"b:{d}/a",
                                  "--log", d + "/log"], stdout=subprocess.PIPE, text=True)
            try:
                import http.client
                port = int(p.stdout.readline())

                def get(path, **headers):
                    c = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
                    c.request("GET", path, headers=headers)
                    with c.sock.dup() as s:  # (getresponse() lets go of c's own)
                        r = c.getresponse()
                        try:
                            body = r.read()
                        except http.client.IncompleteRead as e:
                            body = b"cut " + e.partial
                        self.assertEqual(s.recv(1), b"")  # closed, and so logged
                    return r.status, body

                self.assertEqual(get("/a"), (200, b"cut 0123"))
                self.assertEqual(get("/a", Range="bytes=4-"), (206, b"456789"))
                self.assertEqual(get("/a", Range="bytes=10-")[0], 416)
                self.assertEqual(get("/b"), (200, b"0123456789"))
                self.assertEqual(get("/../a")[0], 404)
                self.assertEqual(get("/x/y/z")[0], 404)
                self.assertEqual(rd(d + "/log").splitlines()[:2], ["/a - 200 4", "/a bytes=4- 206 6"])
            finally:
                p.terminate()
                p.wait()
                p.stdout.close()


if __name__ == "__main__":
    unittest.main()
