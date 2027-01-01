#!/usr/bin/env python3
"""Builds the Rinascimento variant from vDiplomacy's files.

    python3 -I tools/rinascimento/build.py SOURCE [OUT] [--graph ADJACENCY.svg]

SOURCE is a folder with vDiplomacy's Rinascimento files, as `fetch.sh`
downloads them: install.php, variant.php, drawMap.php,
adjudicatorPreGame.php, resources/map.png and resources/mapNames.png.
OUT is the variant folder to write (default: variants/rinascimento).

It writes:
- variant.json: territories, borders and the starting position from
  install.php and adjudicatorPreGame.php. France and Ferrara become one
  power, France-Ferrara; Pisa and Siena become Pisa-Siena; the three
  neutral armies belong to a neutral power.
- map.svg: a shape for every province, traced from map.png (each province
  there is a patch of one colour inside black lines), with map.png's lines,
  mountains and coats of arms and mapNames.png's names on top, and a marker
  on every supply center.
- render.json: the size of units and order lines.

With --graph, it also compares the borders with an adjacency graph drawn
over vDiplomacy's small map (lines between unit positions) and lists the
differences.

Rinascimento for webDiplomacy is (C) 2011 Emmanuele Ravaioli / Oliver Auth,
under the GNU Affero General Public License version 3 or later; so is
what this script makes from it.

Only the Python standard library is used.
"""

import argparse
import base64
import json
import math
import re
import struct
import sys
import zlib
from array import array
from collections import Counter, defaultdict, deque
from pathlib import Path

# ----- The recipe -------------------------------------------------------------------

# Our powers: key -> (name, the original countries merged into it; the first
# one gives the colour).
POWERS = {
    "FIR": ("Firenze", ["Firenze"]),
    "FRA": ("France-Ferrara", ["Ferrara", "French"]),
    "GEN": ("Genova", ["Genova"]),
    "MIL": ("Milano", ["Milano"]),
    "NAP": ("Napoli", ["Napoli"]),
    "PAP": ("Stato della Chiesa", ["Stato della Chiesa"]),
    "PIS": ("Pisa-Siena", ["Pisa", "Siena"]),
    "SAV": ("Savoia", ["Savoia"]),
    "TUR": ("Turkey", ["Turkish"]),
    "VEN": ("Venezia", ["Venezia"]),
}
# The armies nobody plays.
NEUTRAL_KEY, NEUTRAL_NAME, NEUTRAL_COUNTRY = "NEU", "Neutral", "Neutral units"
# Colours other than vDiplomacy's. Pisa's tan, lightened for its provinces,
# is almost the colour of vDiplomacy's neutral land, so Pisa-Siena gets a
# stronger orange.
# The neutral armies, and the provinces they hold, are white (not grey).
COLORS = {"PIS": (225, 120, 30), NEUTRAL_KEY: (255, 255, 255)}

# The army starting here can't move until it is dislodged.
IMMOBILE = ["Benevento"]
# Pantelleria and Malta include the water around them: more points (in
# map.png) whose patches belong to them.
EXTRA_SEEDS = {"Pantelleria": [(626, 1414)], "Malta": [(832, 1522)]}
# The winner must own these as well as enough centers.
VICTORY_REQUIRES = ["ROMA"]
VICTORY_CENTERS = 33

