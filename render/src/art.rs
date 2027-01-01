//! Preparing a variant's map picture (an SVG) to be drawn on.
//!
//! The picture is kept as it is, apart from three changes:
//! - each province's shape gets `data-territory="KEY"`, so the website knows
//!   what was clicked (and provinces can be coloured later);
//! - each supply-center marker gets `data-sc="KEY"`, so it can be coloured
//!   by its owner;
//! - pictures of units are removed (elements with id `A` or `F`, as in maps
//!   that show the starting position), since units are drawn from the game.
//!
//! Finding shapes: an element whose id is a territory key (in any case). If
//! it is a label (`<text>`), the shape is the `<g>` around it, as long as that
//! group holds no other territory's id. Coasts (`SPA/nc`) need no shape.
//!
//! Finding supply centers: elements with id `sc` (in any case). A marker
//! that names its province (`data-sc="KEY"`) or is inside a province's group
//! belongs to that province; any other marker belongs to the province whose
//! shape contains its centre.

use std::collections::{BTreeMap, HashMap};

use dorkplomacy_engine::Map;
use dorkplomacy_engine::variant::TerritoryType;
use roxmltree::{Document, Node, NodeId, ParsingOptions};

use crate::Point;

/// What was found in a map picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArtReport {
    /// Territory keys that have a shape.
    pub shapes: Vec<String>,
    /// Territory keys of the supply-center markers found.
    pub centers: Vec<String>,
    /// Supply-center markers that are not in any province.
    pub unmatched_centers: usize,
    /// Unit pictures removed.
    pub removed_units: usize,
    /// Why the picture couldn't be read (it is then used unchanged).
    pub error: Option<String>,
}

type Pt = (f64, f64);

/// An outline, and whether it is an open path (not closed by "z").
type Outline = (Vec<Pt>, bool);

fn parse(svg: &str) -> Result<Document<'_>, String> {
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    Document::parse_with_options(svg, options).map_err(|e| e.to_string())
}

/// What the picture says about each province.
struct Analysis {
    /// Elements that are (pieces of) a province's shape.
    territory: HashMap<NodeId, String>,
    /// Each province's outlines (pieces joined up) and whether it is a sea.
    shapes: Vec<(String, Vec<Outline>, bool)>,
    /// Supply-center markers: the element, its province and where it is.
    centers: Vec<(NodeId, String, Option<Pt>)>,
    unmatched_centers: usize,
    /// Roughly where each province's label is: (top left, bottom right).
    labels: HashMap<String, (Pt, Pt)>,
}

fn is_marker(n: &Node) -> bool {
    n.attribute("id").is_some_and(|id| id.eq_ignore_ascii_case("sc"))
}

fn is_label(n: &Node) -> bool {
    matches!(n.tag_name().name(), "text" | "tspan")
}

