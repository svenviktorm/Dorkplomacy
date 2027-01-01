//! Draws a Diplomacy position and its orders as SVG.
//!
//! Drawing happens in two steps. A [`Scene`] says what to draw: the units,
//! the orders, and how each order turned out. A [`Renderer`] then turns the
//! scene into SVG on top of the variant's blank map. Units and arrows are
//! placed at each territory's `_pos` in the variant file; split coasts have
//! their own `_pos`.
//!
//! The style follows DiplomacyGM (ImpDip):
//! - moves are arrows, curving through the fleets when convoyed;
//! - supports are dashed curves, ending in an arrowhead for a supported move
//!   and a ball for a supported hold;
//! - holds are rings and convoys are dotted rings;
//! - orders that failed are drawn in red, retreats in orange, builds get a
//!   green ring and disbands a red cross.
//!
//! ```
//! use dorkplomacy_engine::Game;
//! use dorkplomacy_render::{Renderer, Scene, Style};
//!
//! let game = Game::standard();
//! let renderer = Renderer::new(game.shared_map(), None, Style::default());
//! let (scene, errors) = Scene::with_orders(&game, "A Par - Bur\nA Mar S A Par - Bur");
//! assert!(errors.is_empty());
//! let svg = renderer.svg(&scene);
//! assert!(svg.contains("dork-arrow"));
//! ```

mod art;
mod color;
mod draw;
mod scene;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dorkplomacy_engine::Map;
use dorkplomacy_engine::map::{Location, ProvinceId};
use serde::{Deserialize, Serialize};

pub use art::{ArtReport, place_units};
pub use scene::{Scene, SceneOrder, SceneUnit, Status};

/// Sizes used when drawing; a variant can set them in `render.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    /// Roughly the radius of a unit symbol, in map coordinates.
    pub unit_radius: f64,
    /// Width of order lines.
    pub stroke_width: f64,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            unit_radius: 20.0,
            stroke_width: 4.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub fn new(x: f64, y: f64) -> Self {
        Point { x, y }
    }

    fn add(self, o: Point) -> Point {
        Point::new(self.x + o.x, self.y + o.y)
    }

    fn sub(self, o: Point) -> Point {
        Point::new(self.x - o.x, self.y - o.y)
    }

    fn scale(self, k: f64) -> Point {
        Point::new(self.x * k, self.y * k)
    }

    fn len(self) -> f64 {
        self.x.hypot(self.y)
    }
}

/// Where each territory is drawn, from the variant's `_pos` fields.
#[derive(Clone, Debug, Default)]
pub struct Layout {
    points: BTreeMap<Location, Point>,
    /// Every territory key with its position, for debugging overlays.
    keys: Vec<(String, Point)>,
    /// Each province's key in the variant file (as used in the map picture).
    province_keys: BTreeMap<ProvinceId, String>,
}

impl Layout {
    pub fn new(map: &Map) -> Layout {
        let mut layout = Layout::default();
        for (key, t) in &map.definition().territories {
            if t.parent.is_none()
                && let Some(loc) = map.location(key)
            {
                layout.province_keys.insert(loc.province, key.clone());
            }
            let Some(pos) = t.pos else { continue };
            let point = Point::new(pos.x, pos.y);
            layout.keys.push((key.clone(), point));
            if let Some(loc) = map.location(key) {
                layout.points.insert(loc, point);
            }
        }
        layout
    }

    /// Where a unit at `loc` stands. A fleet on a split coast uses the coast's
    /// own position, if the variant gives one; otherwise the province's.
    pub fn point(&self, loc: Location) -> Option<Point> {
        self.points
            .get(&loc)
            .or_else(|| self.points.get(&Location::new(loc.province)))
            .or_else(|| {
                self.points
                    .iter()
                    .find(|(l, _)| l.province == loc.province)
                    .map(|(_, p)| p)
            })
            .copied()
    }

    pub fn province(&self, p: ProvinceId) -> Option<Point> {
        self.point(Location::new(p))
    }

    /// The province's key in the variant file, e.g. "PAR" or "StP".
    pub fn key(&self, p: ProvinceId) -> Option<&str> {
        self.province_keys.get(&p).map(String::as_str)
    }

