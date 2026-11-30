"""Writes the SVG face parts (eyes, pupils, lids, mouths, extras) of the built-in
characters. Run from the repository root: `python tools/make_face_parts.py`.

The bodies (characters/*/body.png) were generated with an image model with the face left
blank; the coordinates below (eye centres, mouth position) were measured on them."""
import math
import os
import sys

INK = "#0d2208"
WHITE = "#ffffff"
PUPIL = "#24160f"
IRIS = "#5b3a1c"
MOUTH = "#6e1f2b"
TONGUE = "#ff7d8e"
TEETH = "#fffdf4"


def svg(size, body):
    w, h = size
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" '
            f'width="{w}" height="{h}">\n{body}\n</svg>\n')


def write(root, name, size, body):
    path = os.path.join(root, name + ".svg")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(svg(size, body))


def stroke(width=5, color=INK):
    return f'fill="none" stroke="{color}" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round"'


class Face:
    def __init__(self, root, size, eyes, eye_r, skin, mouth_at, line=5.0):
        self.root, self.size, self.eyes, self.eye_r = root, size, eyes, eye_r
        self.skin, self.mouth_at, self.line = skin, mouth_at, line

    mouth_scale = 1.0

    def put(self, name, body):
        if name.startswith("mouth/") and self.mouth_scale != 1.0:
            mx, my = self.mouth_at
            k = self.mouth_scale
            body = f'<g transform="translate({mx},{my}) scale({k}) translate({-mx},{-my})">{body}</g>'
        write(self.root, name, self.size, body)

    # ---------- eyes ----------
    def whites(self, grow=1.0):
        rx, ry = self.eye_r
        return "\n".join(
            f'<ellipse cx="{x}" cy="{y}" rx="{rx*grow:.1f}" ry="{ry*grow:.1f}" fill="{WHITE}" '
            f'stroke="{INK}" stroke-width="{self.line}"/>' for x, y in self.eyes)

    def outline_only(self):
        rx, ry = self.eye_r
        return "\n".join(
            f'<ellipse cx="{x}" cy="{y}" rx="{rx}" ry="{ry}" {stroke(self.line)}/>' for x, y in self.eyes)

    def clips(self):
        rx, ry = self.eye_r
        return "<defs>" + "".join(
            f'<clipPath id="eye{i}"><ellipse cx="{x}" cy="{y}" rx="{rx}" ry="{ry}"/></clipPath>'
            for i, (x, y) in enumerate(self.eyes)) + "</defs>"

    def lid(self, top_drop, slant=0.0, bottom_rise=None):
        """Skin over the eye from the top down to `top_drop` (fraction of ry above centre,
        negative = below centre). `slant` tilts the lid towards the nose (angry)."""
        rx, ry = self.eye_r
        parts = [self.clips()]
        for i, (x, y) in enumerate(self.eyes):
            edge = y - ry * top_drop
            # The corner nearer the nose drops by `slant` (rises when negative).
            if x < self.mouth_at[0]:
                ly, ry_ = edge - slant * ry, edge + slant * ry
            else:
                ly, ry_ = edge + slant * ry, edge - slant * ry
            shape = (f'M{x-rx-6},{y-ry-6} L{x+rx+6},{y-ry-6} L{x+rx+6},{ry_:.1f} '
                     f'Q{x},{(ly+ry_)/2+ry*0.10:.1f} {x-rx-6},{ly:.1f} Z')
            parts.append(f'<g clip-path="url(#eye{i})"><path d="{shape}" fill="{self.skin}"/>'
                         f'<path d="M{x-rx},{ly:.1f} Q{x},{(ly+ry_)/2+ry*0.10:.1f} {x+rx},{ry_:.1f}" {stroke(self.line+1)}/></g>')
            if bottom_rise is not None:
                b = y + ry * bottom_rise
                parts.append(f'<g clip-path="url(#eye{i})"><path d="M{x-rx-6},{y+ry+6} L{x+rx+6},{y+ry+6} '
                             f'L{x+rx+6},{b} Q{x},{b-ry*0.12:.1f} {x-rx-6},{b} Z" fill="{self.skin}"/>'
                             f'<path d="M{x-rx},{b} Q{x},{b-ry*0.12:.1f} {x+rx},{b}" {stroke(self.line-1)}/></g>')
        parts.append(self.outline_only())
        return "\n".join(parts)

    def pupils(self, r, iris=True):
        out = []
        for x, y in self.eyes:
            prx, pry = r
            if iris:
                out.append(f'<ellipse cx="{x}" cy="{y}" rx="{prx}" ry="{pry}" fill="{IRIS}"/>')
                out.append(f'<ellipse cx="{x}" cy="{y+1}" rx="{prx*0.72:.1f}" ry="{pry*0.74:.1f}" fill="{PUPIL}"/>')
            else:
                out.append(f'<ellipse cx="{x}" cy="{y}" rx="{prx}" ry="{pry}" fill="{PUPIL}"/>')
            out.append(f'<circle cx="{x+prx*0.35:.1f}" cy="{y-pry*0.38:.1f}" r="{prx*0.34:.1f}" fill="{WHITE}"/>')
            out.append(f'<circle cx="{x-prx*0.32:.1f}" cy="{y+pry*0.36:.1f}" r="{prx*0.16:.1f}" fill="{WHITE}"/>')
        return "\n".join(out)

    def arcs(self, up):
        rx, ry = self.eye_r
        out = []
        for x, y in self.eyes:
            if up:  # ^ ^
                out.append(f'<path d="M{x-rx*0.8:.1f},{y+ry*0.25:.1f} Q{x},{y-ry*0.75:.1f} {x+rx*0.8:.1f},{y+ry*0.25:.1f}" {stroke(self.line+2.5)}/>')
            else:  # closed, lashes down
                out.append(f'<path d="M{x-rx*0.8:.1f},{y+ry*0.05:.1f} Q{x},{y+ry*0.55:.1f} {x+rx*0.8:.1f},{y+ry*0.05:.1f}" {stroke(self.line+2.5)}/>')
        return "\n".join(out)

    def star_eyes(self):
        rx, ry = self.eye_r
        out = [self.whites()]
        for x, y in self.eyes:
            out.append(f'<path d="{star_path(x, y + 2, rx * 0.78, rx * 0.36, 5)}" fill="#ffc928" stroke="#e08a00" stroke-width="2.5" stroke-linejoin="round"/>')
            out.append(f'<circle cx="{x+rx*0.22:.1f}" cy="{y-ry*0.22:.1f}" r="{rx*0.13:.1f}" fill="{WHITE}"/>')
        return "\n".join(out)

    def dizzy_eyes(self):
        rx, ry = self.eye_r
        out = [self.whites()]
        for x, y in self.eyes:
            pts = []
            for k in range(0, 64):
                a = k / 64 * 2.6 * 2 * math.pi
                rad = rx * 0.72 * k / 64
                pts.append(f"{x + rad*math.cos(a):.1f},{y + rad*math.sin(a)*ry/rx:.1f}")
            out.append(f'<polyline points="{" ".join(pts)}" {stroke(self.line-0.5, PUPIL)}/>')
        return "\n".join(out)

    def eyes_all(self):
        self.put("eyes/open", self.whites())
        self.put("eyes/half", self.whites())
        self.put("lids/half", self.lid(0.05))
        self.put("eyes/focus", self.whites())
        self.put("lids/focus", self.lid(0.25, bottom_rise=0.55))
        self.put("eyes/angry", self.whites())
        self.put("lids/angry", self.lid(0.35, slant=0.35))
        self.put("eyes/sad", self.whites())
        self.put("lids/sad", self.lid(0.45, slant=-0.3))
        self.put("eyes/closed", self.arcs(False))
        self.put("eyes/happy", self.arcs(True))
        self.put("eyes/wide", self.whites(1.12) + "\n" + self.pupils((self.eye_r[0] * 0.30, self.eye_r[0] * 0.30), iris=False))
        self.put("eyes/star", self.star_eyes())
        self.put("eyes/dizzy", self.dizzy_eyes())


