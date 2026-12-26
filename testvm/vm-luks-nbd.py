#!/usr/bin/env python3
"""A small NBD server for one block device, on a unix socket: vm-luks-vm's,
run inside its helper VM to hand the host a LUKS volume the helper opened
(the host's kernel lacks the volume's cipher: docs/design/openkylin.md,
"HoltTest guest").

Usage: vm-luks-nbd.py [--read-only] SOCKET DEVICE

Serves DEVICE (the opened volume, /dev/mapper/NAME) to every client that
connects to SOCKET, the default export (any name is that one), by NBD's
fixed newstyle handshake: NBD_OPT_GO, NBD_OPT_INFO and NBD_OPT_EXPORT_NAME,
NBD_OPT_LIST and NBD_OPT_ABORT; any other option is answered
NBD_REP_ERR_UNSUP (structured replies, meta contexts, TLS, extended
headers), so a client falls back to simple replies.  Commands: READ, WRITE
(EPERM with --read-only, which the transmission flags say too), FLUSH (an
fsync), DISC; anything else EINVAL.  qemu-nbd and qemu-io, as NBD clients
(nbd+unix:///?socket=SOCKET), take it as it is.  Standard library only:
the helper is a stock rescuer.  It runs until killed (its VM is thrown away).
"""

from __future__ import annotations

import os
import socket
import struct
import sys
import threading

NBDMAGIC = 0x4E42444D41474943
IHAVEOPT = 0x49484156454F5054
REPLY_MAGIC = 0x3E889045565A9
REQUEST_MAGIC = 0x25609513
SIMPLE_REPLY_MAGIC = 0x67446698

FLAG_FIXED_NEWSTYLE = 1
FLAG_NO_ZEROES = 2

OPT_EXPORT_NAME = 1
OPT_ABORT = 2
OPT_LIST = 3
OPT_INFO = 6
OPT_GO = 7

REP_ACK = 1
REP_SERVER = 2
REP_INFO = 3
REP_ERR_UNSUP = 0x80000001
REP_ERR_INVALID = 0x80000003

INFO_EXPORT = 0
INFO_BLOCK_SIZE = 3

TF_HAS_FLAGS = 1 << 0
TF_READ_ONLY = 1 << 1
TF_SEND_FLUSH = 1 << 2

CMD_READ = 0
CMD_WRITE = 1
CMD_DISC = 2
CMD_FLUSH = 3

EPERM = 1
EIO = 5
EINVAL = 22

MAX_REQUEST = 32 << 20     # qemu's NBD_MAX_BUFFER_SIZE


class Closed(Exception):
    pass


def recv_exact(conn: socket.socket, n: int) -> bytes:
    buf = bytearray()
    while len(buf) < n:
        chunk = conn.recv(n - len(buf))
        if not chunk:
            raise Closed()
        buf += chunk
    return bytes(buf)


class Export:
    def __init__(self, path: str, read_only: bool):
        self.path = path
        self.read_only = read_only
        self.fd = os.open(path, os.O_RDONLY if read_only else os.O_RDWR)
        self.size = os.lseek(self.fd, 0, os.SEEK_END)

    def flags(self) -> int:
        return TF_HAS_FLAGS | (TF_READ_ONLY if self.read_only else TF_SEND_FLUSH)

    def read(self, off: int, n: int) -> bytes:
        out = bytearray()
        while len(out) < n:
            b = os.pread(self.fd, n - len(out), off + len(out))
            if not b:
                raise OSError(EIO, "short read")
            out += b
        return bytes(out)

    def write(self, off: int, data: bytes) -> None:
        done = 0
        while done < len(data):
            done += os.pwrite(self.fd, data[done:], off + done)


def opt_reply(conn: socket.socket, opt: int, rtype: int, data: bytes = b"") -> None:
    conn.sendall(struct.pack(">QIII", REPLY_MAGIC, opt, rtype, len(data)) + data)