# install.php's name -> (key, the name players see if different, other names
# players may type). Keys avoid the order keywords and each other.
TERRITORIES = {
    "Geneve": ("GNV", "Genève", ["Geneve", "Geneva", "Ginevra"]),
    "Annecy": ("ANN", None, []),
    "Domodossola": ("DOM", None, []),
    "Sion": ("SIO", None, []),
    "Aosta": ("AOS", None, []),
    "Chambery": ("CHA", "Chambéry", ["Chambery"]),
    "Torino": ("TOR", None, ["Turin"]),
    "Briancon": ("BRC", "Briançon", ["Briancon"]),
    "Nizza": ("NIZ", None, ["Nice"]),
    "Ventimiglia": ("VTM", None, []),
    "Saluzzo": ("SAL", None, []),
    "Savona": ("SVN", None, []),
    "Asti": ("AST", None, []),
    "Alessandria": ("ALE", None, []),
    "Casale": ("CAS", None, []),
    "Vercelli": ("VCL", None, []),
    "Novara": ("NOV", None, []),
    "Como": ("COM", None, []),
    "Milano": ("MIL", None, ["Milan"]),
    "Pavia": ("PAV", None, []),
    "Bobbio": ("BOB", None, []),
    "Genova": ("GEN", None, ["Genoa"]),
    "La Spezia": ("SPE", None, ["Spezia"]),
    "Sarzana": ("SAR", None, []),
    "Piacenza": ("PIA", None, []),
    "Cremona": ("CRE", None, []),
    "Lodi": ("LOD", None, []),
    "Bergamo": ("BER", None, []),
    "Sondrio": ("SON", None, []),
    "Brescia": ("BRE", None, []),
    "Verona": ("VER", None, []),
    "Arco": ("ARC", None, []),
    "Trento": ("TRE", None, ["Trent"]),
    "Vicenza": ("VIC", None, []),
    "Treviso": ("TRV", None, []),
    "Udine": ("UDI", None, []),
    "Aquileia": ("AQU", None, []),
    "Trieste": ("TRI", None, []),
    "Pola": ("POL", None, ["Pula"]),
    "Fiume": ("FIU", None, ["Rijeka"]),
    "Zara": ("ZAR", None, ["Zadar"]),
    "Spalato": ("SPA", None, ["Split"]),
    "Ragusa": ("RAG", None, ["Dubrovnik"]),
    "Chioggia": ("CHG", None, []),
    "Venezia": ("VEN", None, ["Venice"]),
    "Padova": ("PAD", None, ["Padua"]),
    "Adria": ("ADR", None, []),
    "Comacchio": ("CMC", None, []),
    "Ferrara": ("FER", None, []),
    "Mantova": ("MAN", None, ["Mantua"]),
    "Parma": ("PAR", None, []),
    "Modena": ("MOD", None, []),
    "Bologna": ("BOL", None, []),
    "Ravenna": ("RAV", None, []),
    "Forli": ("FOR", "Forlì", ["Forli"]),
    "Castel del Rio": ("CdR", None, []),
    "Prato": ("PRA", None, []),
    "Lucca": ("LUC", None, []),
    "Pisa": ("PIS", None, []),
    "Livorno": ("LIV", None, ["Leghorn"]),
    "Firenze": ("FIR", None, ["Florence"]),
    "Arezzo": ("ARE", None, []),
    "Urbino": ("URB", None, []),
    "Rimini": ("RIM", None, []),
    "Fabriano": ("FAB", None, []),
    "Chiusi": ("CHU", None, []),
    "Siena": ("SIE", None, []),
    "Piombino": ("PIO", None, []),
    "Grosseto": ("GRO", None, []),
    "Viterbo": ("VIT", None, []),
    "Spoleto": ("SPO", None, []),
    "Perugia": ("PER", None, []),
    "L'Aquila": ("LAQ", None, ["Aquila"]),
    "Ancona": ("ANC", None, []),
    "Pescara": ("PES", None, []),
    "Sulmona": ("SUL", None, []),
    "ROMA": ("ROM", "Roma", ["Rome"]),
    "Ostia": ("OST", None, []),
    "Frosinone": ("FRO", None, []),
    "Napoli": ("NAP", None, ["Naples"]),
    "Amalfi": ("AMA", None, []),
    "Potenza": ("POT", None, []),
    "Benevento": ("BEN", None, []),
    "Foggia": ("FOG", None, []),
    "Bari": ("BAR", None, []),
    "Brindisi": ("BRI", None, []),
    "Taranto": ("TAR", None, []),
    "Catanzaro": ("CAT", None, []),
    "Reggio Calabria": ("REG", None, ["Reggio"]),
    "Messina": ("MES", None, []),
    "Catania": ("CTN", None, []),
    "Siracusa": ("SIR", None, ["Syracuse"]),
    "Agrigento": ("AGR", None, []),
    "Caltanissetta": ("CAL", None, []),
    "Palermo": ("PAL", None, []),
    "Pantelleria": ("PAN", None, []),
    "Malta": ("MAL", None, []),
    "Cagliari": ("CAG", None, []),
    "Oristano": ("ORI", None, []),
    "Sassari": ("SAS", None, []),
    "Ajaccio": ("AJA", None, []),
    "Aleria": ("ALR", None, []),
    "Bastia": ("BAS", None, []),
    "Elba": ("ELB", None, []),
    "Africa": ("AFR", None, []),
    "Laguna di Venezia": ("LdV", None, ["Venetian Lagoon"]),
    "Litorale Adriatico": ("LAd", None, []),
    "Central Adriatic Sea": ("CAd", None, []),
    "Dalmatian Sea": ("DAL", None, []),
    "Arcipelago di Spalato": ("AdS", None, []),
    "Terrazzo delle Tremiti": ("TdT", None, []),
    "Coast of Bari": ("CoB", None, []),
    "Channel of Otranto": ("OTR", None, ["Strait of Otranto"]),
    "Gulf of Taranto": ("GoT", None, []),
    "East Gateway": ("EGa", None, []),
    "Outer Ionian Sea": ("OIS", None, []),
    "Inner Ionian Sea": ("IIS", None, []),
    "Eastern Mediterranean Sea": ("EMS", None, []),
    "Channel of Sicilia": ("CoS", None, ["Channel of Sicily"]),
    "Fossa di Pantelleria": ("FdP", None, []),
    "Western Mediterranean Sea": ("WMS", None, []),
    "Bacino Avventura": ("BAv", None, []),
    "Strait of Messina": ("SoM", None, ["Stretto di Messina"]),
    "Terrazzo delle Lipari": ("TdL", None, []),
    "Coast of Amalfi": ("CoA", None, []),
    "Eastern Thyrrenean Sea": ("ETS", "Eastern Tyrrhenian Sea", ["Eastern Thyrrenean Sea"]),
    "Western Thyrrenean Sea": ("WTS", "Western Tyrrhenian Sea", ["Western Thyrrenean Sea"]),
    "Southern Sardinian Sea": ("SSS", None, []),
    "Northern Sardinian Sea": ("NSS", None, []),
    "Western Ligurian Sea": ("WLS", None, []),
    "Gulf of Genova": ("GoG", None, ["Gulf of Genoa"]),
    "Eastern Ligurian Sea": ("ELS", None, []),
    "Channel of Corsica": ("CoC", None, []),
    "Bacino del Giglio": ("BdG", None, []),
}

# Colours of the map picture.
# Land nobody controls. vDiplomacy draws it tan (226, 198, 158); white tells
# it apart from the powers' lightened colours.
LAND = (255, 255, 255)
SEA = (166, 222, 235)
UNIT_RADIUS = 11
STROKE_WIDTH = 2.2
# How far (pixels) province shapes reach under the black lines between them.
UNDER_LINES = 3
# How far simplified borders may stray from the pixel edges.
SIMPLIFY = 0.7
SC_RADIUS = 10


def fail(message):
    sys.exit(f"error: {message}")


# ----- PNG --------------------------------------------------------------------------