def star_path(cx, cy, outer, inner, points, turn=-90):
    pts = []
    for k in range(points * 2):
        r = outer if k % 2 == 0 else inner
        a = math.radians(turn + k * 180 / points)
        pts.append(f"{cx + r*math.cos(a):.1f},{cy + r*math.sin(a):.1f}")
    return "M" + " L".join(pts) + " Z"


def sparkle(cx, cy, r, color="#ffd23f"):
    d = (f"M{cx},{cy-r} Q{cx+r*0.18:.1f},{cy-r*0.18:.1f} {cx+r},{cy} Q{cx+r*0.18:.1f},{cy+r*0.18:.1f} {cx},{cy+r} "
         f"Q{cx-r*0.18:.1f},{cy+r*0.18:.1f} {cx-r},{cy} Q{cx-r*0.18:.1f},{cy-r*0.18:.1f} {cx},{cy-r} Z")
    return f'<path d="{d}" fill="{color}" stroke="{INK}" stroke-width="2.5" stroke-linejoin="round"/>'


def z_letter(x, y, s):
    return (f'<path d="M{x},{y} L{x+s},{y} L{x},{y+s} L{x+s},{y+s}" fill="none" stroke="{INK}" '
            f'stroke-width="{s*0.42+4:.1f}" stroke-linecap="round" stroke-linejoin="round"/>'
            f'<path d="M{x},{y} L{x+s},{y} L{x},{y+s} L{x+s},{y+s}" fill="none" stroke="#9fd6ff" '
            f'stroke-width="{s*0.42:.1f}" stroke-linecap="round" stroke-linejoin="round"/>')