    /// The smallest box holding every position: (top left, bottom right).
    pub fn bounds(&self) -> Option<(Point, Point)> {
        let mut points = self.keys.iter().map(|(_, p)| *p);
        let first = points.next()?;
        Some(points.fold((first, first), |(lo, hi), p| {
            (
                Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                Point::new(hi.x.max(p.x), hi.y.max(p.y)),
            )
        }))
    }
}

/// Draws scenes for one map.
#[derive(Clone, Debug)]
pub struct Renderer {
    map: Arc<Map>,
    layout: Layout,
    style: Style,
    base: String,
    art: Option<ArtReport>,
}

impl Renderer {
    /// `base_svg` is the variant's blank map (see the `art` module for what
    /// is done to it). Without one, a schematic map is drawn from the
    /// territory positions and borders.
    pub fn new(map: Arc<Map>, base_svg: Option<String>, style: Style) -> Renderer {
        let layout = Layout::new(&map);
        let (base, art) = match base_svg {
            Some(svg) => {
                let (base, report) = art::prepare(&map, &svg);
                (base, Some(report))
            }
            None => (draw::schematic(&map, &layout, &style), None),
        };
        Renderer {
            map,
            layout,
            style,
            base,
            art,
        }
    }

    /// What was found in the map picture; `None` for the schematic map.
    pub fn art_report(&self) -> Option<&ArtReport> {
        self.art.as_ref()
    }

    pub fn map(&self) -> &Map {
        &self.map
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn style(&self) -> &Style {
        &self.style
    }

    /// The blank map the scenes are drawn on.
    pub fn base_svg(&self) -> &str {
        &self.base
    }

    /// The units and orders of a scene as one SVG group
    /// (`<g id="dork-overlay">`), to be put inside the blank map.
    pub fn overlay(&self, scene: &Scene) -> String {
        draw::overlay(self, scene, false)
    }

    /// The blank map with the scene drawn on it.
    pub fn svg(&self, scene: &Scene) -> String {
        insert_before_end(&self.base, &self.overlay(scene))
    }

    /// Like [`Renderer::svg`], for turning into a picture with resvg: its
    /// CSS sticks to what resvg supports.
    pub fn raster_svg(&self, scene: &Scene) -> String {
        insert_before_end(&self.base, &draw::overlay(self, scene, true))
    }

    /// The blank map with every territory position marked and labelled, to
    /// check that the `_pos` fields line up with the picture.
    pub fn positions_svg(&self) -> String {
        insert_before_end(&self.base, &draw::positions(self))
    }

    /// Draws `map` with the art in a variant folder: the blank map (see
    /// [`find_map_svg`]) and `render.json` (a [`Style`]), both optional.
    pub fn from_folder(map: Arc<Map>, dir: &Path) -> Result<Renderer, String> {
        let svg = match find_map_svg(dir) {
            Some(path) => read_optional(&path)?,
            None => None,
        };
        let style = match read_optional(&dir.join(RENDER_JSON))? {
            Some(text) => {
                serde_json::from_str(&text).map_err(|e| format!("{}: {e}", dir.join(RENDER_JSON).display()))?
            }
            None => Style::default(),
        };
        Ok(Renderer::new(map, svg, style))
    }
}

/// The files of a variant folder.
pub const VARIANT_JSON: &str = "variant.json";
pub const MAP_SVG: &str = "map.svg";
pub const RENDER_JSON: &str = "render.json";

/// The blank map of a variant folder: `map.svg` if there is one, otherwise
/// the first `.svg` file (by name).
pub fn find_map_svg(dir: &Path) -> Option<PathBuf> {
    let preferred = dir.join(MAP_SVG);
    if preferred.is_file() {
        return Some(preferred);
    }
    let mut svgs: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")))
        .collect();
    svgs.sort();
    svgs.into_iter().next()
}

/// Loads the map of a variant folder (its `variant.json`). A path to a JSON
/// file is read directly.
pub fn load_variant(path: &Path) -> Result<Map, String> {
    let file = if path.is_dir() {
        path.join(VARIANT_JSON)
    } else {
        path.to_path_buf()
    };
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    Map::from_json(&text).map_err(|e| format!("{}: {e}", file.display()))
}

fn read_optional(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Puts `content` just before the closing `</svg>` of `svg`.
fn insert_before_end(svg: &str, content: &str) -> String {
    match svg.rfind("</svg>") {
        Some(i) => format!("{}{content}\n{}", &svg[..i], &svg[i..]),
        None => format!("{svg}{content}"),
    }
}