def read_png(path):
    """(width, height, colour type, pixel bytes, palette) of an 8-bit PNG."""
    data = Path(path).read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        fail(f"{path} is not a PNG")
    pos, idat, palette = 8, b"", None
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos : pos + 4])
        kind, body = data[pos + 4 : pos + 8], data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            w, h, depth, ctype, _, _, interlace = struct.unpack(">IIBBBBB", body)
        elif kind == b"PLTE":
            palette = [tuple(body[i : i + 3]) for i in range(0, len(body), 3)]
        elif kind == b"IDAT":
            idat += body
    if depth != 8 or interlace:
        fail(f"{path}: only 8-bit, non-interlaced PNGs are supported")
    bpp = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[ctype]
    raw = zlib.decompress(idat)
    stride = w * bpp
    out = bytearray(h * stride)
    prev = bytearray(stride)
    for y in range(h):
        f = raw[y * (stride + 1)]
        line = bytearray(raw[y * (stride + 1) + 1 : (y + 1) * (stride + 1)])
        if f == 1:
            for i in range(bpp, stride):
                line[i] = (line[i] + line[i - bpp]) & 255
        elif f == 2:
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 255
        elif f == 3:
            for i in range(stride):
                left = line[i - bpp] if i >= bpp else 0
                line[i] = (line[i] + (left + prev[i]) // 2) & 255
        elif f == 4:
            for i in range(stride):
                a = line[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        out[y * stride : (y + 1) * stride] = line
        prev = line
    if ctype != 3:
        fail(f"{path}: expected a palette PNG")
    return w, h, bytes(out), palette


def write_png(w, h, pixels, palette, alpha):
    """A palette PNG; `alpha` gives each palette entry's opacity."""

    def chunk(kind, body):
        c = struct.pack(">I", len(body)) + kind + body
        return c + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF)

    raw = b"".join(b"\x00" + pixels[y * w : (y + 1) * w] for y in range(h))
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 3, 0, 0, 0))
        + chunk(b"PLTE", b"".join(bytes(c) for c in palette))
        + chunk(b"tRNS", bytes(alpha))
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


# ----- vDiplomacy's files -----------------------------------------------------------

PHP_STRING = r"'((?:[^'\\]|\\.)*)'"


def php_unescape(s):
    return re.sub(r"\\+(.)", r"\1", s)


def read_source(src):
    install = (src / "install.php").read_text(encoding="utf-8", errors="replace")
    territories = []
    row = re.compile(
        rf"array\(\s*{PHP_STRING},\s*'(Land|Coast|Sea)',\s*'(Yes|No)',\s*(\d+),\s*(\d+),\s*(\d+),\s*(\d+),\s*{PHP_STRING}\s*\)"
    )
    for m in row.finditer(install):
        name, kind, supply, x, y, sx, sy, country = m.groups()
        territories.append(
            {
                "name": php_unescape(name),
                "type": kind,
                "supply": supply == "Yes",
                "pos": (int(x), int(y)),
                "small": (int(sx), int(sy)),
                "country": php_unescape(country),
            }
        )
    border = re.compile(rf"array\(\s*{PHP_STRING},\s*{PHP_STRING},\s*'(Yes|No)',\s*'(Yes|No)'\s*\)")
    borders = [
        (php_unescape(a), php_unescape(b), fleets == "Yes", armies == "Yes")
        for a, b, fleets, armies in border.findall(install)
    ]

    variant = (src / "variant.php").read_text(encoding="utf-8", errors="replace")
    m = re.search(r"\$countries\s*=\s*array\((.*?)\);", variant, re.S)
    countries = [php_unescape(c) for c in re.findall(PHP_STRING, m.group(1))]
    m = re.search(r"floor\(\$turn/2\)\s*\+\s*(\d+)", variant)
    start_year = int(m.group(1))
    m = re.search(r"supplyCenterTarget\s*=\s*(\d+)", variant)
    target = int(m.group(1))

    draw = (src / "drawMap.php").read_text(encoding="utf-8", errors="replace")
    m = re.search(r"\$nsc_info\s*=\s*array\((.*?)\);", draw, re.S)
    nsc = {
        int(t): int(c)
        for t, c in re.findall(r"(\d+)\s*=>\s*array\(\s*(\d+)\s*,\s*\d+\s*,\s*\d+\s*,\s*\d+\s*,\s*\d+\s*\)", m.group(1))
    }
    m = re.search(r"\$countryColors\s*=\s*array\((.*?)\);", draw, re.S)
    colors = {
        int(i): (int(r), int(g), int(b))
        for i, r, g, b in re.findall(r"(\d+)\s*=>\s*array\(\s*(\d+),\s*(\d+),\s*(\d+)\s*\)", m.group(1))
    }

    pregame = (src / "adjudicatorPreGame.php").read_text(encoding="utf-8", errors="replace")
    m = re.search(r"\$countryUnits\s*=\s*array\((.*?)\n\s*\);", pregame, re.S)
    units = {}
    for country, body in re.findall(rf"{PHP_STRING}\s*=>\s*array\((.*?)\)", m.group(1)):
        units[php_unescape(country)] = [
            (php_unescape(t), kind) for t, kind in re.findall(rf"{PHP_STRING}\s*=>\s*'(Army|Fleet)'", body)
        ]
    return {
        "territories": territories,
        "borders": borders,
        "countries": countries,
        "start_year": start_year,
        "target": target,
        "nsc": nsc,
        "colors": colors,
        "units": units,
    }


# ----- variant.json -----------------------------------------------------------------

COAST = re.compile(r"^(.*) \((East|West) Coast\)$")


def hex_color(rgb):
    return "#%02x%02x%02x" % rgb