def drop(x, y, s):
    return (f'<path d="M{x},{y} C{x+s*0.15},{y+s*0.35} {x+s*0.55},{y+s*0.6} {x+s*0.55},{y+s*0.95} '
            f'A{s*0.55},{s*0.55} 0 0 1 {x-s*0.55},{y+s*0.95} C{x-s*0.55},{y+s*0.6} {x-s*0.15},{y+s*0.35} {x},{y} Z" '
            f'fill="#7fd0ff" stroke="{INK}" stroke-width="3.5" stroke-linejoin="round"/>'
            f'<ellipse cx="{x-s*0.18:.1f}" cy="{y+s*0.9:.1f}" rx="{s*0.12:.1f}" ry="{s*0.2:.1f}" fill="#ffffff"/>')


def anger(x, y, s):
    # the manga "popping vein": four brackets bulging away from the centre
    g = s * 0.22  # gap from the centre
    arms = []
    for sx, sy in ((1, 1), (-1, 1), (-1, -1), (1, -1)):
        arms.append(f'M{x+sx*g:.1f},{y+sy*s:.1f} Q{x+sx*g:.1f},{y+sy*g:.1f} {x+sx*s:.1f},{y+sy*g:.1f}')
    d = " ".join(arms)
    return (f'<path d="{d}" fill="none" stroke="{INK}" stroke-width="13" stroke-linecap="round"/>'
            f'<path d="{d}" fill="none" stroke="#ff3b3b" stroke-width="7" stroke-linecap="round"/>')


def exclaim(x, y, s):
    return (f'<path d="M{x-s*0.16:.1f},{y} L{x+s*0.16:.1f},{y} L{x+s*0.08:.1f},{y+s*0.68:.1f} L{x-s*0.08:.1f},{y+s*0.68:.1f} Z" '
            f'fill="#ff4d4d" stroke="{INK}" stroke-width="3.5" stroke-linejoin="round"/>'
            f'<circle cx="{x}" cy="{y+s*0.88:.1f}" r="{s*0.11:.1f}" fill="#ff4d4d" stroke="{INK}" stroke-width="3.5"/>')


def question(x, y, s):
    d = (f"M{x-s*0.3:.1f},{y+s*0.22:.1f} C{x-s*0.3:.1f},{y-s*0.12:.1f} {x+s*0.32:.1f},{y-s*0.12:.1f} "
         f"{x+s*0.32:.1f},{y+s*0.22:.1f} C{x+s*0.32:.1f},{y+s*0.42:.1f} {x},{y+s*0.42:.1f} {x},{y+s*0.62:.1f}")
    return (f'<path d="{d}" fill="none" stroke="{INK}" stroke-width="{s*0.2+5:.1f}" stroke-linecap="round"/>'
            f'<path d="{d}" fill="none" stroke="#5ab8ff" stroke-width="{s*0.2:.1f}" stroke-linecap="round"/>'
            f'<circle cx="{x}" cy="{y+s*0.86:.1f}" r="{s*0.11+2.5:.1f}" fill="{INK}"/>'
            f'<circle cx="{x}" cy="{y+s*0.86:.1f}" r="{s*0.11:.1f}" fill="#5ab8ff"/>')