fn analyse(map: &Map, doc: &Document) -> Analysis {
    let defs = &map.definition().territories;
    let keys: HashMap<String, &str> = defs
        .iter()
        .filter(|(_, t)| t.parent.is_none())
        .map(|(k, _)| (k.to_lowercase(), k.as_str()))
        .collect();
    let key_of = |n: &Node| n.attribute("id").and_then(|id| keys.get(&id.to_lowercase()).copied());

    // Province shapes, and the labels that name them.
    let mut territory: HashMap<NodeId, String> = HashMap::new();
    let mut labels = HashMap::new();
    for n in doc.descendants().filter(Node::is_element) {
        let Some(key) = key_of(&n) else { continue };
        let target = if is_label(&n) {
            if let Some(b) = label_box(n) {
                labels.insert(key.to_string(), b);
            }
            let group = n.ancestors().skip(1).find(|a| a.is_element() && !is_label(a));
            match group {
                Some(g)
                    if g.tag_name().name() == "g"
                        && g.descendants()
                            .filter(|d| d.is_element() && key_of(d).is_some())
                            .count()
                            == 1 =>
                {
                    g
                }
                _ => continue,
            }
        } else {
            n
        };
        territory.entry(target.id()).or_insert_with(|| key.to_string());
    }
    let mut shapes: Vec<(String, Vec<Outline>, bool)> = territory
        .iter()
        .map(|(&id, key)| {
            let mut rings = Vec::new();
            collect_rings(doc.get_node(id).expect("from this document"), &mut rings);
            let sea = defs.get(key.as_str()).is_some_and(|t| t.kind == TerritoryType::Sea);
            (key.clone(), rings, sea)
        })
        .collect();
    shapes.sort_by(|a, b| a.0.cmp(&b.0));

    // Pieces of a province drawn in a group of their own, without a label:
    // an open outline that carries on where a province's open outline ends
    // (or ends where it starts) belongs to that province.
    let near = |a: Pt, b: Pt| (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0;
    let mut pieces: Vec<(NodeId, String)> = Vec::new();
    for g in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "g")
    {
        let taken = |n: &Node| territory.contains_key(&n.id());
        if taken(&g)
            || g.ancestors().skip(1).any(|a| taken(&a))
            || g.descendants().any(|d| d.is_element() && key_of(&d).is_some())
        {
            continue;
        }
        let mut outlines = Vec::new();
        for c in g.children().filter(|c| c.is_element() && c.tag_name().name() == "path") {
            collect_rings(c, &mut outlines);
        }
        for (piece, _) in outlines.into_iter().filter(|(r, open)| *open && r.len() > 1) {
            let (first, last) = (piece[0], piece[piece.len() - 1]);
            let found = shapes.iter_mut().find_map(|(key, rings, _)| {
                let ring = rings
                    .iter_mut()
                    .find(|(r, open)| *open && !r.is_empty() && (near(r[r.len() - 1], first) || near(last, r[0])))?;
                Some((key.clone(), &mut ring.0))
            });
            if let Some((key, ring)) = found {
                if near(ring[ring.len() - 1], first) {
                    ring.extend_from_slice(&piece[1..]);
                } else {
                    let mut joined = piece.clone();
                    joined.extend_from_slice(&ring[1..]);
                    *ring = joined;
                }
                pieces.push((g.id(), key));
            }
        }
    }
    territory.extend(pieces);

    // Supply-center markers.
    let mut centers = Vec::new();
    let mut unmatched_centers = 0;
    for m in doc.descendants().filter(|n| n.is_element() && is_marker(n)) {
        let at = center_of(m);
        let named = m
            .attribute("data-sc")
            .and_then(|k| keys.get(&k.to_lowercase()))
            .map(|k| k.to_string());
        let inside = named.or_else(|| m.ancestors().skip(1).find_map(|a| territory.get(&a.id()).cloned()));
        let owner = inside.or_else(|| {
            let c = at?;
            let all: Vec<_> = shapes.iter().filter(|(_, rings, _)| contains(rings, c)).collect();
            // A center on land, if a sea's shape overlaps it.
            all.iter().find(|s| !s.2).or(all.first()).map(|s| s.0.clone())
        });
        match owner {
            Some(key) => centers.push((m.id(), key, at)),
            None => unmatched_centers += 1,
        }
    }
    Analysis {
        territory,
        shapes,
        centers,
        unmatched_centers,
        labels,
    }
}