def build_variant(source, notes):
    rows = source["territories"]
    countries = source["countries"]  # country ids start at 1
    country_id = {c: i + 1 for i, c in enumerate(countries)}
    country_id[NEUTRAL_COUNTRY] = len(countries) + 1
    power_of = {c: key for key, (_, cs) in POWERS.items() for c in cs}
    for c in countries:
        if c not in power_of:
            fail(f"country {c} of variant.php has no power in POWERS")

    # Territory keys.
    key_of = {}
    for r in rows:
        m = COAST.match(r["name"])
        if m:
            continue
        if r["name"] not in TERRITORIES:
            fail(f"install.php's {r['name']} is not in TERRITORIES")
        key_of[r["name"]] = TERRITORIES[r["name"]][0]
    for r in rows:
        m = COAST.match(r["name"])
        if m:
            key_of[r["name"]] = f"{key_of[m.group(1)]}/{m.group(2)[0].lower()}c"
    if len(set(key_of.values())) != len(key_of):
        fail("two territories have the same key")
    unused = set(TERRITORIES) - set(key_of)
    if unused:
        fail(f"TERRITORIES has names install.php doesn't: {sorted(unused)}")

    # Borders, from both sides.
    edges = {}
    for a, b, fleets, armies in source["borders"]:
        if not (fleets or armies):
            continue
        ka, kb = key_of[a], key_of[b]
        kind = "both" if fleets and armies else "fleet" if fleets else "army"
        for x, y in ((ka, kb), (kb, ka)):
            old = edges.get((x, y))
            if old and old != kind:
                fail(f"install.php lists {a} - {b} as {old} and as {kind}")
            edges[(x, y)] = kind
    one_way = sum(
        1 for a, b, f, ar in source["borders"] if (f or ar) and not any(x == b and y == a for x, y, _, _ in source["borders"])
    )
    if one_way:
        notes.append(f"{one_way} border(s) were listed in one direction only in install.php; both are used")

    # Influence: neutral centers drawn in a country's colour.
    influence = {}
    for terr_id, cid in source["nsc"].items():
        r = rows[terr_id - 1]
        country = countries[cid - 1]
        if r["country"] != "Neutral":
            notes.append(
                f"drawMap.php colours {r['name']} as a neutral center of {country}, but it starts as "
                f"{r['country']}'s, so it is never shown that way (left out)"
            )
            continue
        influence[key_of[r["name"]]] = power_of[country]

    territories = {}
    homes = defaultdict(list)
    for r in rows:
        key = key_of[r["name"]]
        m = COAST.match(r["name"])
        t = {"type": r["type"].lower()}
        if m:
            parent = key_of[m.group(1)]
            t["supply_center"] = rows[[x["name"] for x in rows].index(m.group(1))]["supply"]
            t["parent"] = parent
        else:
            _, name, aliases = TERRITORIES[r["name"]]
            t["supply_center"] = r["supply"]
            owner = power_of.get(r["country"])
            if owner and r["type"] != "Sea":
                t["owner"] = owner
                if r["supply"]:
                    homes[owner].append(key)
            else:
                t["owner"] = None
            names = [name or r["name"]] + aliases
            t["name"] = names[0]
            if len(names) > 1:
                t["aliases"] = names[1:]
            if r["name"] in IMMOBILE:
                t["immobile"] = True
            if key in influence:
                t["influence"] = influence[key]
        t["adjacent"] = {b: kind for (a, b), kind in sorted(edges.items()) if a == key}
        t["_pos"] = {"x": r["pos"][0], "y": r["pos"][1]}
        territories[key] = t
    # Split-coast provinces are coasts, with their fleet borders on the coasts.
    for key, t in territories.items():
        if "/" in key:
            territories[key.split("/")[0]]["type"] = "coast"

    colors = source["colors"]
    powers = {}
    for key, (name, members) in POWERS.items():
        units = []
        for c in members:
            for terr, kind in source["units"].get(c, []):
                units.append(f"{kind[0]} {key_of[terr]}")
        powers[key] = {
            "name": name,
            "color": hex_color(COLORS.get(key, colors[country_id[members[0]]])),
            "home_supply_centers": sorted(homes[key]),
            "starting_units": sorted(units),
        }
    powers[NEUTRAL_KEY] = {
        "name": NEUTRAL_NAME,
        "color": hex_color(COLORS.get(NEUTRAL_KEY, colors[country_id[NEUTRAL_COUNTRY]])),
        "neutral": True,
        "home_supply_centers": [],
        "starting_units": sorted(f"{kind[0]} {key_of[t]}" for t, kind in source["units"][NEUTRAL_COUNTRY]),
    }

    if source["target"] != VICTORY_CENTERS:
        notes.append(f"variant.php wants {source['target']} centers to win, the recipe {VICTORY_CENTERS}")
    variant = {
        "variant_name": "Rinascimento",
        "victory_centers": VICTORY_CENTERS,
        "victory_requires": [key_of[t] for t in VICTORY_REQUIRES],
        "start_year": source["start_year"],
        "build_anywhere": True,
        "powers": dict(sorted(powers.items())),
        "territories": dict(sorted(territories.items(), key=lambda kv: kv[0].lower())),
    }
    return variant, key_of


# ----- Province shapes --------------------------------------------------------------

BLACK = (0, 0, 0)


def find_regions(w, h, px, palette, seeds):
    """Floods each seed's patch of colour; returns the label of every pixel
    (0: none) and each label's number of pixels."""
    black = {i for i, c in enumerate(palette) if c == BLACK}
    lab = array("H", bytes(2 * w * h))
    size = Counter()
    problems = []
    for label, key, points in seeds:
        for x, y in points:
            i = y * w + x
            if px[i] in black:
                problems.append(f"{key}: its point {x},{y} is on a black line")
                continue
            if lab[i] == label:
                continue
            if lab[i]:
                problems.append(f"{key}: its point {x},{y} is in the patch of another territory")
                continue
            color = px[i]
            lab[i] = label
            stack = [i]
            while stack:
                j = stack.pop()
                size[label] += 1
                jx = j % w
                for k in (j - 1 if jx else -1, j + 1 if jx < w - 1 else -1, j - w, j + w):
                    if 0 <= k < w * h and px[k] == color:
                        if not lab[k]:
                            lab[k] = label
                            stack.append(k)
                        elif lab[k] != label:
                            problems.append(f"{key}: its patch runs into another territory's")
    return lab, size, problems


