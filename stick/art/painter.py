"""A small float compositor for BackOtter's drawn art (make-grub-art.py; not an image input).

Shapes are vector paths, rasterised by cairo at SS times the size, painted in premultiplied
float32 and scaled down at the end.  Coordinates are design pixels: a 1080-pixel-high screen.
Needs numpy, pycairo and Pillow, so no image build imports it.
"""

import contextlib
import math

import cairo
import numpy as np
from PIL import Image, ImageDraw, ImageFont

SS = 2                # subpixels per design pixel, each way


def rgb(c):
    """"#RRGGBB" as three floats, 0 to 1."""
    c = c.lstrip("#")
    return np.array([int(c[i:i + 2], 16) / 255 for i in (0, 2, 4)], np.float32)


# --- Transforms: (a, b, c, d, e, f) is x' = ax + cy + e, y' = bx + dy + f ------------------

def T(x=0, y=0, s=1, r=0, sx=None, sy=None):
    sx, sy = s if sx is None else sx, s if sy is None else sy
    c, n = math.cos(math.radians(r)), math.sin(math.radians(r))
    return (c * sx, n * sx, -n * sy, c * sy, x, y)


def mul(m, n):
    a, b, c, d, e, f = m
    A, B, C, D, E, F = n
    return (a * A + c * B, b * A + d * B, a * C + c * D, b * C + d * D, a * E + c * F + e, b * E + d * F + f)


def app(m, p):
    return (m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5])


def inv(m):
    a, b, c, d, e, f = m
    D = a * d - b * c
    return (d / D, -b / D, -c / D, a / D, (c * f - d * e) / D, (b * e - a * f) / D)


def scale_of(m):
    return math.sqrt(abs(m[0] * m[3] - m[1] * m[2]))


# --- Paths: a list of ("M", p), ("L", p), ("C", p, q, r) and ("Z",) ------------------------

class Path:
    def __init__(self, c=None):
        self.c = c or []

    def __add__(self, o):
        return Path(self.c + o.c)

    def t(self, m):
        return Path([(k[0],) + tuple(app(m, p) for p in k[1:]) for k in self.c])

    def go(self, ctx):
        for k in self.c:
            if k[0] == "M":
                ctx.move_to(*k[1])
            elif k[0] == "L":
                ctx.line_to(*k[1])
            elif k[0] == "C":
                ctx.curve_to(*k[1], *k[2], *k[3])
            else:
                ctx.close_path()

    def bbox(self):
        P = [p for k in self.c for p in k[1:]]
        xs, ys = [p[0] for p in P], [p[1] for p in P]
        return min(xs), min(ys), max(xs), max(ys)


def spl(pts, closed=True):
    """A smooth curve through PTS (centripetal Catmull-Rom); a point (x, y, 0) is a sharp corner."""
    n = len(pts)
    P, sharp, c = [(p[0], p[1]) for p in pts], [len(p) > 2 for p in pts], [("M", (pts[0][0], pts[0][1]))]
    for i in range(n if closed else n - 1):
        p1, p2 = P[i], P[(i + 1) % n]
        p0 = P[i - 1] if (closed or i) else p1
        p3 = P[(i + 2) % n] if (closed or i + 2 < n) else p2
        d1, d2, d3 = (max(math.dist(a, b), 1e-6) ** .5 for a, b in ((p0, p1), (p1, p2), (p2, p3)))
        if p0 == p1 or sharp[i]:
            b1 = (p1[0] + (p2[0] - p1[0]) / 3, p1[1] + (p2[1] - p1[1]) / 3)
        else:
            b1 = tuple((d1 * d1 * p2[j] - d2 * d2 * p0[j] + (2 * d1 * d1 + 3 * d1 * d2 + d2 * d2) * p1[j])
                       / (3 * d1 * (d1 + d2)) for j in (0, 1))
        if p2 == p3 or sharp[(i + 1) % n]:
            b2 = (p2[0] + (p1[0] - p2[0]) / 3, p2[1] + (p1[1] - p2[1]) / 3)
        else:
            b2 = tuple((d3 * d3 * p1[j] - d2 * d2 * p3[j] + (2 * d3 * d3 + 3 * d3 * d2 + d2 * d2) * p2[j])
                       / (3 * d3 * (d3 + d2)) for j in (0, 1))
        c.append(("C", b1, b2, p2))
    return Path(c + [("Z",)] if closed else c)