def note(x, y, s):
    return (f'<path d="M{x},{y+s} L{x},{y} L{x+s*0.7:.1f},{y-s*0.2:.1f} L{x+s*0.7:.1f},{y+s*0.8:.1f}" '
            f'fill="none" stroke="{INK}" stroke-width="5" stroke-linejoin="round"/>'
            f'<ellipse cx="{x-s*0.16:.1f}" cy="{y+s:.1f}" rx="{s*0.2:.1f}" ry="{s*0.15:.1f}" fill="{INK}"/>'
            f'<ellipse cx="{x+s*0.54:.1f}" cy="{y+s*0.8:.1f}" rx="{s*0.2:.1f}" ry="{s*0.15:.1f}" fill="{INK}"/>')


def blush(cheeks, r):
    out = []
    for x, y in cheeks:
        out.append(f'<ellipse cx="{x}" cy="{y}" rx="{r*1.15:.1f}" ry="{r*0.75:.1f}" fill="#ff6f8a" opacity="0.55"/>')
        for k in (-1, 0, 1):
            out.append(f'<path d="M{x+k*r*0.45-r*0.15:.1f},{y+r*0.3:.1f} L{x+k*r*0.45+r*0.15:.1f},{y-r*0.3:.1f}" {stroke(3, "#d6455f")}/>')
    return "\n".join(out)


def extras(face, head_top, head_left, head_right, cheeks, cheek_r):
    t, l, r = head_top, head_left, head_right
    face.put("extras/sparkles", sparkle(l + 6, t + 30, 22) + sparkle(r - 4, t + 16, 17) + sparkle(r + 6, t + 120, 13, "#fff3a0"))
    face.put("extras/sweat", drop(r - 30, t + 40, 30))
    face.put("extras/zzz", z_letter(r - 70, t + 26, 18) + z_letter(r - 42, t + 2, 14) + z_letter(r - 18, t - 18, 10))
    face.put("extras/anger", anger(r - 36, t + 30, 26))
    face.put("extras/exclaim", exclaim(r - 20, t - 22, 50))
    face.put("extras/question", question(r - 22, t - 22, 46))
    face.put("extras/blush", blush(cheeks, cheek_r))
    face.put("extras/stars", sparkle(l + 40, t + 4, 13, "#ffe066") + sparkle((l + r) / 2, t - 12, 15, "#ffe066") + sparkle(r - 40, t + 4, 13, "#ffe066"))
    face.put("extras/note", note(r - 40, t - 6, 34))


def gecko(root):
    size = (411, 460)
    face = Face(root, size, eyes=[(142, 148), (256, 148)], eye_r=(34, 39), skin="#b3de38",
                mouth_at=(199, 214))
    face.mouth_scale = 1.3
    face.eyes_all()
    face.put("pupils", face.pupils((21, 25)))
    mx, my = face.mouth_at

    def open_mouth(half_w, depth, top_curve=4, tongue=True, teeth=False):
        d = (f"M{mx-half_w},{my-2} Q{mx},{my+top_curve} {mx+half_w},{my-2} "
             f"Q{mx+half_w*0.9:.1f},{my+depth} {mx},{my+depth} Q{mx-half_w*0.9:.1f},{my+depth} {mx-half_w},{my-2} Z")
        parts = [f'<clipPath id="m"><path d="{d}"/></clipPath>', f'<path d="{d}" fill="{MOUTH}"/>']
        if teeth:
            parts.append(f'<rect x="{mx-half_w}" y="{my-6}" width="{half_w*2}" height="{depth*0.32+6:.1f}" fill="{TEETH}" clip-path="url(#m)"/>')
        if tongue:
            parts.append(f'<ellipse cx="{mx+half_w*0.15:.1f}" cy="{my+depth*0.98:.1f}" rx="{half_w*0.62:.1f}" ry="{depth*0.42:.1f}" fill="{TONGUE}" clip-path="url(#m)"/>')
        parts.append(f'<path d="{d}" {stroke(5)}/>')
        return "\n".join(parts)

    face.put("mouth/closed", f'<path d="M{mx-26},{my-4} Q{mx},{my+14} {mx+26},{my-4}" {stroke(5.5)}/>'
             f'<path d="M{mx-30},{my-8} Q{mx-28},{my-2} {mx-24},{my-2}" {stroke(4)}/>'
             f'<path d="M{mx+30},{my-8} Q{mx+28},{my-2} {mx+24},{my-2}" {stroke(4)}/>')
    face.put("mouth/small", open_mouth(16, 15))
    face.put("mouth/open", open_mouth(23, 25))
    face.put("mouth/wide", open_mouth(30, 34, top_curve=6))
    face.put("mouth/smile", open_mouth(34, 30, top_curve=8, teeth=True))
    face.put("mouth/o", f'<ellipse cx="{mx}" cy="{my+12}" rx="13" ry="16" fill="{MOUTH}" {stroke(5)[12:]}/>'
             f'<ellipse cx="{mx}" cy="{my+20}" rx="7" ry="5" fill="{TONGUE}"/>')
    face.put("mouth/frown", f'<path d="M{mx-22},{my+16} Q{mx},{my-2} {mx+22},{my+16}" {stroke(5.5)}/>')
    face.put("mouth/grit", f'<rect x="{mx-24}" y="{my-2}" width="48" height="22" rx="9" fill="{TEETH}" stroke="{INK}" stroke-width="5"/>'
             f'<path d="M{mx-22},{my+9} L{mx+22},{my+9} M{mx-8},{my} L{mx-8},{my+18} M{mx+8},{my} L{mx+8},{my+18}" {stroke(3)}/>')
    face.put("mouth/wavy", f'<path d="M{mx-26},{my+8} q6.5,-8 13,0 t13,0 t13,0 t13,0" {stroke(5)}/>')
    face.put("mouth/cat", f'<path d="M{mx-20},{my} Q{mx-10},{my+14} {mx},{my+2} Q{mx+10},{my+14} {mx+20},{my}" {stroke(5)}/>')
    extras(face, head_top=48, head_left=40, head_right=372, cheeks=[(100, 205), (298, 205)], cheek_r=26)


