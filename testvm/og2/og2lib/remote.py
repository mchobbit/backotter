"""What og2 does to hosts, in one place, so tests stand a fake in for it.

Remote: ssh (BatchMode=yes, ConnectTimeout, `timeout` around it: CLAUDE.md:79-80),
detached starts, rsync both ways, the host probe (`og2-host probe RUN`) and
pick-host (`testvm/pick-host --reserve D M --guest G --hosts ... --all --field
name`, which ranks the hosts that have room now).  Hosts are named by the host
table's short names; their ssh destinations come from testvm/hosts.json (or
BKO_HOSTS_JSON), USER@NAME.local when the table has no row.

Nothing in og2's tests calls a Remote: they pass a fake with the same methods.
"""

import json
import os
import shlex
import subprocess

from . import TESTVM, Og2Error, read_json

SSH_OPTS = ["-o", "BatchMode=yes", "-o", "ConnectTimeout=20", "-o", "ServerAliveInterval=30",
            "-o", "ServerAliveCountMax=4"]
REMOTE_WORK = "~/backotter-work"
HOST_OG2 = f"{REMOTE_WORK}/og2-wt/testvm/og2/og2-host"


def hosts_json():
    return os.environ.get("BKO_HOSTS_JSON") or os.path.join(TESTVM, "hosts.json")


def ssh_dest(host, table=None):
    t = table if table is not None else read_json(hosts_json(), {})
    for r in (t or {}).get("hosts") or ():
        if r.get("name") == host:
            if not r.get("enabled", True):
                raise Og2Error(f"{host}: a reserved row of the host table")
            return r.get("ssh") or f"m@{host}.local"
    return f"m@{host}.local"


def table_hosts(table=None):
    t = table if table is not None else read_json(hosts_json(), {})
    return [r["name"] for r in (t or {}).get("hosts") or () if r.get("enabled", True)]


def detached_line(cmd, log):
    """The shell line that starts CMD detached, its output to LOG, and returns at once.  Only the redirected
    setsid goes to the background: `mkdir && setsid ... & echo` puts the whole list in a subshell that
    holds ssh's stdout and stderr, and ssh then returns when CMD ends.  A LOG that can't be made: not 0."""
    lq = shlex.quote(log)
    return (f"mkdir -p {shlex.quote(os.path.dirname(log))} && : >>{lq} && "
            f"{{ setsid nohup sh -c {shlex.quote(cmd)} >>{lq} 2>&1 </dev/null & echo started; }}")


def unsure(rc):
    """True for a start's exit that is ssh's or timeout's own: the command may run on the host all the same."""
    return rc in (124, 137, 143, 255) or rc < 0


def landed(remote, host, log, stop=None):
    """After a start with an unsure() exit: True, HOST has its LOG (it ran, or runs); False, it has not (and the
    stop file STOP is put there first, so that a start still on its way leaves); None, HOST gives no answer."""
    put = f"mkdir -p {shlex.quote(os.path.dirname(stop))} && : >{shlex.quote(stop)} && " if stop else ""
    rc, out, _ = remote.run(host, f"if [ -e {shlex.quote(log)} ]; then echo og2-landed; "
                                  f"else {put}echo og2-not-landed; fi")
    return {"og2-landed": True, "og2-not-landed": False}.get((out or "").strip()) if rc == 0 else None