pub(crate) fn prepare(map: &Map, svg: &str) -> (String, ArtReport) {
    let mut report = ArtReport::default();
    let doc = match parse(svg) {
        Ok(doc) => doc,
        Err(e) => {
            report.error = Some(e);
            return (svg.to_string(), report);
        }
    };
    let a = analyse(map, &doc);

    // Unit pictures.
    let removed: Vec<std::ops::Range<usize>> = doc
        .descendants()
        .filter(|n| {
            n.is_element() && matches!(n.attribute("id"), Some("A" | "F")) && !a.territory.contains_key(&n.id())
        })
        .map(|n| n.range())
        .collect();
    report.removed_units = removed.len();

    // Apply the changes to the text, last first so positions stay valid.
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut mark = |n: Node, attr: &str, key: &str| {
        let start = n.range().start;
        if n.attribute(attr).is_none() && !removed.iter().any(|r| r.contains(&start)) {
            let pos = start
                + 1
                + svg[start + 1..]
                    .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                    .unwrap_or(0);
            edits.push((pos, pos, format!(r#" {attr}="{key}""#)));
        }
    };
    for (&id, key) in &a.territory {
        mark(doc.get_node(id).expect("from this document"), "data-territory", key);
    }
    for (id, key, _) in &a.centers {
        mark(doc.get_node(*id).expect("from this document"), "data-sc", key);
    }
    for r in &removed {
        edits.push((r.start, r.end, String::new()));
    }
    edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    let mut out = svg.to_string();
    for (start, end, text) in edits {
        out.replace_range(start..end, &text);
    }

    report.shapes = a.territory.values().cloned().collect();
    report.shapes.sort();
    report.shapes.dedup();
    report.centers = a.centers.iter().map(|(_, k, _)| k.clone()).collect();
    report.centers.sort();
    report.unmatched_centers = a.unmatched_centers;
    (out, report)
}

// ----- Placing units ----------------------------------------------------------------

/// Works out where units should stand in each territory of the picture (the
/// variant's `_pos`), keyed by territory key, coasts included.
///
/// A province's spot is the point inside its shape that is farthest from
/// its edges, its label and its supply-center marker. A coast's spot is a
/// point inside the province, clear of its edges and supply center by about
/// a unit's size (it may cover the label), that is nearest to the
/// neighbours only that coast borders (for Spain's north coast:
/// Gascony; for its south coast: Marseilles and the seas to the south).
/// Territories without a shape are left out.
pub fn place_units(map: &Map, svg: &str, unit_radius: f64) -> Result<BTreeMap<String, Point>, String> {
    let doc = parse(svg)?;
    let a = analyse(map, &doc);
    let defs = &map.definition().territories;
    let shape = |key: &str| a.shapes.iter().find(|s| s.0.eq_ignore_ascii_case(key)).map(|s| &s.1);
    let mut places = BTreeMap::new();

    for (key, rings, _) in &a.shapes {
        let label = a.labels.get(key).copied();
        let markers: Vec<Pt> = a
            .centers
            .iter()
            .filter(|(_, k, _)| k == key)
            .filter_map(|(_, _, at)| *at)
            .collect();
        let room_at = |p: Pt| clearance(rings, label, &markers, p, unit_radius);
        let Some((best, room)) = search(rings, room_at) else {
            continue;
        };
        places.insert(key.clone(), Point::new(best.0.round(), best.1.round()));

        // The coasts of this province.
        let coasts: Vec<(&String, Vec<String>)> = defs
            .iter()
            .filter(|(_, t)| t.parent.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(key)))
            .map(|(k, t)| (k, t.adjacent.keys().map(|n| province_of(n)).collect()))
            .collect();
        for (coast, neighbours) in &coasts {
            // Neighbours no other coast of the province has.
            let only_here: Vec<&String> = neighbours
                .iter()
                .filter(|n| !n.eq_ignore_ascii_case(key))
                .filter(|n| !coasts.iter().any(|(c, others)| c != coast && others.contains(*n)))
                .collect();
            let near: Vec<&Vec<Outline>> = if only_here.is_empty() {
                neighbours.iter().collect()
            } else {
                only_here
            }
            .into_iter()
            .filter_map(|n| shape(n.as_str()))
            .collect();
            if near.is_empty() {
                continue;
            }
            // A fleet on a coast may cover the label, but not the edges or
            // the supply center.
            let coast_room = |p: Pt| clearance(rings, None, &markers, p, unit_radius);
            let open = search(rings, coast_room).map_or(room, |(_, r)| r);
            let enough = (unit_radius * 1.2).min(open * 0.6);
            let score = |p: Pt| {
                if coast_room(p) < enough {
                    return f64::NEG_INFINITY;
                }
                let d: f64 = near.iter().map(|r| edge_distance(r, p)).sum();
                -d / near.len() as f64
            };
            if let Some((spot, _)) = search(rings, score) {
                places.insert((*coast).clone(), Point::new(spot.0.round(), spot.1.round()));
            }
        }
    }
    Ok(places)
}

/// "SPA/nc" -> "SPA"
fn province_of(key: &str) -> String {
    key.split('/').next().unwrap_or(key).to_string()
}

/// How far `p` is from the province's edges, its label and its centers.
fn clearance(rings: &[Outline], label: Option<(Pt, Pt)>, markers: &[Pt], p: Pt, unit_radius: f64) -> f64 {
    let mut d = edge_distance(rings, p);
    if let Some((lo, hi)) = label {
        let dx = (lo.0 - p.0).max(p.0 - hi.0).max(0.0);
        let dy = (lo.1 - p.1).max(p.1 - hi.1).max(0.0);
        d = d.min(dx.hypot(dy));
    }
    for m in markers {
        // Keep clear of the marker itself (a few units across).
        d = d.min(((m.0 - p.0).hypot(m.1 - p.1) - unit_radius * 0.6).max(0.0));
    }
    d
}

/// The point inside `rings` with the highest score, and that score: a grid
/// search over the shape, then two finer searches around the best point.
fn search(rings: &[Outline], score: impl Fn(Pt) -> f64) -> Option<(Pt, f64)> {
    let points = rings.iter().flat_map(|(r, _)| r.iter().copied());
    let (lo, hi) = points.fold(((f64::MAX, f64::MAX), (f64::MIN, f64::MIN)), |(lo, hi), (x, y)| {
        ((lo.0.min(x), lo.1.min(y)), (hi.0.max(x), hi.1.max(y)))
    });
    if lo.0 > hi.0 {
        return None;
    }
    let mut step = ((hi.0 - lo.0).max(hi.1 - lo.1) / 60.0).max(0.5);
    let (mut from, mut to) = (lo, hi);
    let mut best: Option<(Pt, f64)> = None;
    for _ in 0..3 {
        let mut y = from.1;
        while y <= to.1 {
            let mut x = from.0;
            while x <= to.0 {
                let p = (x, y);
                if contains(rings, p) {
                    let s = score(p);
                    if s.is_finite() && best.is_none_or(|(_, b)| s > b) {
                        best = Some((p, s));
                    }
                }
                x += step;
            }
            y += step;
        }
        let (c, _) = best?;
        from = (c.0 - step, c.1 - step);
        to = (c.0 + step, c.1 + step);
        step /= 6.0;
    }
    best
}

/// Distance from `p` to the nearest edge of the outlines.
fn edge_distance(rings: &[Outline], p: Pt) -> f64 {
    let mut best = f64::MAX;
    for (ring, _) in rings {
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            best = best.min(segment_distance(a, b, p));
        }
    }
    best
}

fn segment_distance(a: Pt, b: Pt, p: Pt) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// Roughly the box a `<text>` label covers. Only translations are followed
/// (`transform="translate(..)"`, `matrix(1,0,0,1,x,y)`, also in `style`),
/// which is what drawing programs write for plain labels.
fn label_box(text: Node) -> Option<(Pt, Pt)> {
    if text.tag_name().name() != "text" {
        return None;
    }
    let num = |n: Node, name: &str| -> Option<f64> {
        let v = n.attribute(name)?;
        v.split(|c: char| c.is_whitespace() || c == ',')
            .next()?
            .trim_end_matches("px")
            .parse()
            .ok()
    };
    let mut origin = (0.0, 0.0);
    for n in text.ancestors().filter(Node::is_element) {
        let t = translation(n);
        origin = (origin.0 + t.0, origin.1 + t.1);
    }
    let span = text.descendants().find(|d| d.tag_name().name() == "tspan");
    let x = num(text, "x").unwrap_or(0.0) + span.and_then(|s| num(s, "x")).unwrap_or(0.0);
    let y = num(text, "y").unwrap_or(0.0) + span.and_then(|s| num(s, "y")).unwrap_or(0.0);
    let size = num(text, "font-size")
        .or_else(|| span.and_then(|s| num(s, "font-size")))
        .unwrap_or(13.0);
    let content: String = text.descendants().filter_map(|d| d.text()).collect();
    let width = content.trim().chars().count() as f64 * size * 0.6;
    let (x, y) = (origin.0 + x, origin.1 + y);
    let anchor = text.attribute("text-anchor").unwrap_or("start");
    let left = match anchor {
        "middle" => x - width / 2.0,
        "end" => x - width,
        _ => x,
    };
    Some(((left, y - size * 0.8), (left + width, y + size * 0.2)))
}

/// The translation part of an element's transform (attribute or style).
fn translation(n: Node) -> Pt {
    let style = n.attribute("style").and_then(|s| {
        s.split(';').find_map(|decl| {
            decl.trim()
                .strip_prefix("transform")
                .map(|v| v.trim_start_matches([':', ' ']))
        })
    });
    let Some(t) = n.attribute("transform").or(style) else {
        return (0.0, 0.0);
    };
    let args = |name: &str| -> Option<Vec<f64>> {
        let start = t.find(name)? + name.len();
        let rest = t[start..].trim_start().strip_prefix('(')?;
        Some(numbers(&rest[..rest.find(')')?]))
    };
    if let Some(m) = args("matrix")
        && m.len() == 6
    {
        return (m[4], m[5]);
    }
    if let Some(m) = args("translate") {
        return (m.first().copied().unwrap_or(0.0), m.get(1).copied().unwrap_or(0.0));
    }
    (0.0, 0.0)
}

/// The outlines of the shapes in `n`, leaving out labels and supply-center
/// markers. Each comes with whether it is an open path (not closed by "z").
fn collect_rings(n: Node, out: &mut Vec<Outline>) {
    if !n.is_element() || is_marker(&n) || is_label(&n) {
        return;
    }
    let num = |name| n.attribute(name).and_then(|v: &str| v.trim().parse::<f64>().ok());
    match n.tag_name().name() {
        "path" => {
            let d = n.attribute("d").unwrap_or_default();
            let rings = parse_path(d);
            let open = rings.len() == 1 && !d.contains(['z', 'Z']);
            out.extend(rings.into_iter().map(|r| (r, open)));
        }
        "polygon" | "polyline" => {
            let nums = numbers(n.attribute("points").unwrap_or_default());
            out.push((nums.chunks_exact(2).map(|c| (c[0], c[1])).collect(), false));
        }
        "rect" => {
            if let (Some(w), Some(h)) = (num("width"), num("height")) {
                let (x, y) = (num("x").unwrap_or(0.0), num("y").unwrap_or(0.0));
                out.push((vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)], false));
            }
        }
        _ => {}
    }
    for c in n.children() {
        collect_rings(c, out);
    }
}