def sym(half):
    """A closed curve from its right half, top to bottom, the axis at x = 0."""
    r = [tuple(p) for p in half]
    return spl(r + [(-p[0],) + p[1:] for p in reversed(r) if abs(p[0]) > 1e-6])


def ell(x, y, rx, ry=None, r=0):
    k = .5522847
    p = Path([("M", (1, 0)), ("C", (1, k), (k, 1), (0, 1)), ("C", (-k, 1), (-1, k), (-1, 0)),
              ("C", (-1, -k), (-k, -1), (0, -1)), ("C", (k, -1), (1, -k), (1, 0)), ("Z",)])
    return p.t(mul(T(x, y, r=r), T(sx=rx, sy=rx if ry is None else ry)))


def rr(x, y, w, h, r):
    """A rounded rectangle."""
    r = min(r, w / 2, h / 2)
    k = r * .4477
    return Path([("M", (x + r, y)), ("L", (x + w - r, y)), ("C", (x + w - k, y), (x + w, y + k), (x + w, y + r)),
                 ("L", (x + w, y + h - r)), ("C", (x + w, y + h - k), (x + w - k, y + h), (x + w - r, y + h)),
                 ("L", (x + r, y + h)), ("C", (x + k, y + h), (x, y + h - k), (x, y + h - r)),
                 ("L", (x, y + r)), ("C", (x, y + k), (x + k, y), (x + r, y)), ("Z",)])


def line(*p):
    return Path([("M", p[0])] + [("L", q) for q in p[1:]])


def poly(*p):
    return Path(line(*p).c + [("Z",)])


def arc(x, y, r, a0, a1, n=24):
    t = [math.radians(a0 + (a1 - a0) * i / n) for i in range(n + 1)]
    return spl([(x + r * math.cos(a), y + r * math.sin(a)) for a in t], False)


def heart(x, y, s):
    """A heart about 2s wide."""
    p = Path([("M", (0, .9)), ("C", (-.35, .55), (-1, .2), (-1, -.32)), ("C", (-1, -.72), (-.72, -.92), (-.46, -.92)),
              ("C", (-.24, -.92), (-.08, -.78), (0, -.58)), ("C", (.08, -.78), (.24, -.92), (.46, -.92)),
              ("C", (.72, -.92), (1, -.72), (1, -.32)), ("C", (1, .2), (.35, .55), (0, .9)), ("Z",)])
    return p.t(T(x, y, s))


def bezier(p, k, t):
    return tuple((1 - t) ** 3 * p[j] + 3 * (1 - t) ** 2 * t * k[1][j] + 3 * (1 - t) * t * t * k[2][j]
                 + t ** 3 * k[3][j] for j in (0, 1))


def flat(path, n):
    """The points of a one-stroke curve, N to each piece."""
    out, p = [], path.c[0][1]
    for k in path.c[1:]:
        out += [bezier(p, k, i / n) for i in range(n)]
        p = k[3]
    return out + [p]


def flat_all(path):
    """The points of a closed curve of any pieces, 12 to each."""
    out, p = [], path.c[0][1]
    for k in path.c[1:]:
        if k[0] == "C":
            out += [bezier(p, k, i / 12) for i in range(12)]
        elif k[0] == "L":
            out.append(p)
        p = k[-1] if k[0] != "Z" else p
    return out