def parrot(root):
    size = (389, 456)
    cream = "#ffe3b7"
    face = Face(root, size, eyes=[(144, 160), (246, 160)], eye_r=(31, 36), skin=cream,
                mouth_at=(195, 204))
    face.mouth_scale = 1.5
    face.eyes_all()
    face.put("pupils", face.pupils((19, 23)))
    bx, by = face.mouth_at
    upper_col, lower_col = "#ffb534", "#f08a1c"

    def beak(open_by, tongue=True, smile=False, frown=False):
        """Hooked parrot beak; the lower half drops by `open_by`."""
        parts = []
        # mouth cavity and lower beak
        ly = by + 14 + open_by
        if open_by > 0:
            cav = f"M{bx-20},{by+10} Q{bx},{by+16} {bx+20},{by+10} L{bx+15},{ly} Q{bx},{ly+12} {bx-15},{ly} Z"
            parts.append(f'<path d="{cav}" fill="{MOUTH}" stroke="{INK}" stroke-width="4.5" stroke-linejoin="round"/>')
            if tongue:
                parts.append(f'<ellipse cx="{bx}" cy="{ly-2}" rx="10" ry="{min(7, 2 + open_by*0.3):.1f}" fill="{TONGUE}"/>')
        lower = (f"M{bx-16},{ly-4} Q{bx},{ly+(4 if frown else 0)} {bx+16},{ly-4} "
                 f"Q{bx+12},{ly+12} {bx},{ly+14} Q{bx-12},{ly+12} {bx-16},{ly-4} Z")
        parts.append(f'<path d="{lower}" fill="{lower_col}" stroke="{INK}" stroke-width="4.5" stroke-linejoin="round"/>')
        # upper beak with a hook
        up = (f"M{bx-24},{by+8} C{bx-26},{by-14} {bx+26},{by-14} {bx+24},{by+8} "
              f"C{bx+22},{by+20} {bx+8},{by+24} {bx+2},{by+34} C{bx-4},{by+24} {bx-22},{by+20} {bx-24},{by+8} Z")
        parts.append(f'<path d="{up}" fill="{upper_col}" stroke="{INK}" stroke-width="4.5" stroke-linejoin="round"/>')
        parts.append(f'<path d="M{bx-12},{by-2} Q{bx-4},{by-7} {bx+6},{by-5}" {stroke(3.5, "#ffe2a6")}/>')
        parts.append(f'<circle cx="{bx-9}" cy="{by+4}" r="2.4" fill="{INK}"/><circle cx="{bx+9}" cy="{by+4}" r="2.4" fill="{INK}"/>')
        if smile:
            parts.append(f'<path d="M{bx-34},{by+12} Q{bx-28},{by+20} {bx-20},{by+18}" {stroke(4)}/>'
                         f'<path d="M{bx+34},{by+12} Q{bx+28},{by+20} {bx+20},{by+18}" {stroke(4)}/>')
        return "\n".join(parts)

    face.put("mouth/closed", beak(0))
    face.put("mouth/small", beak(8))
    face.put("mouth/open", beak(16))
    face.put("mouth/wide", beak(25))
    face.put("mouth/o", beak(20, tongue=False))
    face.put("mouth/smile", beak(10, smile=True))
    face.put("mouth/cat", beak(0, smile=True))
    face.put("mouth/frown", beak(0, frown=True))
    face.put("mouth/grit", beak(4, tongue=False))
    face.put("mouth/wavy", beak(3, tongue=False))
    extras(face, head_top=58, head_left=36, head_right=352, cheeks=[(60, 220), (328, 220)], cheek_r=28)


