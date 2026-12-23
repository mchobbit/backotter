"""A load plan's text run as sh would read it, with nothing real run (S5's odd-label oracle, ottergrind2.md §4.5 item 3).

The user's ruling of 2026-12-20: a label with ", ', $(, a newline or 0xFF is accepted when it is
restored byte for byte and no label text is ever run as a command.  Tier 0 has no restore to
look at, so this module gives the plan's words as a shell takes them, and a canary:

  - The plan text is cut into complete shell commands (chunks: quotes, $( ), backquotes,
    here-documents and comments followed; a comment line is skipped).
  - Each chunk is eval'd in its own subshell of a restricted bash (>= 4: `set -r` after the
    setup), PATH a stub directory holding only `og2rec` and the canary CANARY.  Every command
    that is not a bash builtin goes to command_not_found_handle, which hands its argv (and its
    stdin: a here-document) to og2rec, which writes them to a record directory and exits 0.
    Restricted bash refuses command names with a slash, output redirection, cd, exec and PATH
    changes; the risky builtins (kill, ulimit, trap, source, hash, command, ...) are disabled
    before `set -r`.  So nothing but og2rec and the canary can run, and they write only there.
  - A recorded `sh|bash|dash -c SCRIPT` (at any place in its argv: env, nsenter, chroot before
    it) has SCRIPT run the same way in the next round, up to DEPTH rounds.
  - CANARY is a command the odd labels carry ($(og2c), `og2c`, ;og2c;): it runs only if some
    label text was run as a command, and it leaves a marker file.  A marker is a finding.

run() returns the calls (argv lists, decoded UTF-8 with surrogateescape: a raw 0xFF byte is
U+DCFF), each call's stdin, and the markers.  Wall: TIMEOUT_S a round; a round that runs out
is killed (its process group) and says so.
"""

import os
import re
import shutil
import signal
import subprocess

CANARY = "og2c"
DEPTH = 4
TIMEOUT_S = 60
SHELLS = ("sh", "bash", "dash", "ash", "ksh", "zsh")
# Builtins a plan's words could misuse: off before `set -r` (a disabled one goes to og2rec).
OFF = ("kill", "ulimit", "umask", "wait", "suspend", "fc", "history", "disown", "jobs", "fg", "bg", "cd",
       "pushd", "popd", "source", ".", "hash", "command", "builtin", "exec", "trap", "times", "caller",
       "complete", "compgen", "compopt", "bind", "logout", "mapfile", "readarray", "enable")

REC = r"""#!/bin/sh
PATH=/usr/bin:/bin
n=$$
while [ -e "$OG2_REC/$n.argv" ]; do n="$n.x"; done
printf '%s\0' "$@" > "$OG2_REC/$n.argv"
[ -t 0 ] || cat > "$OG2_REC/$n.in"
exit 0
"""
MARK = r"""#!/bin/sh
PATH=/usr/bin:/bin
: > "$OG2_REC/CANARY.$$"
exit 0
"""
DRIVER = r"""exec </dev/null >"$OG2_REC/driver.log" 2>&1
command_not_found_handle() { og2rec "$@"; }
for og2_b in %s; do enable -n "$og2_b" 2>/dev/null; done
unset og2_b
unset BASH_CMDS 2>/dev/null
readonly BASH_CMDS
PATH=$OG2_STUB
set -r
if ( PATH=/og2 ) 2>/dev/null; then exit 99; fi
while IFS= read -r -d '' og2_chunk <&3; do ( eval "$og2_chunk" ); done 3< "$1"
""" % " ".join(OFF)

_BASH = {}