def taper(pts, widths, caps=False):
    """A brush stroke: the outline of varying width along a smooth curve through PTS."""
    S = flat(spl(pts, False), 12)
    n, L, R = len(S), [], []
    for i, q in enumerate(S):
        a, b = S[max(i - 1, 0)], S[min(i + 1, n - 1)]
        dx, dy = b[0] - a[0], b[1] - a[1]
        ln = math.hypot(dx, dy) or 1
        w = np.interp(i / (n - 1), np.linspace(0, 1, len(widths)), widths) / 2
        L.append((q[0] - dy / ln * w, q[1] + dx / ln * w))
        R.append((q[0] + dy / ln * w, q[1] - dx / ln * w))

    def cap(c, a):
        t0, r = math.atan2(a[1] - c[1], a[0] - c[0]), math.dist(a, c)
        return [(c[0] + r * math.cos(t0 - math.pi * i / 12), c[1] + r * math.sin(t0 - math.pi * i / 12))
                for i in range(1, 12)]
    if caps:
        return poly(*(L + cap(S[-1], L[-1]) + R[::-1] + cap(S[0], R[0])))
    return poly(*(L + R[::-1]))


# --- Paints: a colour, or a gradient of stops (position, colour[, alpha]) ------------------

def ramp(t, stops):
    ps = [q[0] for q in stops]
    cs = np.array([list(rgb(q[1])) + [q[2] if len(q) > 2 else 1.] for q in stops], np.float32)
    return np.stack([np.interp(t, ps, cs[:, i]).astype(np.float32) for i in range(4)], -1)


class Lin:
    def __init__(self, x0, y0, x1, y1, *stops):
        self.g, self.stops = (x0, y0, x1, y1), stops

    def at(self, X, Y):
        x0, y0, x1, y1 = self.g
        dx, dy = x1 - x0, y1 - y0
        return ramp(((X - x0) * dx + (Y - y0) * dy) / (dx * dx + dy * dy), self.stops)


class Rad:
    def __init__(self, x, y, r, *stops):
        self.g, self.stops = (x, y, r), stops

    def at(self, X, Y):
        x, y, r = self.g
        return ramp(np.sqrt(((X - x) / r) ** 2 + ((Y - y) / r) ** 2), self.stops)


def blur(a, s):
    """A Gaussian blur of the 2-D array A (at S over 6, worked out on a smaller copy)."""
    if s < .3:
        return a
    h, w = a.shape
    f = max(1, int(s / 3))
    b = np.asarray(Image.fromarray(a).resize((math.ceil(w / f), math.ceil(h / f)), Image.BOX)) if f > 1 else a
    q = s / f
    R = int(q * 3 + 1)
    k = np.exp(-np.arange(-R, R + 1) ** 2 / (2 * q * q))
    k /= k.sum()
    for ax in (0, 1):
        pad = [(0, 0), (0, 0)]
        pad[ax] = (R, R)
        p, o = np.pad(b, pad, mode="edge"), np.zeros_like(b)
        for i, v in enumerate(k):
            o += np.float32(v) * (p[i:i + b.shape[0], :] if ax == 0 else p[:, i:i + b.shape[1]])
        b = o
    return np.asarray(Image.fromarray(b).resize((w, h), Image.BICUBIC)) if f > 1 else b


def noise(h, w, cell, seed, octaves=1):
    """Smooth value noise, about -1 to 1."""
    rng, o, amp, tot = np.random.default_rng(seed), np.zeros((h, w), np.float32), 1, 0
    for k in range(octaves):
        c = max(cell / (2 ** k), 1)
        g = rng.uniform(-1, 1, (int(h / c) + 3, int(w / c) + 3)).astype(np.float32)
        big = Image.fromarray(g).resize((int(g.shape[1] * c), int(g.shape[0] * c)), Image.BICUBIC)
        o += amp * np.asarray(big)[:h, :w]
        tot += amp
        amp *= .5
    return o / tot


