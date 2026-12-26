#!/usr/bin/env python3
"""The self-test's stand-ins for ssh, scp, sftp and rsync (t2 self-test puts this dir first on
PATH; hostrun.ssh_base puts this ssh in place of a real one in any unit test): no unit test and
no self-test step may reach a real host.  A test that wants a host gives its own fake (a T2_SSH
script, a fake bin dir ahead on PATH, a mock); one that forgets fails here, loudly.

    ssh, scp, sftp   refused: exit 255, "t2 self-test: a test reached for a real host" on
                     stderr (and a line in $STANDIN_LOG when set); only ssh -G -F FILE (print
                     the configuration FILE gives, connect nowhere) runs the real ssh
    rsync            refused when it would talk to a host: a daemon (rsync://, HOST::) or a
                     HOST:PATH whose remote shell is a real ssh (a binary, or this dir's own);
                     a local copy, or one over a test's fake ssh script, runs the real rsync
                     ($T2_NOHOST_RSYNC, else the first rsync binary on PATH, never a script)
"""

import os
import shlex
import sys

HERE = os.path.dirname(os.path.realpath(__file__))

# rsync's options that take their value as the next word (the short ones too)
RSYNC_VALUE = {"-e", "--rsh", "--rsync-path", "-f", "--filter", "--exclude", "--include", "--exclude-from",
               "--include-from", "--files-from", "-T", "--temp-dir", "--compare-dest", "--copy-dest",
               "--link-dest", "--partial-dir", "--chmod", "--chown", "--timeout", "--contimeout", "--port",
               "--info", "--debug", "--out-format", "--log-file", "--log-file-format", "--suffix",
               "--backup-dir", "-B", "--block-size", "--max-size", "--min-size", "--bwlimit", "-M",
               "--remote-option", "--usermap", "--groupmap", "--iconv", "--checksum-choice", "--cc",
               "--compress-choice", "--zc", "--compress-level", "--zl", "--skip-compress", "--max-delete",
               "--modify-window", "--address", "--sockopts", "--password-file", "--write-batch",
               "--only-write-batch", "--read-batch", "--protocol", "--checksum-seed", "--outbuf", "--stop-after",
               "--stop-at", "--max-alloc", "--early-input", "--mkpath-mode"}


def refuse(prog, argv, why=None):
    line = f"t2 self-test: a test reached for a real host: {prog} {shlex.join(argv)}" + (f" ({why})" if why else "")
    sys.stderr.write(line + "\n")
    log = os.environ.get("STANDIN_LOG")
    if log:
        try:
            with open(log, "a", encoding="utf-8") as f:
                f.write("nohost: " + line + "\n")
        except OSError:
            pass
    sys.exit(255)


def is_script(path):
    try:
        with open(path, "rb") as f:
            return f.read(2) == b"#!"
    except OSError:
        return False


def ours(path):
    return os.path.dirname(os.path.realpath(path)) == HERE


def which(name):
    """NAME as exec would find it on PATH (a path given is taken as it is), or None."""
    if "/" in name:
        return name if os.access(name, os.X_OK) else None
    for d in os.environ.get("PATH", "").split(os.pathsep):
        p = os.path.join(d or ".", name)
        if os.path.isfile(p) and os.access(p, os.X_OK):
            return p
    return None


def real_rsync():
    return os.environ.get("T2_NOHOST_RSYNC") or real("rsync")


def remote(arg):
    """'daemon' for rsync://... or HOST::..., 'shell' for [USER@]HOST:PATH, else None."""
    if arg.startswith("rsync://"):
        return "daemon"
    head = arg.split("/", 1)[0]
    if "::" in head:
        return "daemon"
    if ":" in head and not head.startswith(":"):
        return "shell"
    return None


def rsync(argv):
    rsh, kinds, i = None, set(), 0
    while i < len(argv):
        a = argv[i]
        if a == "--":
            kinds |= {remote(x) for x in argv[i + 1:]}
            break
        if a.startswith("--"):
            name, eq, val = a.partition("=")
            if name == "--rsh":
                rsh = val if eq else (argv[i + 1] if i + 1 < len(argv) else "")
            if not eq and name in RSYNC_VALUE:
                i += 1
        elif a.startswith("-") and len(a) > 1:
            # a cluster of short flags; one that takes a value ends it (-e CMD or -eCMD)
            for j, c in enumerate(a[1:], 1):
                if "-" + c in RSYNC_VALUE:
                    val = a[j + 1:] or (argv[i + 1] if i + 1 < len(argv) else "")
                    if not a[j + 1:]:
                        i += 1
                    if c == "e":
                        rsh = val
                    break
        else:
            kinds.add(remote(a))
        i += 1
    if "daemon" in kinds:
        refuse("rsync", argv, "an rsync daemon")
    if "shell" in kinds:
        rsh = rsh if rsh is not None else (os.environ.get("RSYNC_RSH") or "ssh")
        words = shlex.split(rsh) or ["ssh"]
        prog = which(words[0])
        if prog is None or ours(prog) or not is_script(prog):
            refuse("rsync", argv, f"remote shell {words[0]} is a real one" if prog else f"no remote shell {words[0]}")
    exe = real_rsync()
    os.execv(exe, [exe] + argv)


def real(name):
    """The first NAME on PATH that is a binary (not this dir's, not a script), else /usr/bin/NAME."""
    for d in os.environ.get("PATH", "").split(os.pathsep):
        p = os.path.join(d or ".", name)
        if os.path.isfile(p) and os.access(p, os.X_OK) and not ours(p) and not is_script(p):
            return p
    return "/usr/bin/" + name


def main():
    prog, argv = os.path.basename(sys.argv[0]), sys.argv[1:]
    if prog == "rsync":
        rsync(argv)
    if prog == "ssh" and "-G" in argv and "-F" in argv:
        # ssh -G prints the configuration and exits: it connects nowhere; with -F only the
        # test's own config file is read (no Match exec of the user's ~/.ssh/config)
        exe = real("ssh")
        os.execv(exe, [exe] + argv)
    refuse(prog, argv)


if __name__ == "__main__":
    main()