def same_color_patch(w, h, px, start):
    """The pixels connected to `start` that have its colour."""
    color = px[start]
    seen = {start}
    stack = [start]
    while stack:
        j = stack.pop()
        jx = j % w
        for k in (j - 1 if jx else -1, j + 1 if jx < w - 1 else -1, j - w, j + w):
            if 0 <= k < w * h and k not in seen and px[k] == color:
                seen.add(k)
                stack.append(k)
    return seen


def leftover_patches(w, h, px, palette, lab, keys):
    """Patches of colour (not black) that belong to no territory, with the
    territories within a few pixels of them."""
    black = {i for i, c in enumerate(palette) if c == BLACK}
    seen = bytearray(w * h)
    patches = []
    for start in range(w * h):
        if lab[start] or seen[start] or px[start] in black:
            continue
        color = px[start]
        seen[start] = 1
        stack, pixels = [start], []
        while stack:
            j = stack.pop()
            pixels.append(j)
            jx = j % w
            for k in (j - 1 if jx else -1, j + 1 if jx < w - 1 else -1, j - w, j + w):
                if 0 <= k < w * h and not seen[k] and not lab[k] and px[k] == color:
                    seen[k] = 1
                    stack.append(k)
        near = Counter()
        for j in pixels:
            jx, jy = j % w, j // w
            for dy in (-3, 0, 3):
                for dx in (-3, 0, 3):
                    x, y = jx + dx, jy + dy
                    if 0 <= x < w and 0 <= y < h and lab[y * w + x]:
                        near[keys[lab[y * w + x]]] += 1
        patches.append((pixels, color, near))
    return patches


def grow_under_lines(w, h, px, palette, lab, reach):
    """Lets the territories spread into the black pixels next to them, so
    that neighbouring shapes meet under the lines."""
    black = {i for i, c in enumerate(palette) if c == BLACK}
    grown = array("H", lab)
    frontier = [i for i in range(w * h) if lab[i]]
    for _ in range(reach):
        nxt = []
        for j in frontier:
            jx = j % w
            for k in (j - 1 if jx else -1, j + 1 if jx < w - 1 else -1, j - w, j + w):
                if 0 <= k < w * h and not grown[k] and px[k] in black:
                    grown[k] = grown[j]
                    nxt.append(k)
        frontier = nxt
    return grown


def trace_shapes(w, h, lab, simplify):
    """The outline of each label as rings of points (pixel corners).

    Borders are cut into chains between the points where three or more
    labels meet; each chain is simplified once, so neighbours share exactly
    the same border and no gaps open between them. Borders with unlabelled
    pixels are kept exact."""

    def label(x, y):
        return lab[y * w + x] if 0 <= x < w and 0 <= y < h else 0

    # Unit edges between pixels of different labels: ("h", x, y) runs from
    # (x, y) to (x+1, y), ("v", x, y) from (x, y) to (x, y+1).
    edges = set()
    zero = [0] * w
    for y in range(h + 1):
        above = lab[(y - 1) * w : y * w] if y else zero
        row = lab[y * w : (y + 1) * w] if y < h else zero
        edges.update(("h", x, y) for x, (a, b) in enumerate(zip(above, row)) if a != b)
        if y < h:
            line = [0, *row, 0]
            edges.update(("v", x, y) for x, (a, b) in enumerate(zip(line, line[1:])) if a != b)

    def edges_at(x, y):
        out = [("h", x - 1, y), ("h", x, y), ("v", x, y - 1), ("v", x, y)]
        return [e for e in out if e in edges]

    def ends(e):
        kind, x, y = e
        return ((x, y), (x + 1, y)) if kind == "h" else ((x, y), (x, y + 1))

    def sides(e):
        kind, x, y = e
        return (label(x, y - 1), label(x, y)) if kind == "h" else (label(x - 1, y), label(x, y))

    # Every boundary vertex and how many edges meet there.
    degree = Counter()
    for e in edges:
        for v in ends(e):
            degree[v] += 1

    junctions = {v for v, d in degree.items() if d != 2}
    used = set()
    chains = []  # (points, (label a, label b))

    def walk(start, first):
        points = [start]
        e, v = first, start
        while True:
            used.add(e)
            p, q = ends(e)
            v = q if p == v else p
            points.append(v)
            if v in junctions or v == start:
                return points
            nxt = [f for f in edges_at(*v) if f not in used]
            if not nxt:
                return points
            e = nxt[0]

    for v in sorted(junctions):
        for e in edges_at(*v):
            if e not in used:
                chains.append((walk(v, e), tuple(sorted(sides(e)))))
    for v in sorted(degree):
        for e in edges_at(*v):
            if e not in used:
                junctions.add(v)
                chains.append((walk(v, e), tuple(sorted(sides(e)))))

    simple = []
    for points, pair in chains:
        pts = corners(points)
        if 0 not in pair:
            pts = douglas_peucker(pts, simplify)
        simple.append((pts, pair))

    # Each label's rings: chains joined end to end.
    by_label = defaultdict(list)
    for i, (pts, pair) in enumerate(simple):
        for l in set(pair):
            if l:
                by_label[l].append(i)
    rings = {}
    for l, ids in by_label.items():
        at = defaultdict(list)
        for i in ids:
            pts = simple[i][0]
            at[pts[0]].append(i)
            at[pts[-1]].append(i)
        left = set(ids)
        out = []
        while left:
            i = min(left)
            left.discard(i)
            ring = list(simple[i][0])
            while ring[-1] != ring[0]:
                nxt = next((j for j in at[ring[-1]] if j in left), None)
                if nxt is None:
                    fail(f"the outline of shape {l} doesn't close")
                left.discard(nxt)
                pts = simple[nxt][0]
                ring.extend(pts[1:] if pts[0] == ring[-1] else list(reversed(pts))[1:])
            out.append(ring[:-1])
        rings[l] = out
    return rings