def open_mouth(mx, my, half_w, depth, top_curve=4, tongue=True, teeth=False, fangs=False, buck=False):
    """A rounded open mouth hanging from (mx, my): cavity, optional teeth, tongue, outline."""
    d = (f"M{mx-half_w},{my-2} Q{mx},{my+top_curve} {mx+half_w},{my-2} "
         f"Q{mx+half_w*0.9:.1f},{my+depth} {mx},{my+depth} Q{mx-half_w*0.9:.1f},{my+depth} {mx-half_w},{my-2} Z")
    parts = ['<clipPath id="m"><path d="' + d + '"/></clipPath>', f'<path d="{d}" fill="{MOUTH}"/>']
    if teeth:
        parts.append(f'<rect x="{mx-half_w}" y="{my-6}" width="{half_w*2}" height="{depth*0.32+6:.1f}" fill="{TEETH}" clip-path="url(#m)"/>')
    if tongue:
        parts.append(f'<ellipse cx="{mx+half_w*0.15:.1f}" cy="{my+depth*0.98:.1f}" rx="{half_w*0.62:.1f}" ry="{depth*0.42:.1f}" fill="{TONGUE}" clip-path="url(#m)"/>')
    if fangs:
        for sx in (-1, 1):
            fx = mx + sx * half_w * 0.5
            parts.append(f'<path d="M{fx-4.5:.1f},{my-1} L{fx+4.5:.1f},{my-1} L{fx:.1f},{my+9} Z" fill="{TEETH}" '
                         f'stroke="{INK}" stroke-width="2" stroke-linejoin="round" clip-path="url(#m)"/>')
    if buck:  # two front teeth, for rodents
        parts.append(f'<path d="M{mx-11},{my-3} L{mx+11},{my-3} L{mx+11},{my+13} Q{mx+11},{my+16} {mx+8},{my+16} '
                     f'L{mx-8},{my+16} Q{mx-11},{my+16} {mx-11},{my+13} Z" fill="{TEETH}" stroke="{INK}" stroke-width="3" stroke-linejoin="round"/>'
                     f'<path d="M{mx},{my-2} L{mx},{my+15}" {stroke(2.5)}/>')
    parts.append(f'<path d="{d}" {stroke(5)}/>')
    return "\n".join(parts)


def basic_mouths(face, extra=""):
    """o, frown, grit, wavy: simple shapes shared by soft-faced characters.
    `extra` (a nose, say) is drawn over each."""
    mx, my = face.mouth_at
    face.put("mouth/o", f'<ellipse cx="{mx}" cy="{my+12}" rx="13" ry="16" fill="{MOUTH}" {stroke(5)[12:]}/>'
             f'<ellipse cx="{mx}" cy="{my+20}" rx="7" ry="5" fill="{TONGUE}"/>' + extra)
    face.put("mouth/frown", f'<path d="M{mx-20},{my+16} Q{mx},{my} {mx+20},{my+16}" {stroke(5.5)}/>' + extra)
    face.put("mouth/grit", f'<rect x="{mx-22}" y="{my}" width="44" height="20" rx="8" fill="{TEETH}" stroke="{INK}" stroke-width="5"/>'
             f'<path d="M{mx-20},{my+10} L{mx+20},{my+10} M{mx-7},{my+1} L{mx-7},{my+19} M{mx+7},{my+1} L{mx+7},{my+19}" {stroke(3)}/>' + extra)
    face.put("mouth/wavy", f'<path d="M{mx-26},{my+8} q6.5,-8 13,0 t13,0 t13,0 t13,0" {stroke(5)}/>' + extra)