/// The middle of whatever a marker draws.
fn center_of(n: Node) -> Option<Pt> {
    let mut points: Vec<Pt> = Vec::new();
    for d in n.descendants().filter(Node::is_element) {
        let num = |name| d.attribute(name).and_then(|v: &str| v.trim().parse::<f64>().ok());
        match d.tag_name().name() {
            "circle" | "ellipse" => {
                let (cx, cy) = (num("cx").unwrap_or(0.0), num("cy").unwrap_or(0.0));
                let r = num("r").or(num("rx")).unwrap_or(0.0);
                points.extend([(cx - r, cy - r), (cx + r, cy + r)]);
            }
            "path" => points.extend(
                d.attribute("d")
                    .map(parse_path)
                    .unwrap_or_default()
                    .into_iter()
                    .flatten(),
            ),
            "polygon" | "polyline" => {
                let nums = numbers(d.attribute("points").unwrap_or_default());
                points.extend(nums.chunks_exact(2).map(|c| (c[0], c[1])));
            }
            _ => {}
        }
    }
    let first = *points.first()?;
    let (lo, hi) = points.iter().fold((first, first), |(lo, hi), &(x, y)| {
        ((lo.0.min(x), lo.1.min(y)), (hi.0.max(x), hi.1.max(y)))
    });
    Some(((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0))
}

/// Even-odd point-in-polygon over all rings.
fn contains(rings: &[Outline], (px, py): Pt) -> bool {
    let mut inside = false;
    for (ring, _) in rings {
        for i in 0..ring.len() {
            let (x1, y1) = ring[i];
            let (x2, y2) = ring[(i + 1) % ring.len()];
            if (y1 > py) != (y2 > py) && px < x1 + (py - y1) * (x2 - x1) / (y2 - y1) {
                inside = !inside;
            }
        }
    }
    inside
}

// ----- Path data ---------------------------------------------------------------

struct Lexer<'a> {
    s: &'a [u8],
    i: usize,
}

