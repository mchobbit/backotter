#!/usr/bin/env python3
"""Screenshots of every dialog type, from the samples only (never a real
run: its Words would be in them), at 1024x768, 800x600 and 1920x1080, as
PNGs with an index.html (docs/design/ui.md, "Development and tests", 3).

    QT_QPA_PLATFORM=offscreen QT_QUICK_BACKEND=software \\
        python3 tests/shots.py --out DIR [--sizes 1024x768,800x600]
"""

import argparse
import html
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness  # noqa: E402
from harness import Qt  # noqa: E402

SIZES = ((1024, 768), (800, 600), (1920, 1080))


def scenes():
    """(name, a function that puts the GUI in that state)."""
    all_ = harness.samples()
    out = []
    for m in all_:
        if m["type"] in (
                "hello", "tick", "refused", "error", "shell", "bye"):
            continue
        name = "%02d-%s" % (m["id"], m["type"])

        def put(g, m=m):
            g.bridge.on_message(m)
            if m["type"] == "progress":
                for t in all_:
                    if t["type"] == "tick" and t["id"] == m["id"]:
                        g.bridge.on_message(t)
                # Past the bar's 150 ms width animation, so a shot doesn't
                # catch it at a different frame each run.
                harness.pump(250)
        out.append((name, put))

    def refused(g):
        g.bridge.on_message(harness.sample("review"))
        g.bridge.on_message(harness.sample("refused"))
    out.append(("90-review-refused", refused))

    def shell(g):
        g.bridge.on_message(harness.sample("shell"))
    out.append(("91-shell", shell))

    def working(g):
        g.bridge.on_message(harness.sample("menu"))
        g.bridge._set_busy(True)
        g.bridge._show_working()
    out.append(("92-working", working))

    def crashed(g):
        g.bridge.on_ended({"code": 101, "signal": None, "bye": None, "start_error": None,
                           "words": "crashed (exit 101, a Rust panic)",
                           "stderr": "bko-rescue: reading the snapshot list\nthread 'main' panicked at rescue/src/app/flow.rs:812:9:\n"
                                     "index out of bounds: the len is 3 but the index is 3\n"
                                     "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace"})
    out.append(("93-fatal-crashed", crashed))

    def version(g):
        g.bridge.on_fault("This bko-rescue-gui speaks version 1; bko-rescue speaks 2.")
        g.bridge.on_ended({"code": 3, "signal": None, "bye": {"type": "bye", "why": "version", "code": 3},
                           "start_error": None, "words": "the protocol versions differ (exit 3)", "stderr": ""})
    out.append(("94-fatal-version", version))

    def finished(g):
        g.bridge.on_ended({"code": 0, "signal": None, "bye": {"type": "bye", "why": "done", "code": 0},
                           "start_error": None, "words": "finished", "stderr": ""})
    out.append(("95-fatal-finished", finished))

    def reboot_ask(g):
        crashed(g)
        harness.pump(60)
        g.key(Qt.Key.Key_B, "b")
    out.append(("96-fatal-reboot-ask", reboot_ask))
    return out


def main(argv):
    p = argparse.ArgumentParser()
    p.add_argument("--out", required=True)
    p.add_argument("--sizes", default=",".join("%dx%d" % s for s in SIZES))
    o = p.parse_args(argv)
    out = Path(o.out)
    out.mkdir(parents=True, exist_ok=True)
    sizes = [tuple(int(x) for x in s.split("x")) for s in o.sizes.split(",")]
    rows = []
    for name, put in scenes():
        cells = []
        for w, h in sizes:
            g = harness.Gui(None, (w, h))
            try:
                put(g)
                harness.pump(120)
                f = "%s-%dx%d.png" % (name, w, h)
                g.grab(out / f)
                cells.append(f)
            finally:
                g.close()
        rows.append((name, cells))
        print("shot", name, file=sys.stderr)
    with open(out / "index.html", "w", encoding="utf-8") as f:
        f.write("<!DOCTYPE html><meta charset=utf-8><title>bko-rescue-gui screenshots</title>\n"
                "<style>body{font-family:sans-serif;background:#eee}img{width:32%;margin:2px;border:1px solid #999}</style>\n")
        for name, cells in rows:
            f.write("<h3>%s</h3>\n" % html.escape(name))
            for c in cells:
                f.write('<a href="%s"><img src="%s" alt="%s"></a>\n' % ((html.escape(c),) * 3))
    print("%d scenes, %d shots in %s" % (len(rows), sum(len(c) for _, c in rows), out))
    if harness.QML_WARNINGS:
        print("QML warnings:\n  " + "\n  ".join(sorted(set(harness.QML_WARNINGS))), file=sys.stderr)
        return 1
    if harness.SLOT_ERRORS:
        print("exceptions in slots:\n  " + "\n  ".join(harness.SLOT_ERRORS), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
