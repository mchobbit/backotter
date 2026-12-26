// og2-plant: OtterGrind2 S3 [bb]'s tree planter (docs/design/ottergrind2.md §4.3, §7.2, §7.3).
//
// It makes og2lib/s3caps.py's seeded hostile tree inside a throwaway guest, as root: entries
// (dirs, files with holes, hard links, symlinks with long or raw targets, fifos, device nodes),
// then their owners, modes, extended attributes (Linux xattrs, BSD extattrs, illumos attribute
// files), ACLs (POSIX.1e, FreeBSD's NFSv4, illumos' ZFS ACLs), times to the nanosecond (negative
// ones too) and last their flags (chattr letters, BSD chflags bits, illumos system attributes).
// A value the OS or filesystem refuses is recorded "not-covered", never a failure: the planted
// source's own listing is what the restore is compared to.
//
// Stdlib plus golang.org/x/sys from og2's own fetch (§7.3: `go mod download` into
// /bkoscratch/og2/cache/gomod); cross-built per OS by build.sh, CGO off, no -race.
//
// Usage:
//
//	og2-plant plant TREE|CASE ROOT   plant the tree (a case file's "tree") under ROOT (made if
//	                                 missing); prints {"planted", "not_covered", "fails"} (JSON);
//	                                 exit 0 planted (not-covered values included), 1 an entry
//	                                 could not be made for another reason than the OS refusing it,
//	                                 2 bad usage or an unreadable tree
//	og2-plant env CASE               the case's inner.env (KEY='value' lines) and OG2_B, OG2_R
//	og2-plant tree CASE              the case's tree as JSON
//	og2-plant hash FILE              FILE's SHA-256 (hex): inner.sh's last resort
//
// OS-specific parts: sys_linux.go, sys_bsdx.go (FreeBSD, NetBSD), sys_flagsonly.go (OpenBSD,
// DragonFly), sys_illumos.go.
package main

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"syscall"

	"golang.org/x/sys/unix"
)

// Entry is one of the tree's entries (og2lib/s3caps.py's shape).
type Entry struct {
	I        int               `json:"i"`
	Kind     string            `json:"kind"`
	Path     string            `json:"path"`
	Size     *int64            `json:"size"`
	Holes    [][2]int64        `json:"holes"`
	Fill     *int64            `json:"fill"`
	To       string            `json:"to"`
	Rdev     []uint64          `json:"rdev"`
	Mode     *uint32           `json:"mode"`
	UID      *int              `json:"uid"`
	GID      *int              `json:"gid"`
	Mtime    *int64            `json:"mtime_ns"`
	Atime    *int64            `json:"atime_ns"`
	Xattrs   map[string]string `json:"xattrs"`
	ACL      []string          `json:"acl"`
	DACL     []string          `json:"dacl"`
	Flags    []string          `json:"flags"`
	FlagBits *int              `json:"flagbits"`
}

// Tree is the planted tree.
type Tree struct {
	V         int     `json:"v"`
	Generator string  `json:"generator"`
	Seed      int64   `json:"seed"`
	Unit      string  `json:"unit"`
	OS        string  `json:"os"`
	FS        string  `json:"fs"`
	Entries   []Entry `json:"entries"`
}

// Doc is a case file: the tree, inner.env's values and the direction.
type Doc struct {
	Tree      *Tree             `json:"tree"`
	Env       map[string]string `json:"env"`
	Direction string            `json:"direction"`
}

// Miss is a not-covered value or a failed entry.
type Miss struct {
	I    int    `json:"i"`
	Path string `json:"path"`
	What string `json:"what"`
	Why  string `json:"why"`
}

// Result is what `plant` prints.
type Result struct {
	Planted    int    `json:"planted"`
	NotCovered []Miss `json:"not_covered"`
	Fails      []Miss `json:"fails"`
	OS         string `json:"os"`
}

type planter struct {
	root string
	res  Result
}

func (p *planter) miss(e *Entry, what string, err error) {
	p.res.NotCovered = append(p.res.NotCovered, Miss{e.I, e.Path, what, errString(err)})
}

func (p *planter) fail(e *Entry, what string, err error) {
	p.res.Fails = append(p.res.Fails, Miss{e.I, e.Path, what, errString(err)})
}

func errString(err error) string {
	if err == nil {
		return ""
	}
	return err.Error()
}

// refused: the OS or filesystem will not take this (not-covered), not og2's own fault.  Every
// errno but the ones that mean the planter itself went wrong (a missing parent, a name made
// twice, a bad descriptor or address, an I/O error); a tool that exits non-zero; no such tool.
func refused(err error) bool {
	var en syscall.Errno
	if errors.As(err, &en) {
		switch en {
		case syscall.ENOENT, syscall.EEXIST, syscall.ENOTDIR, syscall.EIO, syscall.EBADF, syscall.EFAULT:
			return false
		}
		return true
	}
	var ee *exec.ExitError
	return errors.As(err, &ee) || errors.Is(err, errNoTool)
}