impl Lexer<'_> {
    fn skip(&mut self) {
        while self.i < self.s.len() && (self.s[self.i].is_ascii_whitespace() || self.s[self.i] == b',') {
            self.i += 1;
        }
    }

    fn command(&mut self) -> Option<char> {
        self.skip();
        let c = *self.s.get(self.i)? as char;
        if "MmLlHhVvCcSsQqTtAaZz".contains(c) {
            self.i += 1;
            Some(c)
        } else {
            None
        }
    }

    fn at_number(&mut self) -> bool {
        self.skip();
        self.s
            .get(self.i)
            .is_some_and(|&c| c.is_ascii_digit() || c == b'-' || c == b'+' || c == b'.')
    }

    fn number(&mut self) -> Option<f64> {
        self.skip();
        let start = self.i;
        let s = self.s;
        let mut i = self.i;
        if i < s.len() && (s[i] == b'-' || s[i] == b'+') {
            i += 1;
        }
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
        }
        if i < s.len() && s[i] == b'.' {
            i += 1;
            while i < s.len() && s[i].is_ascii_digit() {
                i += 1;
            }
        }
        if i < s.len() && (s[i] == b'e' || s[i] == b'E') {
            let mut j = i + 1;
            if j < s.len() && (s[j] == b'-' || s[j] == b'+') {
                j += 1;
            }
            if j < s.len() && s[j].is_ascii_digit() {
                while j < s.len() && s[j].is_ascii_digit() {
                    j += 1;
                }
                i = j;
            }
        }
        self.i = i;
        std::str::from_utf8(&s[start..i]).ok()?.parse().ok()
    }

    fn numbers(&mut self, n: usize) -> Option<Vec<f64>> {
        (0..n).map(|_| self.number()).collect()
    }
}

