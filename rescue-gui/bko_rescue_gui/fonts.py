"""The skin's fonts (docs/design/ui.md, "The look", "Fonts"): Theme.qml's
families, checked against the fonts Qt sees at startup.

Without Theme's fonts the text comes out as whatever fontconfig picks
(DejaVu Math TeX Gyre, on a host with only DejaVu) or, with no font at
all, as boxes, and nothing else notices: every test still passes.  So `apply()`, before
the QML loads, looks each family up in QFontDatabase; for one that is
missing it prints one warning on stderr and maps the family to one that
is there (QFont.insertSubstitution), so the text is still drawn.  The
fallback, the first that is installed: ui.md's (DejaVu Sans, DejaVu Sans
Mono), then Liberation's and GNU FreeFont's, then the platform's own
general or fixed font, then any fixed-pitch family for the mono, then
the first family Qt has that draws text.  With none (fontconfig still
lists its aliases, "Sans Serif" and "Monospace", with no font behind
them) there is nothing to fall back to, and the warning says the text
will be boxes.

`choose()` is the decision alone, on a list of families, for the tests.
"""

import itertools
import re
import sys
from pathlib import Path

THEME = Path(__file__).resolve().parent / "qml" / "Theme.qml"

# By role (Theme.qml's property name): the families to try, in order.
FALLBACKS = {
    "sans": ("DejaVu Sans", "Liberation Sans", "FreeSans"),
    "mono": ("DejaVu Sans Mono", "Liberation Mono", "FreeMono"),
}


def theme_families(path=THEME):
    """{"sans": "Noto Sans", "mono": "Noto Sans Mono"}: Theme.qml's
    `readonly property string ROLE: "FAMILY"` lines, for each role in
    FALLBACKS."""
    text = Path(path).read_text(encoding="utf-8")
    got = {}
    for role in FALLBACKS:
        m = re.search(r'^\s*readonly property string %s:\s*"([^"]+)"' % role, text, re.M)
        if not m:
            raise ValueError("%s: no `readonly property string %s: \"...\"`" % (path, role))
        got[role] = m.group(1)
    return got


def _key(family):
    """A family as QFontDatabase lists it, for comparing: no ` [Foundry]`
    (Qt adds it when two foundries share a name), any case."""
    return re.sub(r"\s*\[[^\]]*\]$", "", family).strip().casefold()


def choose(wanted, families, system=None, is_fixed=None, usable=None):
    """What to do about `wanted` ({role: family}) given the installed
    `families` (QFontDatabase.families()), the platform's `system` fonts
    ({"sans": general, "mono": fixed}), `is_fixed(family)` (true for a
    fixed-pitch one) and `usable(family)` (true for a real family that
    draws text: fontconfig's aliases, "Sans Serif" and the like, are
    listed even with no font behind them).

    Returns (subs, warning): subs is {wanted family: fallback family} for
    each one missing that has a fallback; warning is one line for stderr,
    or None when every wanted family is installed."""
    system = system or {}
    usable = usable or (lambda f: True)
    have = {}
    for f in families:
        have.setdefault(_key(f), f)
    ok = {}

    def there(f):
        """f as listed, when it is installed and usable; else None."""
        if not f or _key(f) not in have:
            return None
        name = have[_key(f)]
        if name not in ok:
            ok[name] = bool(usable(name))
        return name if ok[name] else None

    subs, said, boxes = {}, [], False
    for role, want in wanted.items():
        if there(want):
            continue
        # Lazily: is_fixed and usable are asked only as far as needed.
        tries = itertools.chain(FALLBACKS.get(role, ()), [system.get(role)],
                                (f for f in families if role == "mono" and is_fixed and is_fixed(f)),
                                families)
        fb = next((n for n in (there(t) for t in tries) if n), None)
        if fb is None:
            said.append("%r" % want)
            boxes = True
        else:
            subs[want] = fb
            said.append("%r (using %r)" % (want, fb))
    if not said:
        return subs, None
    warning = "bko-rescue-gui: warning: missing font%s %s" % ("s" if len(said) > 1 else "", ", ".join(said))
    if boxes:
        warning += ": no installed font draws text, so every glyph will be a box"
    warning += "; the image should carry Theme.qml's fonts (ui.md, \"Fonts\")"
    return subs, warning


def installed():
    """(families, system, is_fixed, usable) from Qt's font database; a
    QGuiApplication must exist.  The system fonts by the real family
    they resolve to; usable: Qt matches the family itself (not an
    alias's stand-in) and it has a glyph for "A"."""
    from .qtcompat import QFont, QFontDatabase, QFontInfo, QFontMetrics
    families = list(QFontDatabase.families())
    system = {"sans": QFontInfo(QFontDatabase.systemFont(QFontDatabase.SystemFont.GeneralFont)).family(),
              "mono": QFontInfo(QFontDatabase.systemFont(QFontDatabase.SystemFont.FixedFont)).family()}

    def usable(f):
        q = QFont(f)
        return QFontInfo(q).exactMatch() and QFontMetrics(q).inFontUcs4(ord("A"))
    return families, system, QFontDatabase.isFixedPitch, usable


def apply(err=None):
    """Check Theme's families against Qt's (after the QGuiApplication,
    before the QML loads): a missing one is mapped to its fallback and
    said on `err` (stderr), once.  Returns choose()'s (subs, warning)."""
    from .qtcompat import QFont
    subs, warning = choose(theme_families(), *installed())
    for want, fb in subs.items():
        QFont.insertSubstitution(want, fb)
    if warning:
        print(warning, file=err or sys.stderr, flush=True)
    return subs, warning