var errNoTool = errors.New("no such tool here")

// tool runs the first of PATHS that exists with ARGS (absolute paths only: no PATH lookup).
func tool(paths []string, args ...string) error {
	for _, t := range paths {
		if st, err := os.Stat(t); err == nil && !st.IsDir() {
			out, err := exec.Command(t, args...).CombinedOutput()
			if err != nil {
				return fmt.Errorf("%s %s: %w: %s", t, strings.Join(args, " "), err, strings.TrimSpace(string(out)))
			}
			return nil
		}
	}
	return fmt.Errorf("%s: %w", strings.Join(paths, ", "), errNoTool)
}

var mknodPaths = []string{"/sbin/mknod", "/usr/sbin/mknod", "/usr/bin/mknod", "/bin/mknod"}

func (p *planter) abs(e *Entry) (string, error) {
	b, err := hex.DecodeString(e.Path)
	if err != nil || len(b) == 0 || strings.HasPrefix(string(b), "/") || strings.Contains("/"+string(b)+"/", "/../") {
		return "", fmt.Errorf("bad path %q", e.Path)
	}
	return filepath.Join(p.root, string(b)), nil
}

// fill writes SIZE bytes of the seeded stream FILL to F, leaving HOLES unwritten.
func fill(f *os.File, size int64, seed int64, holes [][2]int64) error {
	x := uint64(seed)*0x9E3779B97F4A7C15 + 1
	buf := make([]byte, 65536)
	for off := int64(0); off < size; off += int64(len(buf)) {
		n := int64(len(buf))
		if off+n > size {
			n = size - off
		}
		for i := int64(0); i < n; i += 8 {
			x ^= x << 13
			x ^= x >> 7
			x ^= x << 17
			for j := int64(0); j < 8 && i+j < n; j++ {
				buf[i+j] = byte(x >> (8 * uint(j)))
			}
		}
		lo, hi := off, off+n
		for _, h := range holes {
			if h[0] <= lo && lo+n <= h[0]+h[1] {
				lo = hi // the whole chunk is in a hole
			}
		}
		if lo < hi {
			if _, err := f.WriteAt(buf[:n], off); err != nil {
				return err
			}
		}
	}
	return f.Truncate(size)
}

func (p *planter) create(e *Entry) {
	path, err := p.abs(e)
	if err != nil {
		p.fail(e, "path", err)
		return
	}
	switch e.Kind {
	case "dir":
		err = os.Mkdir(path, 0o755)
	case "file":
		var f *os.File
		f, err = os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o644)
		if err == nil {
			var size, seed int64
			if e.Size != nil {
				size = *e.Size
			}
			if e.Fill != nil {
				seed = *e.Fill
			}
			err = fill(f, size, seed, e.Holes)
			if cerr := f.Close(); err == nil {
				err = cerr
			}
		}
	case "hardlink":
		to, derr := hex.DecodeString(e.To)
		if derr != nil {
			p.fail(e, "hardlink", derr)
			return
		}
		err = os.Link(filepath.Join(p.root, string(to)), path)
	case "symlink":
		to, derr := hex.DecodeString(e.To)
		if derr != nil {
			p.fail(e, "symlink", derr)
			return
		}
		err = os.Symlink(string(to), path)
	case "fifo":
		err = unix.Mkfifo(path, 0o644)
	case "chr", "blk":
		if len(e.Rdev) != 2 {
			p.fail(e, e.Kind, fmt.Errorf("rdev %v", e.Rdev))
			return
		}
		err = tool(mknodPaths, path, e.Kind[:1], strconv.FormatUint(e.Rdev[0], 10), strconv.FormatUint(e.Rdev[1], 10))
	default:
		p.fail(e, "kind", fmt.Errorf("kind %q", e.Kind))
		return
	}
	if err != nil {
		if refused(err) {
			p.miss(e, "create "+e.Kind, err)
		} else {
			p.fail(e, "create "+e.Kind, err)
		}
		return
	}
	p.res.Planted++
}

func (p *planter) meta(e *Entry) {
	path, err := p.abs(e)
	if err != nil || e.Kind == "hardlink" {
		return
	}
	if _, err := os.Lstat(path); err != nil {
		return // not made (not-covered or a failure, said already)
	}
	if e.UID != nil || e.GID != nil {
		uid, gid := -1, -1
		if e.UID != nil {
			uid = *e.UID
		}
		if e.GID != nil {
			gid = *e.GID
		}
		if err := os.Lchown(path, uid, gid); err != nil {
			p.miss(e, "owner", err)
		}
	}
	if e.Mode != nil && e.Kind != "symlink" {
		if err := unix.Chmod(path, *e.Mode&0o7777); err != nil {
			p.miss(e, "mode", err)
		}
	}
	names := make([]string, 0, len(e.Xattrs))
	for n := range e.Xattrs {
		names = append(names, n)
	}
	sort.Strings(names)
	for _, n := range names {
		v, err := hex.DecodeString(e.Xattrs[n])
		if err == nil {
			err = setXattr(path, n, v, e.Kind == "symlink")
		}
		if err != nil {
			p.miss(e, "xattr "+n, err)
		}
	}
	if len(e.ACL) > 0 || len(e.DACL) > 0 {
		for _, m := range setACL(path, e) {
			p.miss(e, m.What, errors.New(m.Why))
		}
	}
}