def cat(root):
    size = (389, 460)
    face = Face(root, size, eyes=[(141, 184), (245, 184)], eye_r=(28, 33), skin="#ffefd2",
                mouth_at=(193, 226))
    face.eyes_all()
    face.put("pupils", face.pupils((18, 23)))
    mx, my = face.mouth_at
    nose = (f'<path d="M{mx-9},{my-16} Q{mx},{my-20} {mx+9},{my-16} Q{mx+8},{my-10} {mx},{my-6} '
            f'Q{mx-8},{my-10} {mx-9},{my-16} Z" fill="#ff8fa3" stroke="{INK}" stroke-width="3.5" stroke-linejoin="round"/>')
    whiskers = "".join(
        f'<path d="M{mx+sx*c[0]},{my+c[1]} L{mx+sx*c[2]},{my+c[3]}" {stroke(3)}/>'
        for sx in (-1, 1) for c in ((62, -12, 92, -18), (62, -2, 94, 0)))
    omega = f'<path d="M{mx-18},{my-4} Q{mx-9},{my+8} {mx},{my-4} Q{mx+9},{my+8} {mx+18},{my-4}" {stroke(4.5)}/>'
    top = nose + whiskers
    face.put("mouth/closed", omega + top)
    # "blep": the tip of the tongue sticking out
    face.put("mouth/cat", f'<path d="M{mx-8},{my} L{mx+8},{my} Q{mx+9},{my+14} {mx},{my+14} Q{mx-9},{my+14} {mx-8},{my} Z" '
             f'fill="{TONGUE}" stroke="{INK}" stroke-width="3.5" stroke-linejoin="round"/>'
             f'<path d="M{mx},{my+2} L{mx},{my+8}" {stroke(2, "#d6455f")}/>' + omega + top)
    face.put("mouth/small", open_mouth(mx, my - 2, 13, 14, fangs=True) + top)
    face.put("mouth/open", open_mouth(mx, my - 2, 18, 22, fangs=True) + top)
    face.put("mouth/wide", open_mouth(mx, my - 2, 24, 30, top_curve=6, fangs=True) + top)
    face.put("mouth/smile", open_mouth(mx, my - 2, 26, 26, top_curve=8, fangs=True) + top)
    basic_mouths(face, top)
    extras(face, head_top=40, head_left=30, head_right=362, cheeks=[(103, 228), (283, 228)], cheek_r=25)


def penguin(root):
    size = (424, 460)
    face = Face(root, size, eyes=[(160, 158), (262, 158)], eye_r=(28, 33), skin="#fffbf4",
                mouth_at=(211, 192))
    face.mouth_scale = 1.3
    face.eyes_all()
    face.put("pupils", face.pupils((18, 23)))
    bx, by = face.mouth_at
    upper_col, lower_col = "#ffb534", "#f08a1c"

    def beak(open_by, tongue=True, smile=False, frown=False):
        """Small rounded penguin beak; the lower half drops by `open_by`."""
        parts = []
        ly = by + 8 + open_by
        if open_by > 0:
            cav = f"M{bx-14},{by+4} Q{bx},{by+8} {bx+14},{by+4} L{bx+11},{ly} Q{bx},{ly+8} {bx-11},{ly} Z"
            parts.append(f'<path d="{cav}" fill="{MOUTH}" stroke="{INK}" stroke-width="4" stroke-linejoin="round"/>')
            if tongue:
                parts.append(f'<ellipse cx="{bx}" cy="{ly-1}" rx="7" ry="{min(5, 1.5 + open_by*0.3):.1f}" fill="{TONGUE}"/>')
        lower = (f"M{bx-12},{ly-3} Q{bx},{ly+(4 if frown else 0)} {bx+12},{ly-3} "
                 f"Q{bx+8},{ly+8} {bx},{ly+9} Q{bx-8},{ly+8} {bx-12},{ly-3} Z")
        parts.append(f'<path d="{lower}" fill="{lower_col}" stroke="{INK}" stroke-width="4" stroke-linejoin="round"/>')
        up = (f"M{bx-18},{by+2} C{bx-18},{by-12} {bx+18},{by-12} {bx+18},{by+2} "
              f"C{bx+16},{by+10} {bx+6},{by+14} {bx},{by+16} C{bx-6},{by+14} {bx-16},{by+10} {bx-18},{by+2} Z")
        parts.append(f'<path d="{up}" fill="{upper_col}" stroke="{INK}" stroke-width="4" stroke-linejoin="round"/>')
        parts.append(f'<path d="M{bx-9},{by-3} Q{bx-3},{by-7} {bx+5},{by-5}" {stroke(3, "#ffe2a6")}/>')
        if smile:
            parts.append(f'<path d="M{bx-28},{by+4} Q{bx-24},{by+12} {bx-16},{by+11}" {stroke(4)}/>'
                         f'<path d="M{bx+28},{by+4} Q{bx+24},{by+12} {bx+16},{by+11}" {stroke(4)}/>')
        return "\n".join(parts)

    face.put("mouth/closed", beak(0))
    face.put("mouth/small", beak(6))
    face.put("mouth/open", beak(12))
    face.put("mouth/wide", beak(19))
    face.put("mouth/o", beak(15, tongue=False))
    face.put("mouth/smile", beak(8, smile=True))
    face.put("mouth/cat", beak(0, smile=True))
    face.put("mouth/frown", beak(0, frown=True))
    face.put("mouth/grit", beak(3, tongue=False))
    face.put("mouth/wavy", beak(2, tongue=False))
    extras(face, head_top=34, head_left=62, head_right=372, cheeks=[(116, 192), (306, 192)], cheek_r=24)