fn numbers(s: &str) -> Vec<f64> {
    let mut lx = Lexer { s: s.as_bytes(), i: 0 };
    let mut out = Vec::new();
    while lx.at_number() {
        match lx.number() {
            Some(n) => out.push(n),
            None => break,
        }
    }
    out
}

/// The outline of SVG path data as polygons: one per subpath, through the
/// end points of each segment (curves are cut short, which is fine for
/// telling which province a point is in).
pub(crate) fn parse_path(d: &str) -> Vec<Vec<Pt>> {
    let mut lx = Lexer { s: d.as_bytes(), i: 0 };
    let mut rings = Vec::new();
    let mut ring: Vec<Pt> = Vec::new();
    let (mut cur, mut start) = ((0.0, 0.0), (0.0, 0.0));
    let mut prev: Option<char> = None;
    loop {
        let c = match lx.command() {
            Some(c) => c,
            None => match prev {
                Some(p) if lx.at_number() => match p {
                    'M' => 'L',
                    'm' => 'l',
                    p => p,
                },
                _ => break,
            },
        };
        prev = Some(c);
        let base = if c.is_ascii_lowercase() { cur } else { (0.0, 0.0) };
        let count = match c.to_ascii_uppercase() {
            'Z' => 0,
            'H' | 'V' => 1,
            'M' | 'L' | 'T' => 2,
            'S' | 'Q' => 4,
            'C' => 6,
            'A' => 7,
            _ => break,
        };
        let Some(n) = lx.numbers(count) else { break };
        match c.to_ascii_uppercase() {
            'Z' => {
                if !ring.is_empty() {
                    rings.push(std::mem::take(&mut ring));
                }
                cur = start;
                prev = None;
            }
            'M' => {
                if !ring.is_empty() {
                    rings.push(std::mem::take(&mut ring));
                }
                cur = (base.0 + n[0], base.1 + n[1]);
                start = cur;
                ring.push(cur);
            }
            'H' => {
                cur.0 = if c == 'h' { cur.0 + n[0] } else { n[0] };
                ring.push(cur);
            }
            'V' => {
                cur.1 = if c == 'v' { cur.1 + n[0] } else { n[0] };
                ring.push(cur);
            }
            _ => {
                cur = (base.0 + n[count - 2], base.1 + n[count - 1]);
                ring.push(cur);
            }
        }
    }
    if !ring.is_empty() {
        rings.push(ring);
    }
    rings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_outlines() {
        let rings = parse_path("m415 212v342h-350v-342z");
        assert_eq!(
            rings,
            vec![vec![(415.0, 212.0), (415.0, 554.0), (65.0, 554.0), (65.0, 212.0)]]
        );
        // A circle drawn with four curves, numbers run together.
        let rings = parse_path("m482 473c-2.21 0-4-1.79-4-4 0-2.21 1.79-4 4-4 2.21 0 4 1.79 4 4 0 2.21-1.79 4-4 4z");
        assert_eq!(
            rings[0],
            vec![
                (482.0, 473.0),
                (478.0, 469.0),
                (482.0, 465.0),
                (486.0, 469.0),
                (482.0, 473.0)
            ]
        );
        // Implicit line-tos after a move, absolute commands, exponents.
        let rings = parse_path("M0,0 10,0 10,1e1 L0 10Z M20 20 h5");
        assert_eq!(rings.len(), 2);
        assert_eq!(rings[0][2], (10.0, 10.0));
        assert_eq!(rings[1], vec![(20.0, 20.0), (25.0, 20.0)]);
        let square: Vec<(Vec<Pt>, bool)> = parse_path("M0,0 10,0 10,10 0,10z")
            .into_iter()
            .map(|r| (r, false))
            .collect();
        assert!(contains(&square, (5.0, 5.0)));
        assert!(!contains(&square, (15.0, 5.0)));
    }

    #[test]
    fn places_units_clear_of_labels_and_near_their_coasts() {
        let map = Map::standard();
        // Spain as a 100x60 box with its label on the left; Gascony above
        // (bordering the north coast), Western Med below (the south coast).
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg">
<g><path d="M0 0h100v60h-100z"/><text id="Spa" x="2" y="35">Spa</text></g>
<g><path d="M0 -40h100v40h-100z"/><text id="Gas" x="40" y="-10">Gas</text></g>
<g><path d="M0 60h100v40h-100z"/><text id="WES" x="40" y="90">WES</text></g>
</svg>"##;
        let places = place_units(&map, svg, 5.0).unwrap();
        let spa = places["SPA"];
        assert!(spa.x > 30.0 && spa.x < 100.0 && spa.y > 0.0 && spa.y < 60.0, "{spa:?}");
        let (nc, sc) = (places["SPA/nc"], places["SPA/sc"]);
        assert!(nc.y < 20.0, "north coast near Gascony: {nc:?}");
        assert!(sc.y > 40.0, "south coast near the Western Med: {sc:?}");
        assert!(!places.contains_key("PAR"), "no shape, no place");
    }

    #[test]
    fn prepares_a_map() {
        let map = Map::standard();
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<g><path d="M0 0h50v50h-50z"/><text id="Par"><tspan>Par</tspan></text><g id="sc"><circle cx="10" cy="10" r="2"/></g></g>
<g><path id="bur" d="M50 0h50v50h-50z"/></g>
<g><g id="sc"><path d="m30 32c-1 0-2-1-2-2 0-1 1-2 2-2 1 0 2 1 2 2 0 1-1 2-2 2z"/></g></g>
<g><g id="sc"><circle cx="70" cy="70" r="2"/></g></g>
<g><g id="A"><circle cx="5" cy="5" r="3"/></g></g>
<g><path d="M0 60 H40 V80"/><text id="Gas">Gas</text></g>
<g><path d="M40 80 H0"/><g id="sc"><circle cx="10" cy="75" r="2"/></g></g>
</svg>"##;
        let (out, report) = prepare(&map, svg);
        assert_eq!(report.shapes, ["BUR", "GAS", "PAR"]);
        // Gascony isn't a supply center, but the marker is in its second piece.
        assert_eq!(report.centers, ["GAS", "PAR", "PAR"]);
        assert!(
            out.contains(r#"<g data-territory="GAS"><path d="M40 80 H0"/>"#),
            "{out}"
        );
        assert_eq!(report.unmatched_centers, 1);
        assert_eq!(report.removed_units, 1);
        assert!(out.contains(r#"<g data-territory="PAR"><path"#), "{out}");
        assert!(out.contains(r#"<path data-territory="BUR" id="bur""#));
        assert!(out.contains(r#"<g data-sc="PAR" id="sc"><circle"#));
        assert!(!out.contains(r#"id="A""#));
        roxmltree::Document::parse(&out).expect("still valid XML");
    }
}