func (p *planter) times(e *Entry) {
	path, err := p.abs(e)
	if err != nil || e.Kind == "hardlink" || (e.Mtime == nil && e.Atime == nil) {
		return
	}
	if _, err := os.Lstat(path); err != nil {
		return
	}
	m, a := e.Mtime, e.Atime // s3caps.py draws both; one alone stands for the other
	if m == nil {
		m = a
	}
	if a == nil {
		a = m
	}
	ts := []unix.Timespec{unix.NsecToTimespec(*a), unix.NsecToTimespec(*m)}
	if err := unix.UtimesNanoAt(unix.AT_FDCWD, path, ts, unix.AT_SYMLINK_NOFOLLOW); err != nil {
		p.miss(e, "times", err)
	}
}

func (p *planter) flags(e *Entry) {
	path, err := p.abs(e)
	if err != nil || len(e.Flags) == 0 || e.Kind == "symlink" {
		return
	}
	if _, err := os.Lstat(path); err != nil {
		return
	}
	if err := setFlags(path, e); err != nil {
		p.miss(e, "flags "+strings.Join(e.Flags, ","), err)
	}
}

func readDoc(path string) (*Doc, error) {
	b, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var d Doc
	if err := json.Unmarshal(b, &d); err != nil {
		return nil, err
	}
	if d.Tree == nil {
		var t Tree
		if err := json.Unmarshal(b, &t); err != nil {
			return nil, err
		}
		d.Tree = &t
	}
	if d.Tree.V != 1 || len(d.Tree.Entries) == 0 {
		return nil, fmt.Errorf("%s: no v1 tree with entries", path)
	}
	return &d, nil
}

func plant(treePath, root string) int {
	d, err := readDoc(treePath)
	if err != nil {
		fmt.Fprintln(os.Stderr, "og2-plant:", err)
		return 2
	}
	if d.Tree.OS != "" && d.Tree.OS != osName {
		fmt.Fprintf(os.Stderr, "og2-plant: the tree is for %s, this is %s\n", d.Tree.OS, osName)
		return 2
	}
	if err := os.MkdirAll(root, 0o755); err != nil {
		fmt.Fprintln(os.Stderr, "og2-plant:", err)
		return 2
	}
	p := &planter{root: root, res: Result{OS: osName, NotCovered: []Miss{}, Fails: []Miss{}}}
	es := d.Tree.Entries
	for i := range es {
		p.create(&es[i])
	}
	for i := range es {
		p.meta(&es[i])
	}
	for i := len(es) - 1; i >= 0; i-- { // deepest first: a child's times never move its dir's
		p.times(&es[i])
	}
	for i := len(es) - 1; i >= 0; i-- { // last: immutable and append-only take nothing after them
		p.flags(&es[i])
	}
	out, _ := json.Marshal(p.res)
	fmt.Println(string(out))
	if len(p.res.Fails) > 0 {
		return 1
	}
	return 0
}

func main() {
	a := os.Args[1:]
	switch {
	case len(a) == 3 && a[0] == "plant":
		os.Exit(plant(a[1], a[2]))
	case len(a) == 2 && a[0] == "env":
		d, err := readDoc(a[1])
		if err != nil {
			fmt.Fprintln(os.Stderr, "og2-plant:", err)
			os.Exit(2)
		}
		keys := make([]string, 0, len(d.Env))
		for k := range d.Env {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		for _, k := range keys {
			fmt.Printf("%s='%s'\n", k, strings.ReplaceAll(d.Env[k], "'", `'\''`))
		}
		b, r, _ := strings.Cut(d.Direction, "-")
		fmt.Printf("OG2_B='%s'\nOG2_R='%s'\n", b, r)
	case len(a) == 2 && a[0] == "tree":
		d, err := readDoc(a[1])
		if err != nil {
			fmt.Fprintln(os.Stderr, "og2-plant:", err)
			os.Exit(2)
		}
		out, _ := json.Marshal(d.Tree)
		fmt.Println(string(out))
	case len(a) == 2 && a[0] == "hash":
		f, err := os.Open(a[1])
		if err != nil {
			fmt.Fprintln(os.Stderr, "og2-plant:", err)
			os.Exit(1)
		}
		h := sha256.New()
		_, err = io.Copy(h, f)
		f.Close()
		if err != nil {
			fmt.Fprintln(os.Stderr, "og2-plant:", err)
			os.Exit(1)
		}
		fmt.Println(hex.EncodeToString(h.Sum(nil)))
	default:
		fmt.Fprintln(os.Stderr, "usage: og2-plant plant TREE|CASE ROOT | env CASE | tree CASE | hash FILE")
		os.Exit(2)
	}
}