def handshake(conn: socket.socket, ex: Export) -> bool:
    """The option haggling; True when the client goes on to transmission."""
    conn.sendall(struct.pack(">QQH", NBDMAGIC, IHAVEOPT, FLAG_FIXED_NEWSTYLE | FLAG_NO_ZEROES))
    (cflags,) = struct.unpack(">I", recv_exact(conn, 4))
    no_zeroes = bool(cflags & FLAG_NO_ZEROES)
    while True:
        magic, opt, length = struct.unpack(">QII", recv_exact(conn, 16))
        if magic != IHAVEOPT:
            return False
        if length > 65536:
            return False
        data = recv_exact(conn, length) if length else b""
        if opt == OPT_EXPORT_NAME:
            conn.sendall(struct.pack(">QH", ex.size, ex.flags()) + (b"" if no_zeroes else bytes(124)))
            return True
        if opt == OPT_ABORT:
            opt_reply(conn, opt, REP_ACK)
            return False
        if opt == OPT_LIST:
            if data:
                opt_reply(conn, opt, REP_ERR_INVALID)
                continue
            opt_reply(conn, opt, REP_SERVER, struct.pack(">I", 0))
            opt_reply(conn, opt, REP_ACK)
            continue
        if opt in (OPT_INFO, OPT_GO):
            if len(data) < 6:
                opt_reply(conn, opt, REP_ERR_INVALID)
                continue
            (nlen,) = struct.unpack(">I", data[:4])
            if len(data) < 4 + nlen + 2:
                opt_reply(conn, opt, REP_ERR_INVALID)
                continue
            (nreq,) = struct.unpack(">H", data[4 + nlen:6 + nlen])
            reqs = struct.unpack(f">{nreq}H", data[6 + nlen:6 + nlen + 2 * nreq]) if nreq else ()
            opt_reply(conn, opt, REP_INFO, struct.pack(">HQH", INFO_EXPORT, ex.size, ex.flags()))
            if INFO_BLOCK_SIZE in reqs:
                # minimum 1, preferred 4096, maximum MAX_REQUEST
                opt_reply(conn, opt, REP_INFO, struct.pack(">HIII", INFO_BLOCK_SIZE, 1, 4096, MAX_REQUEST))
            opt_reply(conn, opt, REP_ACK)
            if opt == OPT_GO:
                return True
            continue
        opt_reply(conn, opt, REP_ERR_UNSUP)


def transmission(conn: socket.socket, ex: Export) -> None:
    while True:
        magic, _flags, cmd, handle, off, length = struct.unpack(">IHHQQI", recv_exact(conn, 28))
        if magic != REQUEST_MAGIC:
            return
        if cmd == CMD_DISC:
            return
        err, data = 0, b""
        if cmd == CMD_WRITE:
            if length > MAX_REQUEST:
                return
            payload = recv_exact(conn, length)
            if ex.read_only:
                err = EPERM
            elif off + length > ex.size:
                err = EINVAL
            else:
                try:
                    ex.write(off, payload)
                except OSError as e:
                    err = e.errno or EIO
        elif cmd == CMD_READ:
            if length > MAX_REQUEST or off + length > ex.size:
                err = EINVAL
            else:
                try:
                    data = ex.read(off, length)
                except OSError as e:
                    err = e.errno or EIO
        elif cmd == CMD_FLUSH:
            if not ex.read_only:
                try:
                    os.fsync(ex.fd)
                except OSError as e:
                    err = e.errno or EIO
        else:
            err = EINVAL
        conn.sendall(struct.pack(">IIQ", SIMPLE_REPLY_MAGIC, err, handle) + (data if not err else b""))


def serve(conn: socket.socket, ex: Export) -> None:
    try:
        with conn:
            if handshake(conn, ex):
                transmission(conn, ex)
    except (Closed, ConnectionError, struct.error):
        pass


def main(argv: list[str]) -> int:
    args = argv[1:]
    read_only = False
    if args and args[0] == "--read-only":
        read_only, args = True, args[1:]
    if len(args) != 2:
        print("usage: vm-luks-nbd.py [--read-only] SOCKET DEVICE", file=sys.stderr)
        return 2
    sock_path, dev = args
    ex = Export(dev, read_only)
    if os.path.lexists(sock_path):
        os.unlink(sock_path)
    srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    old = os.umask(0o077)
    try:
        srv.bind(sock_path)
    finally:
        os.umask(old)
    srv.listen(4)
    print(f"vm-luks-nbd: serving {dev} ({ex.size} bytes{', read-only' if read_only else ''}) on {sock_path}", flush=True)
    while True:
        conn, _ = srv.accept()
        threading.Thread(target=serve, args=(conn, ex), daemon=True).start()


if __name__ == "__main__":
    sys.exit(main(sys.argv))