def corners(points):
    """Drops points in the middle of straight runs."""
    out = [points[0]]
    for i in range(1, len(points) - 1):
        (ax, ay), (bx, by), (cx, cy) = out[-1], points[i], points[i + 1]
        if (bx - ax) * (cy - by) != (by - ay) * (cx - bx):
            out.append(points[i])
    out.append(points[-1])
    return out


def douglas_peucker(points, eps):
    if len(points) < 3:
        return points
    if points[0] == points[-1]:
        # A closed chain: split it at its farthest point.
        far = max(range(len(points)), key=lambda i: (points[i][0] - points[0][0]) ** 2 + (points[i][1] - points[0][1]) ** 2)
        a = douglas_peucker(points[: far + 1], eps)
        b = douglas_peucker(points[far:], eps)
        return a + b[1:]
    keep = [False] * len(points)
    keep[0] = keep[-1] = True
    stack = [(0, len(points) - 1)]
    while stack:
        i, j = stack.pop()
        (ax, ay), (bx, by) = points[i], points[j]
        dx, dy = bx - ax, by - ay
        length = math.hypot(dx, dy) or 1.0
        best, at = -1.0, None
        for k in range(i + 1, j):
            px, py = points[k]
            d = abs(dy * (px - ax) - dx * (py - ay)) / length
            if d > best:
                best, at = d, k
        if at is not None and best > eps:
            keep[at] = True
            stack.append((i, at))
            stack.append((at, j))
    return [p for p, k in zip(points, keep) if k]


def path_data(rings):
    parts = []
    for ring in rings:
        x0, y0 = ring[0]
        d = [f"M{x0} {y0}l"]
        px, py = x0, y0
        steps = []
        for x, y in ring[1:]:
            steps.append(f"{x - px} {y - py}")
            px, py = x, y
        d.append(" ".join(steps))
        parts.append("".join(d) + "z")
    return "".join(parts).replace(" -", "-")


# ----- Supply-center markers --------------------------------------------------------


