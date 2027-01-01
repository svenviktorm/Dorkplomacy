//! Turning scenes into SVG.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::{self, Write};

use dorkplomacy_engine::map::{Location, ProvinceId, UnitType};
use dorkplomacy_engine::order::{ParsedOrder, UnitRef};
use dorkplomacy_engine::variant::{EdgeType, TerritoryType};
use dorkplomacy_engine::{Map, Power};

use crate::scene::{Scene, SceneUnit, Status};
use crate::{Layout, Point, Renderer, Style, color};

const BLACK: &str = "#1a1a1a";
const RED: &str = "#d62828";
const ORANGE: &str = "#e8590c";
const GREEN: &str = "#2b8a3e";

/// Each colour gets its own arrowhead and ball marker.
const INKS: &[(&str, &str)] = &[("black", BLACK), ("red", RED), ("orange", ORANGE), ("green", GREEN)];

fn ink_color(name: &str) -> &'static str {
    INKS.iter().find(|(n, _)| *n == name).map_or(BLACK, |(_, c)| c)
}

fn ink(status: Status) -> &'static str {
    match status {
        Status::Failed => "red",
        _ => "black",
    }
}

/// A number with at most one decimal, without a trailing ".0".
struct N(f64);

impl fmt::Display for N {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let v = (self.0 * 10.0).round() / 10.0;
        if v == v.trunc() {
            write!(f, "{}", v as i64)
        } else {
            write!(f, "{v:.1}")
        }
    }
}

impl fmt::Display for Point {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{},{}", N(self.x), N(self.y))
    }
}

pub(crate) fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Moves `p` toward `anchor` by `d`, but never more than a quarter of the way.
fn pull(anchor: Point, p: Point, d: f64) -> Point {
    let v = anchor.sub(p);
    let len = v.len();
    if len == 0.0 {
        return p;
    }
    p.add(v.scale(d.min(len * 0.25) / len))
}

/// A smooth path through `points` (Catmull-Rom as cubic Béziers); a
/// straight line for two points.
fn smooth_path(points: &[Point]) -> String {
    let mut d = format!("M{}", points[0]);
    if points.len() == 2 {
        let _ = write!(d, " L{}", points[1]);
        return d;
    }
    let last = points.len() - 1;
    for i in 0..last {
        let p0 = points[i.saturating_sub(1)];
        let (p1, p2) = (points[i], points[i + 1]);
        let p3 = points[(i + 2).min(last)];
        let c1 = p1.add(p2.sub(p0).scale(1.0 / 6.0));
        let c2 = p2.sub(p3.sub(p1).scale(1.0 / 6.0));
        let _ = write!(d, " C{c1} {c2} {p2}");
    }
    d
}

fn defs(patterns: &str) -> String {
    let mut out = String::from("<defs>");
    for (name, c) in INKS {
        let _ = write!(
            out,
            r##"<marker id="dork-arrow-{name}" viewBox="0 0 3 3" refX="1.5" refY="1.5" markerWidth="3" markerHeight="3" orient="auto-start-reverse"><path d="M0,0 L3,1.5 L0,3 z" fill="{c}"/></marker><marker id="dork-ball-{name}" viewBox="0 0 4 4" refX="2" refY="2" markerWidth="4" markerHeight="4"><circle cx="2" cy="2" r="1.4" fill="{c}"/></marker>"##
        );
    }
    out.push_str(patterns);
    out.push_str("</defs>");
    out
}

/// Diagonal stripes in two shades of a power's colour, for provinces in its
/// sphere (`dork-stripes-N`, N being the power's number).
fn stripes(r: &Renderer, power: Power) -> Option<String> {
    let color = power_color(&r.map, power);
    let dark = color::tint(&color, PROVINCE_TINT)?;
    let light = color::tint(&color, SPHERE_TINT)?;
    let width = N(r.style.unit_radius.max(2.0));
    let half = N(r.style.unit_radius.max(2.0) / 2.0);
    Some(format!(
        r#"<pattern id="dork-stripes-{}" patternUnits="userSpaceOnUse" width="{width}" height="{width}" patternTransform="rotate(45)"><rect width="{width}" height="{width}" fill="{light}"/><rect width="{half}" height="{width}" fill="{dark}"/></pattern>"#,
        power.0
    ))
}

