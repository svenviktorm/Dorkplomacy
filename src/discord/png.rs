//! Maps as PNG pictures, since Discord doesn't show SVG.

use std::sync::{Arc, OnceLock};

use resvg::{tiny_skia, usvg};

/// Pictures are scaled up to about this many pixels wide, so they stay
/// readable when zoomed in on.
const WIDTH: f32 = 2000.0;

/// Draws an SVG map as PNG. The map's labels use the fonts installed on the
/// server (any sans-serif font will do).
pub fn svg_to_png(svg: &str) -> Result<Vec<u8>, String> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        // Labels whose font isn't installed fall back to the "serif" family:
        // make that (and "sans-serif") a plain sans-serif font that is.
        let installed = |name: &str| db.faces().any(|f| f.families.iter().any(|(n, _)| n == name));
        if let Some(sans) = [
            "Liberation Sans",
            "Arial",
            "DejaVu Sans",
            "Noto Sans",
            "FreeSans",
            "Adwaita Sans",
        ]
        .into_iter()
        .find(|f| installed(f))
        {
            db.set_serif_family(sans);
            db.set_sans_serif_family(sans);
        }
        Arc::new(db)
    });
    let options = usvg::Options {
        fontdb: Arc::clone(fonts),
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(svg, &options).map_err(|e| format!("can't read the map: {e}"))?;
    let size = tree.size();
    let scale = (WIDTH / size.width()).clamp(1.0, 8.0);
    let mut pixmap = tiny_skia::Pixmap::new(
        (size.width() * scale).ceil() as u32,
        (size.height() * scale).ceil() as u32,
    )
    .ok_or("the map is empty")?;
    pixmap.fill(tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use dorkplomacy_engine::Game;
    use dorkplomacy_render::{Renderer, Scene};

    use super::*;

    #[test]
    fn maps_become_pngs() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("variants/standard");
        let game = Game::new(Arc::new(dorkplomacy_render::load_variant(&dir).unwrap()));
        let renderer = Renderer::from_folder(game.shared_map(), &dir).unwrap();
        let (scene, errors) = Scene::with_orders(&game, "A Par - Bur\nA Mar S A Par - Bur\nA Mun - Bur");
        assert!(errors.is_empty());
        let png = svg_to_png(&renderer.raster_svg(&scene)).unwrap();
        assert_eq!(&png[1..4], b"PNG");
        if let Ok(path) = std::env::var("DORK_PNG_OUT") {
            std::fs::write(path, &png).unwrap();
        }
    }

    /// Rinascimento's neutral centers in a power's sphere, and the land it
    /// owns from the start, are striped in its colour until a unit has been
    /// there: the stripes must show in PNGs too.
    #[test]
    fn spheres_are_striped_in_pngs() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("variants/rinascimento");
        let mut game = Game::new(Arc::new(dorkplomacy_render::load_variant(&dir).unwrap()));
        let renderer = Renderer::from_folder(game.shared_map(), &dir).unwrap();
        let map = game.shared_map();
        let savoia = map.find_power("Savoia").unwrap();
        let aosta = map.lookup("Aosta").unwrap();
        assert_eq!(map.province(aosta).influence, Some(savoia));
        // The light stripes: Savoia's colour mixed with 85% white.
        let light = |hex: &str| {
            let c = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap() as f64 / 255.0;
            let mix = |v: f64| ((v + (1.0 - v) * 0.85) * 255.0).round() as u8;
            (mix(c(1)), mix(c(3)), mix(c(5)))
        };
        let stripe = light(map.power(savoia).color.as_deref().unwrap());
        let count = |game: &Game| {
            let png = svg_to_png(&renderer.raster_svg(&Scene::position(game))).unwrap();
            let img = tiny_skia::Pixmap::decode_png(&png).unwrap();
            img.pixels()
                .iter()
                .filter(|p| (p.red(), p.green(), p.blue()) == stripe)
                .count()
        };
        let asti = map.lookup("Asti").unwrap();
        assert_eq!(map.initial_control().get(&asti), Some(&savoia));
        assert!(!game.control.contains_key(&asti), "owned land starts out striped");
        let striped = count(&game);
        assert!(
            striped > 1000,
            "Savoia's sphere and land should be striped ({striped} pixels)"
        );
        // Once Savoia has been in all of them, they are plain (a few pixels
        // where Savoia's provinces meet white markers may have the colour).
        let nizza = map.lookup("Nizza").unwrap();
        game.control.insert(aosta, savoia);
        game.control.insert(nizza, savoia);
        for (&p, &power) in map.initial_control() {
            game.control.insert(p, power);
        }
        let plain = count(&game);
        assert!(
            plain * 20 < striped,
            "{plain} pixels still look striped (before: {striped})"
        );
    }

    /// The CSS of `Renderer::raster_svg`: supply-center rules beat province
    /// rules by specificity, whatever the order.
    #[test]
    fn colours_follow_the_raster_css() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="10"><style>
            [data-sc][data-sc],[data-sc][data-sc] *{fill:#fff}
            [data-sc][data-sc="B"] *{fill:#0f0}
            path[data-territory="A"],[data-territory="A"]>path{fill:#f00}
            [data-sc][data-sc="A"]{fill:#00f}</style>
            <g data-territory="A"><path d="M0 0h10v10h-10z" fill="#ffd"/><path data-sc="A" d="M20 0h10v10h-10z"/></g>
            <g data-territory="B"><g data-sc="B"><path d="M30 0h10v10h-10z" fill="#ffd"/></g></g></svg>"##;
        let img = tiny_skia::Pixmap::decode_png(&svg_to_png(svg).unwrap()).unwrap();
        let px = |x: u32| {
            let p = img.pixel(x * img.width() / 40, img.height() / 2).unwrap();
            (p.red(), p.green(), p.blue())
        };
        assert_eq!((px(5), px(25), px(35)), ((255, 0, 0), (0, 0, 255), (0, 255, 0)));
    }
}