class Group:
    """A premultiplied RGBA float32 picture of BOX (x0, y0, x1, y1), in design pixels."""

    def __init__(self, box):
        self._box(*(int(v * SS) for v in box))
        self.m = T(s=SS)

    def _box(self, x0, y0, x1, y1):
        self.x0, self.y0, self.w, self.h = x0, y0, x1 - x0, y1 - y0
        self.a = np.zeros((self.h, self.w, 4), np.float32)

    @contextlib.contextmanager
    def at(self, *a, **k):
        o = self.m
        self.m = mul(o, T(*a, **k))
        try:
            yield self
        finally:
            self.m = o

    def sub(self, box):
        """An empty layer over BOX (in the current coordinates), to be put() back."""
        q = [app(self.m, p) for p in ((box[0], box[1]), (box[2], box[1]), (box[0], box[3]), (box[2], box[3]))]
        x0 = max(self.x0, int(min(p[0] for p in q)))
        y0 = max(self.y0, int(min(p[1] for p in q)))
        x1 = max(x0 + 2, min(self.x0 + self.w, int(max(p[0] for p in q)) + 1))
        y1 = max(y0 + 2, min(self.y0 + self.h, int(max(p[1] for p in q)) + 1))
        g = Group.__new__(Group)
        g._box(x0, y0, x1, y1)
        g.m = self.m
        return g

    def _clip(self, x0, y0, x1, y1):
        """The part of a box (in subpixels) inside the layer, or None."""
        X0, Y0 = max(x0, self.x0), max(y0, self.y0)
        X1, Y1 = min(x1, self.x0 + self.w), min(y1, self.y0 + self.h)
        return (X0, Y0, X1, Y1) if X1 > X0 and Y1 > Y0 else None

    def _here(self, X0, Y0, X1, Y1):
        return slice(Y0 - self.y0, Y1 - self.y0), slice(X0 - self.x0, X1 - self.x0)

    def cov(self, path, bl=0, width=None):
        """(coverage, slices) of PATH filled, or stroked WIDTH wide, blurred by BL; or None."""
        sc = scale_of(self.m)
        p = path.t(self.m)
        b, pad = p.bbox(), bl * sc * 3 + (width or 0) * sc + 3
        x0, y0 = int(max(self.x0 - pad, b[0] - pad)), int(max(self.y0 - pad, b[1] - pad))
        x1 = int(min(self.x0 + self.w + pad, b[2] + pad)) + 1
        y1 = int(min(self.y0 + self.h + pad, b[3] + pad)) + 1
        if x1 <= x0 or y1 <= y0:
            return None
        su = cairo.ImageSurface(cairo.FORMAT_A8, x1 - x0, y1 - y0)
        c = cairo.Context(su)
        c.translate(-x0, -y0)
        c.set_antialias(cairo.ANTIALIAS_BEST)
        p.go(c)
        if width:
            c.set_line_width(width * sc)
            c.set_line_cap(cairo.LINE_CAP_ROUND)
            c.set_line_join(cairo.LINE_JOIN_ROUND)
            c.stroke()
        else:
            c.fill()
        su.flush()
        a = np.frombuffer(su.get_data(), np.uint8).reshape(y1 - y0, su.get_stride())[:, :x1 - x0]
        a = a.astype(np.float32) / 255
        if bl:
            a = blur(a, bl * sc)
        q = self._clip(x0, y0, x1, y1)
        return None if q is None else (a[q[1] - y0:q[3] - y0, q[0] - x0:q[2] - x0], self._here(*q))

    def grid(self, sl):
        """The design coordinates of the pixels in SL."""
        ys, xs = np.mgrid[sl[0], sl[1]].astype(np.float32)
        m = inv(self.m)
        xs += self.x0 + .5
        ys += self.y0 + .5
        return m[0] * xs + m[2] * ys + m[4], m[1] * xs + m[3] * ys + m[5]

    def paint(self, cv, sl, col, al=1, atop=False):
        if isinstance(col, (Lin, Rad)):
            C = col.at(*self.grid(sl))
            c, A = C[..., :3], cv * C[..., 3] * al
        else:
            c, A = rgb(col)[None, None], cv * al
        d, A = self.a[sl], A[..., None]
        if atop:                       # only where something is already
            d[..., :3] = c * A * d[..., 3:4] + d[..., :3] * (1 - A)
        else:
            d[..., :3] = c * A + d[..., :3] * (1 - A)
            d[..., 3:4] = A + d[..., 3:4] * (1 - A)

    def fill(self, path, col, al=1, bl=0, atop=False):
        r = self.cov(path, bl)
        if r is not None:
            self.paint(*r, col, al, atop)

    def stroke(self, path, col, w, al=1):
        r = self.cov(path, 0, w)
        if r is not None:
            self.paint(*r, col, al)

    def put(self, g):
        q = self._clip(g.x0, g.y0, g.x0 + g.w, g.y0 + g.h)
        if q is not None:
            s, sl = g.a[g._here(*q)], self._here(*q)
            self.a[sl] = s + self.a[sl] * (1 - s[..., 3:4])

    def shadow(self, g, col, al, bl, dx, dy):
        """The soft shadow of layer G, painted here (before G itself is put)."""
        sc = scale_of(self.m)
        pad = int(bl * sc * 3) + 2
        a = blur(np.pad(g.a[..., 3], pad), bl * sc)
        t = Group.__new__(Group)
        x, y = g.x0 - pad + int(dx * sc), g.y0 - pad + int(dy * sc)
        t._box(x, y, x + a.shape[1], y + a.shape[0])
        t.a = np.concatenate([a[..., None] * rgb(col)[None, None], a[..., None]], -1) * al
        self.put(t)

    def under(self, x, y):
        """The picture's own premultiplied RGBA at the point X, Y (of the nearest pixel inside it)."""
        x, y = app(self.m, (x, y))
        return self.a[min(max(int(y) - self.y0, 0), self.h - 1), min(max(int(x) - self.x0, 0), self.w - 1)]

    def hairs(self, hairs, width, al):
        """Fine hairs over the picture: (x, y, angle, angle of the outer half, length, colour)."""
        su = cairo.ImageSurface(cairo.FORMAT_ARGB32, self.w, self.h)
        c = cairo.Context(su)
        c.translate(-self.x0, -self.y0)
        c.transform(cairo.Matrix(*self.m))
        for x, y, a, b, ln, col in hairs:
            a, b = math.radians(a), math.radians(b)
            mx, my = x + math.cos(a) * ln / 2, y + math.sin(a) * ln / 2
            ex, ey = mx + math.cos(b) * ln / 2, my + math.sin(b) * ln / 2
            nx, ny = -math.sin(a) * width / 2, math.cos(a) * width / 2
            c.set_source_rgba(*(float(v) for v in col), al)
            c.move_to(x + nx, y + ny)
            c.curve_to(mx + nx, my + ny, mx + nx, my + ny, ex, ey)
            c.curve_to(mx - nx, my - ny, mx - nx, my - ny, x - nx, y - ny)
            c.fill()
        su.flush()
        a = np.frombuffer(su.get_data(), np.uint8).reshape(self.h, self.w, 4).astype(np.float32) / 255
        t = Group.__new__(Group)
        t._box(self.x0, self.y0, self.x0 + self.w, self.y0 + self.h)
        t.a = a[..., [2, 1, 0, 3]]
        self.put(t)

    def fur(self, region, angle, length, n, seed, width, var, al=.55):
        """N hairs with their roots in REGION where the picture is opaque, each in the colour under it, a
        little varied (VAR).  ANGLE(x, y) and LENGTH(x, y) say how they lie."""
        rng, out = np.random.default_rng(seed), []
        xs, ys = rng.uniform(region[0], region[2], n), rng.uniform(region[1], region[3], n)
        for x, y, j, k, b, c in zip(xs, ys, rng.normal(0, 1, n), rng.uniform(.7, 1.25, n), rng.normal(0, 9, n),
                                    rng.normal(0, 12, n)):
            q = self.under(x, y)
            if q[3] >= .9:
                a = angle(x, y) + b
                out.append((x, y, a, a + c, length(x, y) * k, np.clip(q[:3] * (1 + var * j) + .02 * j, 0, 1)))
        self.hairs(out, width, al)

    def edge_fur(self, path, length, seed, width, var=.08, al=.7, step=2.2, spread=12, lean=lambda x, y: 0,
                 short=lambda x, y: 1, keep=lambda x, y: True):
        """Hairs all along the closed curve PATH, outwards and LEAN(x, y) degrees more, so that its edge
        is soft; SHORT(x, y) shortens them."""
        rng, pts, out, carry = np.random.default_rng(seed), flat_all(path), [], 0
        turn = 90 if sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(pts, pts[1:] + pts[:1])) > 0 else -90
        for a, b in zip(pts, pts[1:] + pts[:1]):
            ln, t = math.dist(a, b), carry
            if ln < 1e-6:
                continue
            th = math.degrees(math.atan2(b[1] - a[1], b[0] - a[0])) - turn
            while t < ln:
                x, y, q = a[0] + (b[0] - a[0]) * t / ln, a[1] + (b[1] - a[1]) * t / ln, rng.uniform(1, 5)
                x, y = x - math.cos(math.radians(th)) * q, y - math.sin(math.radians(th)) * q
                u, w = self.under(x, y), th + lean(x, y) + rng.normal(0, spread)
                size, tone = rng.uniform(.6, 1.3), 1 + var * rng.normal()
                if u[3] >= .6 and keep(x, y):
                    out.append((x, y, w, w, (length * size + 3) * short(x, y), np.clip(u[:3] / u[3] * tone, 0, 1)))
                t += step
            carry = t - ln
        self.hairs(out, width, al)

    def text(self, x, y, t, font, size, col, anchor="l", track=0):
        """T on baseline Y in the font file FONT; its width.  ANCHOR l or m; TRACK in 1/1000 em."""
        sc = scale_of(self.m)
        f = ImageFont.truetype(font, round(size * sc))
        px, py = app(self.m, (x, y))
        tr = track * size * sc / 1000
        adv = [f.getlength(t[i:i + 2]) - (f.getlength(t[i + 1]) if i + 1 < len(t) else 0) + tr for i in range(len(t))]
        w = sum(adv) - tr
        px -= w / 2 if anchor == "m" else 0
        base = int(size * sc * 1.15)
        im = np.zeros((int(size * sc * 1.6), int(w) + 20), np.uint8)
        cx = 8 + px - int(px)
        for ch, a in zip(t, adv):
            k = Image.new("L", im.shape[::-1], 0)
            ImageDraw.Draw(k).text((cx, base), ch, font=f, fill=255, anchor="ls")
            im = np.maximum(im, np.asarray(k))
            cx += a
        x0, y0 = int(px) - 8, round(py) - base
        q = self._clip(x0, y0, x0 + im.shape[1], y0 + im.shape[0])
        if q is not None:
            cv = im[q[1] - y0:q[3] - y0, q[0] - x0:q[2] - x0].astype(np.float32) / 255
            self.paint(cv, self._here(*q), col)
        return w / sc

    def small(self, scale=1.0):
        """The picture scaled down to SCALE design size: premultiplied RGBA floats, 0 to 1."""
        w, h = round(self.w / SS * scale), round(self.h / SS * scale)
        a = np.clip(self.a, 0, 1)
        ch = [np.asarray(Image.fromarray(a[..., i]).resize((w, h), Image.BOX if scale == 1 else Image.LANCZOS))
              for i in range(4)]
        return np.clip(np.stack(ch, -1), 0, 1)


def opaque(a, seed=5):
    """Opaque floats as 8-bit RGB, dithered, so that a wide gradient shows no bands."""
    d = np.random.default_rng(seed).uniform(-.5, .5, a.shape[:2] + (3,))
    return np.clip(np.rint(a[..., :3] * 255 + d), 0, 255).astype(np.uint8)


def straight(a, under):
    """Premultiplied floats as 8-bit straight RGBA.  Fully clear pixels get the colour UNDER:
    GRUB scales colour and alpha apart, and black there would leave a dark fringe."""
    c = np.where(a[..., 3:4] > 1 / 510, a[..., :3] / np.maximum(a[..., 3:4], 1e-6), rgb(under)[None, None])
    return np.clip(np.rint(np.concatenate([c, a[..., 3:4]], -1) * 255), 0, 255).astype(np.uint8)