/// The colour a power is drawn in.
pub(crate) fn power_color(map: &Map, power: Power) -> String {
    map.power(power)
        .color
        .clone()
        .unwrap_or_else(|| color::fallback(power.0 as usize).to_string())
}

/// A colour that is safe to put in a style sheet.
fn css_color(c: &str) -> Option<&str> {
    let ok = !c.is_empty()
        && c.chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "#(),.% -".contains(ch));
    ok.then_some(c)
}

/// How much white is mixed into a power's colour to fill its provinces.
const PROVINCE_TINT: f64 = 0.45;

/// How much white is mixed into a power's colour for the light stripes of
/// provinces in its sphere (the dark ones are the province colour).
const SPHERE_TINT: f64 = 0.85;

/// Colours the map picture: each land province a light shade of the power
/// that last occupied it (its shape: `data-territory="KEY"`, or the paths
/// directly inside such a group), each province in a power's sphere or
/// owned by it from the start that nobody has occupied yet in stripes of
/// that power's colour, and each owned
/// supply-center marker (`data-sc="KEY"`) in its owner's colour. Returns the
/// style sheet and the stripe patterns it uses.
///
/// For `raster` pictures the CSS avoids what resvg can't do (`:not()`, and
/// `!important` overriding in order); doubled `[data-sc]` selectors keep
/// markers above provinces instead. The map picture's own inline styles
/// may then win, which browsers avoid with `!important`.
fn map_colors(r: &Renderer, scene: &Scene, raster: bool) -> (String, String) {
    let (important, not_sc, sc) = if raster {
        ("", "", "[data-sc]")
    } else {
        (" !important", ":not([data-sc])", "")
    };
    let fill = |css: &mut String, key: &str, fill: &str| {
        let key = esc(key);
        let shapes = ["path", "polygon", "rect", "circle"].map(|t| format!(r#"{t}[data-territory="{key}"]"#));
        let parts = ["path", "polygon", "rect"].map(|t| format!(r#"[data-territory="{key}"]>{t}{not_sc}"#));
        let _ = write!(
            css,
            "{}{{fill:{fill}{important}}}",
            [shapes.join(","), parts.join(",")].join(",")
        );
    };
    // Supply centers nobody owns are white, whatever colour the map picture
    // gave them (the owners' rules below come later, so they win).
    let mut css = format!("{sc}[data-sc],{sc}[data-sc] *{{fill:#fff{important}}}");
    for &(p, power) in &scene.control {
        let Some(key) = r.layout.key(p) else { continue };
        let color = power_color(&r.map, power);
        let tinted = color::tint(&color, PROVINCE_TINT).unwrap_or(color);
        let Some(color) = css_color(&tinted) else { continue };
        fill(&mut css, key, color);
    }
    let held: HashSet<ProvinceId> = scene.control.iter().map(|&(p, _)| p).collect();
    let mut patterns = String::new();
    let mut striped: HashMap<Power, bool> = HashMap::new();
    for p in r.map.province_ids().filter(|p| !held.contains(p)) {
        // Land a power owns from the start is striped like its sphere until
        // a unit has been there.
        let sphere = r.map.initial_control().get(&p).copied().or(r.map.province(p).influence);
        let (Some(power), Some(key)) = (sphere, r.layout.key(p)) else {
            continue;
        };
        let made = *striped.entry(power).or_insert_with(|| match stripes(r, power) {
            Some(pattern) => {
                patterns.push_str(&pattern);
                true
            }
            None => false,
        });
        if made {
            fill(&mut css, key, &format!("url(#dork-stripes-{})", power.0));
        }
    }
    for &(p, power) in &scene.centers {
        let Some(key) = r.layout.key(p) else { continue };
        let color = power_color(&r.map, power);
        let Some(color) = css_color(&color) else { continue };
        let key = esc(key);
        let _ = write!(
            css,
            r#"{sc}[data-sc="{key}"],{sc}[data-sc="{key}"] *{{fill:{color}{important}}}"#
        );
    }
    (format!("<style>{css}</style>"), patterns)
}

#[derive(Clone, Copy, PartialEq)]
enum Marker {
    Arrow,
    Ball,
}

struct Painter<'a> {
    r: &'a Renderer,
    scene: &'a Scene,
    /// Unit radius and line width.
    rad: f64,
    w: f64,
    options: String,
    supports: String,
    holds: String,
    moves: String,
    units: String,
    marks: String,
}

pub(crate) fn overlay(r: &Renderer, scene: &Scene, raster: bool) -> String {
    let mut p = Painter {
        r,
        scene,
        rad: r.style.unit_radius,
        w: r.style.stroke_width,
        options: String::new(),
        supports: String::new(),
        holds: String::new(),
        moves: String::new(),
        units: String::new(),
        marks: String::new(),
    };
    p.paint();
    let (style, patterns) = map_colors(r, scene, raster);
    format!(
        r##"<g id="dork-overlay" font-family="sans-serif">{}{}<g id="dork-orders" fill="none">{}{}{}{}</g><g id="dork-units">{}</g><g id="dork-marks">{}</g></g>"##,
        style,
        defs(&patterns),
        p.options,
        p.supports,
        p.holds,
        p.moves,
        p.units,
        p.marks
    )
}

impl Painter<'_> {
    fn map(&self) -> &Map {
        &self.r.map
    }

    fn layout(&self) -> &Layout {
        &self.r.layout
    }

    fn paint(&mut self) {
        let scene = self.scene;
        // Retreating units are drawn last so they sit on top.
        let mut units: Vec<&SceneUnit> = scene.units.iter().collect();
        units.sort_by_key(|u| u.retreating);
        for u in units {
            let mut out = std::mem::take(&mut self.units);
            self.unit_symbol(&mut out, u.power, u.unit_type, u.location, u.retreating, "");
            self.units = out;
            if u.dislodged
                && let Some(pt) = self.unit_point(u)
            {
                let _ = write!(
                    self.marks,
                    r##"<circle class="dislodged" cx="{}" cy="{}" r="{}" fill="none" stroke="{RED}" stroke-width="{}" stroke-dasharray="{} {}"/>"##,
                    N(pt.x),
                    N(pt.y),
                    N(self.rad * 1.35),
                    N(self.w * 0.75),
                    N(self.w * 1.5),
                    N(self.w)
                );
            }
        }

        for (from, options) in &scene.retreat_options {
            let Some(start) = self.point_of(from.province, true) else {
                continue;
            };
            for &to in options {
                if let Some(end) = self.layout().point(to) {
                    let d = smooth_path(&[start, end]);
                    let mut out = std::mem::take(&mut self.options);
                    self.path(
                        &mut out,
                        &d,
                        "orange",
                        true,
                        Some(Marker::Arrow),
                        0.45,
                        "retreat-option",
                    );
                    self.options = out;
                }
            }
        }

        for o in &scene.orders {
            match o.order {
                ParsedOrder::Hold { unit } => self.hold(unit, o.status),
                ParsedOrder::Move { unit, to, via_convoy } => self.movement(unit, to, via_convoy, o.status),
                ParsedOrder::Support { unit, supported, to } => self.support(unit, supported, to, o.status),
                ParsedOrder::Convoy { unit, .. } => self.convoy(unit, o.status),
                ParsedOrder::Retreat { unit, to } => self.retreat(unit, to, o.status),
                ParsedOrder::Disband { unit } => self.disband(unit),
                ParsedOrder::Build { unit_type, location } => {
                    if let Some(power) = o.power {
                        self.build(power, unit_type, location, o.status);
                    }
                }
                ParsedOrder::Waive => {}
            }
        }
    }

    // ----- Where things are ------------------------------------------------

    fn unit_at(&self, p: ProvinceId, retreating: bool) -> Option<&SceneUnit> {
        let mut here = self.scene.units.iter().filter(|u| u.location.province == p);
        let first = here.clone().next();
        here.find(|u| u.retreating == retreating).or(first)
    }

    fn unit_point(&self, u: &SceneUnit) -> Option<Point> {
        let pt = self.layout().point(u.location)?;
        Some(if u.retreating {
            pt.sub(Point::new(self.rad, self.rad))
        } else {
            pt
        })
    }

    /// Where the unit in `p` is drawn, or the province itself if empty.
    fn point_of(&self, p: ProvinceId, retreating: bool) -> Option<Point> {
        match self.unit_at(p, retreating) {
            Some(u) => self.unit_point(u),
            None => self.layout().province(p),
        }
    }

    /// Does a unit (other than the one in `except`) stand in `p`?
    fn occupied(&self, p: ProvinceId, except: ProvinceId) -> bool {
        p != except
            && self
                .scene
                .units
                .iter()
                .any(|u| u.location.province == p && !u.retreating)
    }

    fn is_army(&self, unit: &UnitRef) -> bool {
        let t = self
            .unit_at(unit.location.province, false)
            .map(|u| u.unit_type)
            .or(unit.unit_type);
        t == Some(UnitType::Army)
    }

    /// The fleets ordered to convoy the army in `from` to `to`, in the order
    /// the army passes them. Empty if they don't form a chain.
    fn convoy_chain(&self, from: ProvinceId, to: ProvinceId) -> Vec<ProvinceId> {
        let fleets: Vec<ProvinceId> = self
            .scene
            .orders
            .iter()
            .filter_map(|o| match o.order {
                ParsedOrder::Convoy { unit, convoyed, to: t }
                    if convoyed.location.province == from && t.province == to =>
                {
                    Some(unit.location.province)
                }
                _ => None,
            })
            .collect();
        let map = self.map();
        let touches = |a: ProvinceId, b: ProvinceId| map.neighbours(a).contains(&b);
        let mut came_from: HashMap<ProvinceId, Option<ProvinceId>> = HashMap::new();
        let mut queue = VecDeque::new();
        for &f in fleets.iter().filter(|&&f| touches(f, from)) {
            came_from.insert(f, None);
            queue.push_back(f);
        }
        while let Some(f) = queue.pop_front() {
            if touches(f, to) {
                let mut chain = vec![f];
                while let Some(Some(prev)) = came_from.get(chain.last().expect("not empty")) {
                    chain.push(*prev);
                }
                chain.reverse();
                return chain;
            }
            for &g in &fleets {
                if !came_from.contains_key(&g) && touches(f, g) {
                    came_from.insert(g, Some(f));
                    queue.push_back(g);
                }
            }
        }
        Vec::new()
    }

    /// The fleets a move passes through, if it goes by convoy.
    fn convoy_points(&self, unit: &UnitRef, to: ProvinceId, via_convoy: bool) -> Vec<Point> {
        let from = unit.location.province;
        if !self.is_army(unit) || !via_convoy && self.map().army_adjacent(from, to) {
            return Vec::new();
        }
        self.convoy_chain(from, to)
            .into_iter()
            .filter_map(|f| self.point_of(f, false))
            .collect()
    }

    // ----- Shapes ----------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn path(
        &self,
        out: &mut String,
        d: &str,
        ink: &str,
        dashed: bool,
        marker: Option<Marker>,
        opacity: f64,
        class: &str,
    ) {
        let w = self.w;
        let dash = if dashed {
            format!(r##" stroke-dasharray="{} {}""##, N(2.5 * w), N(1.5 * w))
        } else {
            String::new()
        };
        let marker = match marker {
            Some(Marker::Arrow) => format!(r##" marker-end="url(#dork-arrow-{ink})""##),
            Some(Marker::Ball) => format!(r##" marker-end="url(#dork-ball-{ink})""##),
            None => String::new(),
        };
        let opacity = if opacity < 1.0 {
            format!(r##" opacity="{opacity}""##)
        } else {
            String::new()
        };
        let cap = if dashed { "butt" } else { "round" };
        let _ = write!(
            out,
            r##"<path class="{class}" d="{d}" stroke="{}" stroke-width="{}" stroke-linecap="{cap}"{dash}{marker}{opacity}/>"##,
            ink_color(ink),
            N(w)
        );
    }

    fn ring(&self, out: &mut String, at: Point, r: f64, ink: &str, dash: Option<(f64, f64)>, class: &str) {
        let dash = dash.map_or(String::new(), |(a, b)| {
            format!(r##" stroke-dasharray="{} {}" stroke-linecap="round""##, N(a), N(b))
        });
        let _ = write!(
            out,
            r##"<circle class="{class}" cx="{}" cy="{}" r="{}" stroke="{}" stroke-width="{}"{dash}/>"##,
            N(at.x),
            N(at.y),
            N(r),
            ink_color(ink),
            N(self.w)
        );
    }

    fn unit_symbol(
        &self,
        out: &mut String,
        power: Power,
        unit_type: UnitType,
        location: Location,
        retreating: bool,
        class: &str,
    ) {
        let Some(mut at) = self.layout().point(location) else {
            return;
        };
        if retreating {
            at = at.sub(Point::new(self.rad, self.rad));
        }
        let map = self.map();
        let info = map.power(power);
        let fill = power_color(map, power);
        let text = color::text_on(&fill);
        let r = self.rad;
        let dash = if retreating {
            format!(r##" stroke-dasharray="{} {}""##, N(self.w), N(self.w / 2.0))
        } else {
            String::new()
        };
        let style = format!(
            r##"fill="{}" stroke="#000" stroke-width="{}"{dash}"##,
            esc(&fill),
            N(self.w / 2.0)
        );
        let classes = [
            "unit",
            if retreating { " retreating" } else { "" },
            if class.is_empty() { "" } else { " " },
            class,
        ]
        .concat();
        let _ = write!(
            out,
            r##"<g class="{classes}" data-loc="{}" data-province="{}" data-power="{}" data-type="{}" transform="translate({at})">"##,
            esc(&map.display(location)),
            esc(map.abbr(location.province)),
            esc(&info.key),
            unit_type.letter()
        );
        match unit_type {
            UnitType::Army => {
                let _ = write!(out, r##"<circle r="{}" {style}/>"##, N(0.8 * r));
            }
            UnitType::Fleet => {
                // An upside-down triangle.
                let _ = write!(
                    out,
                    r##"<path d="M{},{} H{} L0,{} Z" stroke-linejoin="round" {style}/>"##,
                    N(-r),
                    N(-0.6 * r),
                    N(r),
                    N(1.1 * r)
                );
            }
        }
        // The letter sits in the wide part of the triangle.
        let (y, size) = match unit_type {
            UnitType::Army => (0.0, 0.9 * r),
            UnitType::Fleet => (-0.15 * r, 0.75 * r),
        };
        let _ = write!(
            out,
            r##"<text y="{}" font-size="{}" font-weight="bold" text-anchor="middle" dominant-baseline="central" fill="{text}">{}</text></g>"##,
            N(y),
            N(size),
            unit_type.letter()
        );
    }

    fn cross(&mut self, at: Point) {
        let e = 0.8 * self.rad;
        let d = format!(
            "M{},{} L{},{} M{},{} L{},{}",
            N(at.x - e),
            N(at.y - e),
            N(at.x + e),
            N(at.y + e),
            N(at.x + e),
            N(at.y - e),
            N(at.x - e),
            N(at.y + e)
        );
        let _ = write!(
            self.marks,
            r##"<g class="disband" stroke-linecap="round"><path d="{d}" stroke="#000" stroke-width="{}"/><path d="{d}" stroke="{RED}" stroke-width="{}"/></g>"##,
            N(self.w * 2.4),
            N(self.w * 1.4)
        );
    }

    // ----- Orders ------------------------------------------------------------

    fn hold(&mut self, unit: UnitRef, status: Status) {
        let Some(at) = self.point_of(unit.location.province, false) else {
            return;
        };
        let mut out = std::mem::take(&mut self.holds);
        self.ring(&mut out, at, self.rad * 1.1, ink(status), None, "hold");
        self.holds = out;
    }

    fn convoy(&mut self, unit: UnitRef, status: Status) {
        let Some(at) = self.point_of(unit.location.province, false) else {
            return;
        };
        let mut out = std::mem::take(&mut self.holds);
        self.ring(
            &mut out,
            at,
            self.rad * 1.1,
            ink(status),
            Some((0.1, self.w * 1.6)),
            "convoy",
        );
        self.holds = out;
    }

    fn movement(&mut self, unit: UnitRef, to: Location, via_convoy: bool, status: Status) {
        let from = unit.location.province;
        let (Some(start), Some(end)) = (self.point_of(from, false), self.layout().point(to)) else {
            return;
        };
        let mut points = vec![start];
        points.extend(self.convoy_points(&unit, to.province, via_convoy));
        points.push(end);
        if self.occupied(to.province, from) {
            let n = points.len();
            points[n - 1] = pull(points[n - 2], points[n - 1], 1.5 * self.rad);
        }
        let d = smooth_path(&points);
        let mut out = std::mem::take(&mut self.moves);
        self.path(&mut out, &d, ink(status), false, Some(Marker::Arrow), 1.0, "move");
        self.moves = out;
    }

    fn support(&mut self, unit: UnitRef, supported: UnitRef, to: Option<Location>, status: Status) {
        let Some(start) = self.point_of(unit.location.province, false) else {
            return;
        };
        let from = supported.location.province;
        let Some(target) = self.point_of(from, false) else {
            return;
        };
        let d = match to {
            None => {
                let end = pull(start, target, self.rad);
                format!("M{start} L{end}")
            }
            Some(dest) => {
                // Aim where the supported move's arrow goes: its coast if it
                // names one, and bend through the last fleet if convoyed.
                let dest_loc = self.scene.orders.iter().find_map(|o| match o.order {
                    ParsedOrder::Move { unit, to, .. }
                        if unit.location.province == from && to.province == dest.province =>
                    {
                        Some((to, o.order))
                    }
                    _ => None,
                });
                let end_loc = dest_loc.map_or(Location::new(dest.province), |(l, _)| l);
                let Some(end) = self.layout().point(end_loc) else {
                    return;
                };
                let via_convoy = matches!(dest_loc, Some((_, ParsedOrder::Move { via_convoy: true, .. })));
                let control = self
                    .convoy_points(&supported, dest.province, via_convoy)
                    .last()
                    .copied()
                    .unwrap_or(target);
                let end = pull(control, end, 1.5 * self.rad);
                format!("M{start} Q{control} {end}")
            }
        };
        let marker = if to.is_some() { Marker::Arrow } else { Marker::Ball };
        let mut out = std::mem::take(&mut self.supports);
        self.path(&mut out, &d, ink(status), true, Some(marker), 1.0, "support");
        self.supports = out;
    }

    fn retreat(&mut self, unit: UnitRef, to: Location, status: Status) {
        let (Some(start), Some(end)) = (self.point_of(unit.location.province, true), self.layout().point(to)) else {
            return;
        };
        let ink = if status == Status::Failed { "red" } else { "orange" };
        let d = smooth_path(&[start, end]);
        let mut out = std::mem::take(&mut self.moves);
        self.path(&mut out, &d, ink, false, Some(Marker::Arrow), 1.0, "retreat");
        self.moves = out;
        if status == Status::Failed {
            self.cross(start);
        }
    }

    fn disband(&mut self, unit: UnitRef) {
        if let Some(at) = self.point_of(unit.location.province, true) {
            self.cross(at);
        }
    }

    fn build(&mut self, power: Power, unit_type: UnitType, location: Location, status: Status) {
        let Some(at) = self.layout().point(location) else {
            return;
        };
        let ink = if status == Status::Failed { "red" } else { "green" };
        let mut out = std::mem::take(&mut self.holds);
        self.ring(&mut out, at, self.rad * 1.15, ink, None, "build");
        self.holds = out;
        if !self
            .scene
            .units
            .iter()
            .any(|u| u.location.province == location.province)
        {
            let mut units = std::mem::take(&mut self.units);
            self.unit_symbol(&mut units, power, unit_type, location, false, "built");
            self.units = units;
        }
    }
}

// ----- Blank maps ------------------------------------------------------------

/// A plain map drawn from the territory positions: one circle per province
/// (with `id` = territory key, like the shapes of a real map), lines for
/// borders and labels. Good enough to play on before a variant has artwork.
pub(crate) fn schematic(map: &Map, layout: &Layout, style: &Style) -> String {
    let r = style.unit_radius;
    let (lo, hi) = layout
        .bounds()
        .unwrap_or((Point::new(0.0, 0.0), Point::new(1000.0, 1000.0)));
    let m = 3.0 * r;
    let (x, y, w, h) = (lo.x - m, lo.y - m, hi.x - lo.x + 2.0 * m, hi.y - lo.y + 2.0 * m);
    let mut out = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {} {}" width="{}" height="{}" font-family="sans-serif">
<rect x="{}" y="{}" width="{}" height="{}" fill="#f3efe4"/>
"##,
        N(x),
        N(y),
        N(w),
        N(h),
        N(w),
        N(h),
        N(x),
        N(y),
        N(w),
        N(h)
    );

    let territories = &map.definition().territories;
    let pos: HashMap<String, Point> = territories
        .iter()
        .filter_map(|(k, t)| Some((k.to_lowercase(), Point::new(t.pos?.x, t.pos?.y))))
        .collect();

    out.push_str(r##"<g id="dork-borders" stroke-width="2" opacity="0.7">"##);
    for (key, t) in territories {
        let Some(a) = pos.get(&key.to_lowercase()) else {
            continue;
        };
        for (other, edge) in &t.adjacent {
            if key.to_lowercase() >= other.to_lowercase() {
                continue;
            }
            let Some(b) = pos.get(&other.to_lowercase()) else {
                continue;
            };
            let (stroke, dash) = match edge {
                EdgeType::Army => ("#a8875a", r##" stroke-dasharray="6 4""##),
                EdgeType::Fleet => ("#5b8fd6", ""),
                EdgeType::Both => ("#8a8a8a", ""),
            };
            let _ = write!(
                out,
                r##"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{stroke}"{dash}/>"##,
                N(a.x),
                N(a.y),
                N(b.x),
                N(b.y)
            );
        }
    }
    out.push_str("</g>\n<g id=\"dork-provinces\">");

    for (key, t) in territories {
        let Some(&p) = pos.get(&key.to_lowercase()) else {
            continue;
        };
        let label = map.location(key).map_or_else(|| key.clone(), |l| map.display(l));
        if t.parent.is_some() {
            let coast = label.split('/').nth(1).unwrap_or_default().to_string();
            let _ = write!(
                out,
                r##"<circle class="coast" data-territory="{}" cx="{}" cy="{}" r="{}" fill="#cfe3f5" stroke="#5b8fd6" stroke-width="2"/><text x="{}" y="{}" font-size="{}" text-anchor="middle" fill="#3b6fb6">{}</text>"##,
                esc(key),
                N(p.x),
                N(p.y),
                N(0.5 * r),
                N(p.x),
                N(p.y + 1.2 * r),
                N(0.55 * r),
                esc(&coast)
            );
            continue;
        }
        let (class, fill, stroke) = match t.kind {
            TerritoryType::Sea => ("sea", "#cfe3f5", "#5b8fd6"),
            TerritoryType::Coast => ("coast", "#ece3cc", "#5b8fd6"),
            TerritoryType::Land => ("land", "#ece3cc", "#a8875a"),
        };
        let _ = write!(
            out,
            r##"<circle id="{}" data-territory="{}" class="province {class}" cx="{}" cy="{}" r="{}" fill="{fill}" stroke="{stroke}" stroke-width="3"/>"##,
            esc(key),
            esc(key),
            N(p.x),
            N(p.y),
            N(1.5 * r)
        );
        if t.supply_center {
            let _ = write!(
                out,
                r##"<circle class="sc" data-sc="{}" cx="{}" cy="{}" r="{}" fill="#fff" stroke="#333" stroke-width="2"/>"##,
                esc(key),
                N(p.x + 1.15 * r),
                N(p.y - 1.15 * r),
                N(0.3 * r)
            );
        }
        let _ = write!(
            out,
            r##"<text x="{}" y="{}" font-size="{}" text-anchor="middle" fill="#333">{}</text>"##,
            N(p.x),
            N(p.y + 2.2 * r),
            N(0.7 * r),
            esc(&label)
        );
    }
    out.push_str("</g>\n</svg>\n");
    out
}

/// Every `_pos` marked with a cross and its territory key.
pub(crate) fn positions(r: &Renderer) -> String {
    let s = r.style.unit_radius * 0.5;
    let mut out = String::from(r##"<g id="dork-positions" stroke="#e000e0" fill="#e000e0" font-family="monospace">"##);
    for (key, p) in &r.layout.keys {
        let _ = write!(
            out,
            r##"<path d="M{},{} H{} M{},{} V{}" stroke-width="2"/><text x="{}" y="{}" font-size="{}" stroke="none">{}</text>"##,
            N(p.x - s),
            N(p.y),
            N(p.x + s),
            N(p.x),
            N(p.y - s),
            N(p.y + s),
            N(p.x + s * 0.6),
            N(p.y - s * 0.6),
            N(s * 1.6),
            esc(key)
        );
    }
    out.push_str("</g>");
    out
}