def capybara(root):
    size = (354, 460)
    face = Face(root, size, eyes=[(126, 190), (224, 190)], eye_r=(24, 28), skin="#ffe9cc",
                mouth_at=(175, 240))
    face.eyes_all()
    face.put("pupils", face.pupils((16, 20)))
    mx, my = face.mouth_at
    nose = (f'<path d="M{mx-22},{my-24} Q{mx-22},{my-36} {mx},{my-36} Q{mx+22},{my-36} {mx+22},{my-24} '
            f'Q{mx+20},{my-12} {mx},{my-12} Q{mx-20},{my-12} {mx-22},{my-24} Z" fill="#7a4a2e" stroke="{INK}" stroke-width="4" stroke-linejoin="round"/>'
            f'<ellipse cx="{mx-8}" cy="{my-23}" rx="3.5" ry="4.5" fill="{INK}"/><ellipse cx="{mx+8}" cy="{my-23}" rx="3.5" ry="4.5" fill="{INK}"/>'
            f'<ellipse cx="{mx-10}" cy="{my-31}" rx="5" ry="2.2" fill="#b07a55"/>'
            f'<path d="M{mx},{my-12} L{mx},{my-4}" {stroke(4)}/>')
    face.put("mouth/closed", f'<path d="M{mx-16},{my-6} Q{mx-8},{my+4} {mx},{my-4} Q{mx+8},{my+4} {mx+16},{my-6}" {stroke(4.5)}/>' + nose)
    face.put("mouth/cat", f'<path d="M{mx-6},{my-2} L{mx+6},{my-2} L{mx+6},{my+9} L{mx-6},{my+9} Z" fill="{TEETH}" stroke="{INK}" stroke-width="3" stroke-linejoin="round"/>'
             f'<path d="M{mx-22},{my-8} Q{mx-11},{my+6} {mx},{my-4} Q{mx+11},{my+6} {mx+22},{my-8}" {stroke(4.5)}/>' + nose)
    face.put("mouth/small", open_mouth(mx, my - 2, 14, 18, buck=True) + nose)
    face.put("mouth/open", open_mouth(mx, my - 2, 19, 26, buck=True) + nose)
    face.put("mouth/wide", open_mouth(mx, my - 2, 25, 34, top_curve=6, buck=True) + nose)
    face.put("mouth/smile", open_mouth(mx, my - 2, 27, 28, top_curve=8, buck=True) + nose)
    basic_mouths(face, nose)
    extras(face, head_top=72, head_left=26, head_right=330, cheeks=[(81, 222), (270, 222)], cheek_r=24)
    face.put("extras/note", note(318, 14, 34))  # off the dark ear


if __name__ == "__main__":
    gecko(os.path.join("characters", "gecko"))
    parrot(os.path.join("characters", "parrot"))
    cat(os.path.join("characters", "cat"))
    penguin(os.path.join("characters", "penguin"))
    capybara(os.path.join("characters", "capybara"))
    print("ok")