def find_bash():
    """A bash of version 4 or newer (command_not_found_handle): OG2_BASH, else the first of
    PATH's and the usual places; None when there is none (macOS's /bin/bash is 3.2)."""
    if "b" in _BASH:
        return _BASH["b"]
    cands = [os.environ.get("OG2_BASH")] if os.environ.get("OG2_BASH") else []
    for d in (os.environ.get("PATH") or "").split(os.pathsep) + ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin",
                                                                  "/bin"]:
        if d:
            cands.append(os.path.join(d, "bash"))
    got = None
    for c in cands:
        if not (os.path.isfile(c) and os.access(c, os.X_OK)):
            continue
        try:
            r = subprocess.run([c, "-c", "echo ${BASH_VERSINFO[0]}"], capture_output=True, text=True, timeout=10)
            if int(r.stdout.strip() or 0) >= 4:
                got = c
                break
        except (OSError, ValueError, subprocess.SubprocessError):
            continue
    _BASH["b"] = got
    return got


# --- chunks -------------------------------------------------------------------------------------

HEREDOC = re.compile(r"<<(-?)[ \t]*(?:'([^'\n]*)'|\"([^\"\n]*)\"|([^\s;&|<>()]+))")


class _Lex:
    """Where a shell reader is after some text: a stack of open quotes and substitutions."""

    def __init__(self):
        self.st = ["n"]
        self.cont = False

    def feed(self, s):
        """Read S (one line with its newline); the here-document delimiters it opens."""
        self.cont = False
        delims = []
        i = 0
        while i < len(s):
            c = s[i]
            top = self.st[-1]
            if top == "'":
                if c == "'":
                    self.st.pop()
            elif top == '"':
                if c == "\\":
                    i += 1
                elif c == '"':
                    self.st.pop()
                elif c == "`":
                    self.st.append("`")
                elif s.startswith("$(", i):
                    self.st.append("$(")
                    i += 1
            elif top == "`":
                if c == "\\":
                    i += 1
                elif c == "`":
                    self.st.pop()
            else:                                    # n, $( or (: words
                if c == "\\":
                    if s[i + 1:i + 2] == "\n":
                        self.cont = True
                    i += 1
                elif c == "'":
                    self.st.append("'")
                elif c == '"':
                    self.st.append('"')
                elif c == "`":
                    self.st.append("`")
                elif s.startswith("$(", i):
                    self.st.append("$(")
                    i += 1
                elif c == "(":
                    self.st.append("(")
                elif c == ")":
                    if top != "n":
                        self.st.pop()
                elif c == "#" and (i == 0 or s[i - 1] in " \t\n;&|()"):
                    j = s.find("\n", i)
                    i = len(s) if j < 0 else j
                    continue
                elif s.startswith("<<", i) and not s.startswith("<<<", i):
                    m = HEREDOC.match(s, i)
                    if m:
                        delims.append((m.group(2) if m.group(2) is not None else m.group(3) if m.group(3) is not None
                                       else m.group(4), bool(m.group(1))))
                        i = m.end()
                        continue
            i += 1
        return delims

    def complete(self):
        return self.st == ["n"] and not self.cont


def chunks(text):
    """TEXT's complete shell commands (each with its here-documents), comment and blank lines left
    out.  A line ending in | && || keeps the command open."""
    lines = (text or "").split("\n")
    out, buf, lex, i = [], [], _Lex(), 0
    while i < len(lines):
        line = lines[i]
        i += 1
        if not buf and (not line.strip() or line.lstrip().startswith("#")):
            continue
        buf.append(line)
        for d, strip in lex.feed(line + "\n"):
            while i < len(lines):
                body = lines[i]
                i += 1
                buf.append(body)
                if (body.lstrip("\t") if strip else body) == d:
                    break
        tail = line.rstrip()
        if lex.complete() and not tail.endswith(("|", "&&", "||")):
            out.append("\n".join(buf))
            buf, lex = [], _Lex()
    if buf:
        out.append("\n".join(buf))
    return out