def find_icons(w, h, px, palette):
    """The centres of the city icons in mapNames.png: small, dense, squarish
    clumps of dark pixels (letters are thinner)."""
    dark = {i for i, c in enumerate(palette) if sum(c) < 400}
    seen = bytearray(w * h)
    icons = []
    for start in range(w * h):
        if seen[start] or px[start] not in dark:
            continue
        seen[start] = 1
        stack, pixels = [start], []
        while stack:
            j = stack.pop()
            pixels.append(j)
            jx = j % w
            for dy in (-w, 0, w):
                for dx in (-1, 0, 1):
                    if (dx == -1 and not jx) or (dx == 1 and jx == w - 1):
                        continue
                    k = j + dy + dx
                    if 0 <= k < w * h and not seen[k] and px[k] in dark:
                        seen[k] = 1
                        stack.append(k)
        xs = [j % w for j in pixels]
        ys = [j // w for j in pixels]
        bw, bh = max(xs) - min(xs) + 1, max(ys) - min(ys) + 1
        if 9 <= bw <= 24 and 9 <= bh <= 24 and abs(bw - bh) <= 6 and len(pixels) >= 0.3 * bw * bh:
            icons.append(((min(xs) + max(xs) + 1) / 2, (min(ys) + max(ys) + 1) / 2, bw, bh))
    return icons


# ----- The adjacency graph to compare with ----------------------------------------


def read_graph(path):
    """Lines drawn over vDiplomacy's small map (an Inkscape drawing with the
    map as an image), in the small map's pixels: (points, closed, colour)
    for each line or outline."""
    text = Path(path).read_text(encoding="utf-8")
    # The small map's position and scale, and the layers' translations.
    img = re.search(r"<image\b[^>]*>", text, re.S).group(0)

    def attr(tag, name):
        m = re.search(rf'\s{name}="([-\d.e]+)"', tag)
        return float(m.group(1)) if m else 0.0

    ix, iy, iw = attr(img, "x"), attr(img, "y"), attr(img, "width")
    scale = iw / 692.0
    layers = re.findall(r'<g\b[^>]*?transform="translate\(([-\d.e]+),([-\d.e]+)\)"[^>]*>(.*?)</g>', text, re.S)
    image_shift = next(((float(a), float(b)) for a, b, body in layers if "<image" in body), (0.0, 0.0))
    origin = (ix + image_shift[0], iy + image_shift[1])

    lines = []
    for a, b, body in layers:
        if "<image" in body:
            continue
        shift = (float(a), float(b))
        for tag in re.findall(r"<path\b[^>]*>", body, re.S):
            d = re.search(r'\sd="([^"]+)"', tag)
            stroke = re.search(r"stroke:(#[0-9a-fA-F]{6})", tag)
            if not d:
                continue
            for ring, closed in parse_path(d.group(1)):
                pts = [((x + shift[0] - origin[0]) / scale, (y + shift[1] - origin[1]) / scale) for x, y in ring]
                lines.append((pts, closed, stroke.group(1).lower() if stroke else "?"))
    return lines


def parse_path(d):
    """The subpaths of SVG path data as (points, closed); lines only, curves
    by their end points."""
    tokens = re.findall(r"[MmLlHhVvZzCcSsQqTtAa]|-?\d*\.?\d+(?:e-?\d+)?", d)
    rings, ring = [], []
    cur = (0.0, 0.0)
    start = cur
    cmd = None
    i = 0
    counts = {"M": 2, "L": 2, "H": 1, "V": 1, "C": 6, "S": 4, "Q": 4, "T": 2, "A": 7, "Z": 0}
    while i < len(tokens):
        t = tokens[i]
        if t.isalpha():
            cmd = t
            i += 1
            if cmd in "Zz":
                if ring:
                    rings.append((ring, True))
                    ring = []
                cur = start
                continue
        elif cmd is None:
            break
        n = counts[cmd.upper()]
        nums = [float(x) for x in tokens[i : i + n]]
        i += n
        if len(nums) < n:
            break
        rel = cmd.islower()
        if cmd.upper() == "H":
            cur = (cur[0] + nums[0] if rel else nums[0], cur[1])
        elif cmd.upper() == "V":
            cur = (cur[0], cur[1] + nums[0] if rel else nums[0])
        else:
            x, y = nums[-2], nums[-1]
            cur = (cur[0] + x, cur[1] + y) if rel else (x, y)
        if cmd.upper() == "M":
            if ring:
                rings.append((ring, False))
            ring = [cur]
            start = cur
            cmd = "l" if rel else "L"
        else:
            ring.append(cur)
    if ring:
        rings.append((ring, False))
    return rings


def compare_graph(path, variant, province_at):
    """Compares the borders with an adjacency graph: lines drawn over
    vDiplomacy's small map between points in the provinces, each segment a
    border. `province_at(x, y)` tells which province a point of the large
    map (twice the size) is in."""
    province = lambda k: k.split("/")[0]

    def find(p):
        x, y = round(p[0] * 2), round(p[1] * 2)
        for r in range(0, 9):
            for dx in range(-r, r + 1):
                for dy in range(-r, r + 1):
                    if max(abs(dx), abs(dy)) == r:
                        k = province_at(x + dx, y + dy)
                        if k:
                            return k
        return None

    drawn = {}
    far = []
    nodes = {}
    lines = read_graph(path)
    for pts, closed, color in lines:
        corners = []
        for p in pts:
            k = find(p)
            if not k:
                far.append(p)
                continue
            nodes.setdefault(k, set()).add((round(p[0]), round(p[1])))
            if not corners or corners[-1] != k:
                corners.append(k)
        pairs = list(zip(corners, corners[1:]))
        if closed and len(corners) > 2:
            pairs.append((corners[-1], corners[0]))
        for a, b in pairs:
            if a != b:
                drawn[tuple(sorted((a, b)))] = color

    listed = {}
    for k, t in variant["territories"].items():
        for other, kind in t["adjacent"].items():
            a, b = province(k), province(other)
            pair = tuple(sorted((a, b)))
            # A split-coast province can border a sea from one coast and a
            # province by land: call that "both".
            old = listed.get(pair)
            listed[pair] = kind if old in (None, kind) else "both"
    name = lambda k: variant["territories"][k]["name"]
    report = [
        f"adjacency graph {path.name}: {len(lines)} lines, {len(drawn)} borders; vDiplomacy has {len(listed)} borders",
    ]
    if far:
        report.append(f"  {len(far)} line corner(s) are outside every province")
    unseen = [k for k in variant["territories"] if "/" not in k and k not in nodes]
    if unseen:
        report.append("  provinces with no point: " + ", ".join(name(k) for k in unseen))
    for k, ps in sorted(nodes.items()):
        spots = {(round(x / 4), round(y / 4)) for x, y in ps}
        if len(spots) > 1:
            report.append(f"  {name(k)} has {len(spots)} points: " + ", ".join(f"{x},{y}" for x, y in sorted(ps)))
    # What each colour stands for: the kind of border most lines of that
    # colour are in vDiplomacy.
    kinds = defaultdict(Counter)
    for pair, color in drawn.items():
        if pair in listed:
            kinds[color][listed[pair]] += 1
    meaning = {c: k.most_common(1)[0][0] for c, k in kinds.items()}
    for c, k in sorted(kinds.items()):
        report.append(f"  lines in {c}: " + ", ".join(f"{n} {kind}" for kind, n in k.most_common()))
    for a, b in sorted(set(listed) - set(drawn)):
        report.append(f"  only in vDiplomacy: {name(a)} - {name(b)} ({listed[(a, b)]})")
    for a, b in sorted(set(drawn) - set(listed)):
        report.append(f"  only in the graph:  {name(a)} - {name(b)} ({drawn[(a, b)]})")
    for pair in sorted(set(drawn) & set(listed)):
        color = drawn[pair]
        if meaning.get(color) != listed[pair]:
            a, b = pair
            report.append(f"  {name(a)} - {name(b)}: {listed[pair]} in vDiplomacy, drawn in {color}")
    return report


# ----- Putting it together ----------------------------------------------------------


def main():
    here = Path(__file__).resolve().parent
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("source", type=Path)
    ap.add_argument("out", type=Path, nargs="?", default=here.parent.parent / "variants" / "rinascimento")
    ap.add_argument("--graph", type=Path, help="an adjacency graph (SVG) to compare the borders with")
    args = ap.parse_args()

    notes = []
    source = read_source(args.source)
    variant, key_of = build_variant(source, notes)
    rows = source["territories"]
    territories = variant["territories"]
    provinces = [k for k in territories if "/" not in k]
    label_of = {k: i + 1 for i, k in enumerate(provinces)}
    key_by_label = {i: k for k, i in label_of.items()}

    # Province shapes.
    w, h, px, palette = read_png(args.source / "resources" / "map.png")
    extra = {key_of[name]: points for name, points in EXTRA_SEEDS.items()}
    seeds = [
        (label_of[k], k, [(territories[k]["_pos"]["x"], territories[k]["_pos"]["y"])] + extra.get(k, []))
        for k in provinces
    ]
    lab, size, problems = find_regions(w, h, px, palette, seeds)
    if problems:
        fail("map.png:\n  " + "\n  ".join(problems))

    # Patches nobody claimed: islands drawn for looks, or parts of a
    # territory (Pantelleria's island lies inside its patch of water).
    sea = {label_of[k] for k in provinces if territories[k]["type"] == "sea"}
    fills = {px[y * w + x] for _, _, points in seeds for x, y in points}
    islands = []
    for pixels, color, near in leftover_patches(w, h, px, palette, lab, key_by_label):
        owners = set(near)
        lands = [o for o in owners if label_of[o] not in sea]
        if len(owners) == 1 and lands and (len(pixels) <= 50 or color in fills):
            # A speck, or an islet in the colours of the provinces (Malta's
            # second island), inside a land territory: part of it. (Other
            # patches, such as the coat of arms in Africa, stay on top.)
            for j in pixels:
                lab[j] = label_of[lands[0]]
        elif owners and len(lands) < len(owners) and palette[color] != SEA:
            # Land by the sea that no territory claims: drawn for looks.
            islands.append(pixels)
        elif len(owners) > 1 and len(pixels) > 20:
            # Between territories but in none: a gap in the line art?
            names = ", ".join(sorted(territories[o]["name"] for o in owners))
            x, y = pixels[0] % w, pixels[0] // w
            notes.append(f"a patch of {len(pixels)} pixels at {x},{y} by {names} belongs to no territory")
    grown = grow_under_lines(w, h, px, palette, lab, UNDER_LINES)
    rings = trace_shapes(w, h, grown, SIMPLIFY)

    # Line art: the territories' own pixels see through to the shapes;
    # islands that are only drawn for looks get the colour of land.
    pal = list(palette)
    land_index = len(pal)
    pal.append(LAND)
    clear = len(pal)
    pal.append((0, 0, 0))
    art = bytearray(px)
    for i in range(w * h):
        if lab[i]:
            art[i] = clear
    # The water that is part of Pantelleria and Malta stays water.
    for points in extra.values():
        for x, y in points:
            for j in same_color_patch(w, h, px, y * w + x):
                art[j] = px[j]
    for pixels in islands:
        for j in pixels:
            art[j] = land_index
    alpha = [255] * len(pal)
    alpha[clear] = 0
    art_png = write_png(w, h, bytes(art), pal, alpha)

    # Names: white is see-through, the rest is black that is as opaque as
    # it is dark.
    nw, nh, npx, npal = read_png(args.source / "resources" / "mapNames.png")
    if (nw, nh) != (w, h):
        fail("mapNames.png and map.png differ in size")
    names_alpha = [255 - round(sum(c) / 3) for c in npal]
    names_alpha = [0 if a < 3 else a for a in names_alpha]
    names_png = write_png(w, h, npx, [(0, 0, 0)] * len(npal), names_alpha)

    # Supply-center markers on the city icons.
    centers = {}
    elsewhere = []
    for x, y, bw, bh in find_icons(w, h, npx, npal):
        l = grown[int(y) * w + int(x)]
        key = key_by_label.get(l)
        if key and territories[key]["supply_center"] and key not in centers:
            centers[key] = (x, y)
        else:
            elsewhere.append((x, y))
    # Icons drawn just outside their center (Venezia's is in the lagoon):
    # the nearest center without one, if it is close.
    for x, y in elsewhere:
        free = [k for k in provinces if territories[k]["supply_center"] and k not in centers]
        if not free:
            break
        pos = lambda k: (territories[k]["_pos"]["x"], territories[k]["_pos"]["y"])
        k = min(free, key=lambda k: math.dist(pos(k), (x, y)))
        if math.dist(pos(k), (x, y)) < 60:
            centers[k] = (x, y)
    missing = [k for k in provinces if territories[k]["supply_center"] and k not in centers]
    for k in missing:
        # No icon found: put the marker by the unit.
        pos = territories[k]["_pos"]
        centers[k] = (pos["x"] + 14, pos["y"] - 14)
        notes.append(f"{territories[k]['name']}: no city icon found, the marker is put next to the unit")

    # The picture.
    out = []
    out.append(
        f'<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" '
        f'viewBox="0 0 {w} {h}" width="{w}" height="{h}">'
    )
    out.append("<title>Rinascimento</title>")
    out.append(
        "<!-- Rinascimento, a Diplomacy variant by Emmanuele Ravaioli and Francesco Malossini, adapted for "
        "webDiplomacy by Emmanuele Ravaioli and Oliver Auth (C) 2011, GNU Affero General Public License v3 or later. "
        "Made from vDiplomacy's map by tools/rinascimento/build.py. -->"
    )
    out.append(f'<rect width="{w}" height="{h}" fill="#000"/>')
    out.append('<g id="provinces" fill-rule="evenodd">')
    for k in provinces:
        fill = SEA if territories[k]["type"] == "sea" else LAND
        out.append(f'<path id="{k}" fill="{hex_color(fill)}" d="{path_data(rings[label_of[k]])}"/>')
    out.append("</g>")
    b64 = base64.b64encode(art_png).decode()
    out.append(f'<image id="lines" width="{w}" height="{h}" xlink:href="data:image/png;base64,{b64}"/>')
    out.append('<g id="centers" stroke="#000" stroke-width="1.5">')
    for k in provinces:
        if k in centers:
            x, y = centers[k]
            out.append(f'<circle id="sc" data-sc="{k}" cx="{x:g}" cy="{y:g}" r="{SC_RADIUS}" fill="#fff"/>')
    out.append("</g>")
    b64 = base64.b64encode(names_png).decode()
    out.append(f'<image id="names" width="{w}" height="{h}" xlink:href="data:image/png;base64,{b64}"/>')
    out.append("</svg>")

    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "variant.json").write_text(json.dumps(variant, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    (args.out / "map.svg").write_text("\n".join(out) + "\n", encoding="utf-8")
    (args.out / "render.json").write_text(
        json.dumps({"unit_radius": UNIT_RADIUS, "stroke_width": STROKE_WIDTH}, indent=2) + "\n", encoding="utf-8"
    )

    if args.graph:
        def province_at(x, y):
            return key_by_label.get(grown[y * w + x]) if 0 <= x < w and 0 <= y < h else None

        notes.extend(compare_graph(args.graph, variant, province_at))
    centers_total = sum(1 for k in provinces if territories[k]["supply_center"])
    print(
        f"wrote {args.out}: {len(provinces)} provinces ({len(sea)} seas), {centers_total} supply centers, "
        f"{len(variant['powers']) - 1} powers and the neutral armies"
    )
    for n in notes:
        print(n)


if __name__ == "__main__":
    main()