class Remote:
    def __init__(self, timeout=120, table=None):
        self.timeout = timeout
        self.table = table

    def _argv(self, host, cmd):
        return ["timeout", str(self.timeout + 10), "ssh"] + SSH_OPTS + [ssh_dest(host, self.table), cmd]

    def run(self, host, cmd, input=None):
        """(exit, stdout, stderr) of CMD (a shell line) on HOST."""
        try:
            r = subprocess.run(self._argv(host, cmd), text=True, capture_output=True, input=input,
                               timeout=self.timeout + 20, stdin=None if input is not None else subprocess.DEVNULL)
        except subprocess.TimeoutExpired:
            return 124, "", f"{host}: ssh timed out"
        return r.returncode, r.stdout, r.stderr

    def start(self, host, cmd, log):
        """CMD on HOST detached (setsid nohup, output to LOG there); (exit, stdout, stderr) of the start.
        An exit unsure() names may come of a start that worked: ask landed() before starting CMD again."""
        return self.run(host, detached_line(cmd, log))

    def push(self, host, src, dst, excludes=()):
        """rsync -a --delete SRC/ to HOST:DST/."""
        ex = []
        for e in excludes:
            ex += ["--exclude", e]
        argv = (["rsync", "-a", "--delete"] + ex + ["-e", shlex.join(["ssh"] + SSH_OPTS),
                f"{src.rstrip('/')}/", f"{ssh_dest(host, self.table)}:{dst.rstrip('/')}/"])
        r = subprocess.run(argv, text=True, capture_output=True)
        return r.returncode, r.stdout, r.stderr

    def pull(self, host, src, dst, filters=(), max_size=None):
        """rsync -a HOST:SRC/ to DST/ with FILTERS (rsync --filter rules, in order), files up to MAX_SIZE."""
        os.makedirs(dst, exist_ok=True)
        fl = [f"--max-size={max_size}"] if max_size else []
        for f in filters:
            fl += ["--filter", f]
        argv = (["rsync", "-a", "--prune-empty-dirs"] + fl + ["-e", shlex.join(["ssh"] + SSH_OPTS),
                f"{ssh_dest(host, self.table)}:{src.rstrip('/')}/", f"{dst.rstrip('/')}/"])
        r = subprocess.run(argv, text=True, capture_output=True)
        return r.returncode, r.stdout, r.stderr

    def pipe(self, src_host, src_cmd, dst_host, dst_cmd, timeout=1800):
        """SRC_CMD's stdout on SRC_HOST into DST_CMD's stdin on DST_HOST (ssh A ... | ssh B ...: a stream
        through this machine, nothing stored here, §5.1); (exit, stderr tail): the first failing side's."""
        a = ["timeout", str(timeout), "ssh"] + SSH_OPTS + [ssh_dest(src_host, self.table), src_cmd]
        b = ["timeout", str(timeout), "ssh"] + SSH_OPTS + [ssh_dest(dst_host, self.table), dst_cmd]
        pa = subprocess.Popen(a, stdout=subprocess.PIPE, stderr=subprocess.PIPE, stdin=subprocess.DEVNULL)
        pb = subprocess.Popen(b, stdin=pa.stdout, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        pa.stdout.close()
        _, eb = pb.communicate()
        ea = pa.stderr.read()
        pa.wait()
        if pa.returncode:
            return pa.returncode, ea.decode(errors="replace")[-300:]
        return pb.returncode, eb.decode(errors="replace")[-300:]

    def probe(self, host, run):
        """og2-host probe RUN's JSON on HOST, or {"error": ...}."""
        rc, out, err = self.run(host, f"python3 {HOST_OG2} probe {shlex.quote(run)}")
        if rc:
            return {"error": (err or out).strip()[-300:] or f"exit {rc}"}
        try:
            return json.loads(out)
        except ValueError:
            return {"error": "probe: not JSON"}

    def pick_host(self, hosts, reserve, guest=None, needs=None):
        """pick-host's ranking (names, best first) among HOSTS for RESERVE, or [] when it drops them all."""
        argv = [os.path.join(TESTVM, "pick-host"), "--reserve", f"{reserve[0]:g}", f"{reserve[1]:g}",
                "--hosts", ",".join(hosts), "--all", "--field", "name"]
        if guest:
            argv += ["--guest", guest]
        if needs:
            argv += ["--needs", needs]
        r = subprocess.run(argv, text=True, capture_output=True)
        if r.returncode:
            return []
        return [x.strip() for x in r.stdout.splitlines() if x.strip()]