def shell_script(argv):
    """The SCRIPT of a call that runs `sh -c SCRIPT` (a shell anywhere in ARGV: after env, nsenter,
    chroot DIR, timeout N), or None."""
    for k, a in enumerate(argv):
        if os.path.basename(a) not in SHELLS:
            continue
        j = k + 1
        while j < len(argv) and argv[j].startswith(("-", "+")) and argv[j] != "--":
            f = argv[j]
            if f in ("-o", "+o"):
                j += 2
                continue
            if not f.startswith("--") and "c" in f[1:]:
                return argv[j + 1] if j + 1 < len(argv) else None
            j += 1
    return None


# --- the run ------------------------------------------------------------------------------------

def _write(path, text, mode=0o755):
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)
    os.chmod(path, mode)


def _round(bash, stub, rec, todo, timeout):
    """One bash over TODO (chunks): (calls [(argv, stdin bytes)], markers, timed out)."""
    os.makedirs(rec)
    cf = os.path.join(rec, "..", os.path.basename(rec) + ".chunks")
    with open(cf, "wb") as f:
        for c in todo:
            f.write(c.replace("\0", "").encode("utf-8", "surrogateescape") + b"\0")
    env = {"PATH": "/usr/bin:/bin", "OG2_REC": rec, "OG2_STUB": stub, "HOME": rec, "LC_ALL": "C"}
    p = subprocess.Popen([bash, "--norc", "--noprofile", os.path.join(stub, "..", "driver.sh"), cf], env=env,
                         stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                         start_new_session=True, cwd=rec)
    timed_out = False
    try:
        p.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        timed_out = True
    try:
        os.killpg(p.pid, signal.SIGKILL)       # its group: the bash, its subshells and their og2recs
    except (ProcessLookupError, PermissionError):
        pass
    rc = p.wait()
    if rc == 99 and not timed_out:
        raise OSError(f"{bash}: set -r did not restrict the shell: nothing run")
    calls, marks = [], 0
    for f in sorted(os.listdir(rec)):
        if f.startswith("CANARY."):
            marks += 1
        elif f.endswith(".argv"):
            with open(os.path.join(rec, f), "rb") as fh:
                raw = fh.read()
            argv = [x.decode("utf-8", "surrogateescape") for x in raw.split(b"\0")[:-1]]
            stdin = b""
            sp = os.path.join(rec, f[:-5] + ".in")
            if os.path.isfile(sp):
                with open(sp, "rb") as fh:
                    stdin = fh.read()
            calls.append((argv, stdin))
    return calls, marks, timed_out


def run(text, work, bash=None, timeout=TIMEOUT_S, depth=DEPTH):
    """TEXT (a plan) run as above in WORK (deleted after): {"calls": [argv], "stdin": [bytes] (the
    calls' own, same order), "canary": markers, "timeout": bool, "error": why or None}."""
    bash = bash or find_bash()
    if not bash:
        return {"calls": [], "stdin": [], "canary": 0, "timeout": False,
                "error": "no bash 4 or newer here (OG2_BASH names one)"}
    shutil.rmtree(work, ignore_errors=True)
    stub = os.path.join(work, "stub")
    os.makedirs(stub)
    _write(os.path.join(stub, "og2rec"), REC)
    _write(os.path.join(stub, CANARY), MARK)
    _write(os.path.join(work, "driver.sh"), DRIVER, 0o644)
    calls, stdins, marks, late = [], [], 0, False
    todo = chunks(text)
    try:
        for k in range(depth):
            if not todo:
                break
            try:
                got, m, t = _round(bash, stub, os.path.join(work, f"r{k}"), todo, timeout)
            except OSError as e:
                return {"calls": calls, "stdin": stdins, "canary": marks, "timeout": late, "error": str(e)}
            marks += m
            late = late or t
            todo = []
            for argv, stdin in got:
                calls.append(argv)
                stdins.append(stdin)
                s = shell_script(argv)
                if s:
                    todo.append(s)
    finally:
        shutil.rmtree(work, ignore_errors=True)
    return {"calls": calls, "stdin": stdins, "canary": marks, "timeout": late, "error": None}
