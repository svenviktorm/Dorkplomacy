//! Drawing whole phases of the standard game.

use dorkplomacy_engine::Game;
use dorkplomacy_engine::game::PhaseKind;
use dorkplomacy_engine::map::standard::*;
use dorkplomacy_render::{Renderer, Scene, Status, Style, find_map_svg};

fn renderer(game: &Game) -> Renderer {
    Renderer::new(game.shared_map(), None, Style::default())
}

fn count(svg: &str, needle: &str) -> usize {
    svg.matches(needle).count()
}

#[test]
fn opening_position_has_every_unit() {
    let game = Game::standard();
    let svg = renderer(&game).svg(&Scene::position(&game));
    assert_eq!(count(&svg, r#"<g class="unit""#), 22);
    assert_eq!(count(&svg, r#"data-type="F""#), 9);
    assert!(svg.contains(r#"data-loc="StP/sc""#));
    // The schematic map gives every province a shape with its key as id.
    assert!(svg.contains(r#"<circle id="PAR" data-territory="PAR" class="province"#));
    // Supply centers in their owner's colour.
    assert!(svg.contains(r#"[data-sc="PAR"],[data-sc="PAR"] *{fill:#99c1f1 !important}"#));
    assert!(svg.contains(r#"<circle class="sc" data-sc="PAR""#));
    assert!(svg.trim_end().ends_with("</svg>"));
}

#[test]
fn orders_are_drawn_by_kind() {
    let game = Game::standard();
    let (scene, errors) = Scene::with_orders(
        &game,
        "A Par - Bur\nA Mar S A Par - Bur\nF Bre H\nF Lon - Nth\nF Edi S F Lon - Nth\nA Lvp H\nF Kie - Den\nA Ber S A Mun\nA Mun H",
    );
    assert!(errors.is_empty(), "{errors:?}");
    let svg = renderer(&game).overlay(&scene);
    assert_eq!(count(&svg, r#"class="move""#), 3);
    assert_eq!(count(&svg, r#"class="support""#), 3);
    assert_eq!(count(&svg, r#"class="hold""#), 3);
    // Supports to move end in an arrow, supports to hold in a ball.
    assert_eq!(count(&svg, "url(#dork-arrow-black)"), 5);
    assert_eq!(count(&svg, "url(#dork-ball-black)"), 1);
    assert!(!svg.contains("#dork-arrow-red)"));
}

#[test]
fn failed_orders_are_red() {
    let game = Game::standard();
    let (scene, errors, _) = Scene::adjudicated(
        &game,
        "France: A Par - Bur\nGermany: A Mun - Bur\nA Ber - Sil\nRussia: A War - Sil",
    )
    .unwrap();
    assert!(errors.is_empty(), "{errors:?}");
    let failed = scene.orders.iter().filter(|o| o.status == Status::Failed).count();
    assert_eq!(failed, 4);
    let svg = renderer(&game).overlay(&scene);
    assert_eq!(count(&svg, "url(#dork-arrow-red)"), 4);
}

#[test]
fn convoyed_moves_curve_through_the_fleets() {
    let mut game = Game::standard();
    game.submit(ENGLAND, "F Lon - Nth\nA Lvp - Yor\nF Edi - Nwg");
    game.process().unwrap();
    let (scene, errors) = Scene::with_orders(&game, "A Yor - Nwy\nF Nth C A Yor - Nwy");
    assert!(errors.is_empty(), "{errors:?}");
    let svg = renderer(&game).overlay(&scene);
    assert_eq!(count(&svg, r#"class="convoy""#), 1);
    let path = svg.split(r#"class="move" d=""#).nth(1).unwrap();
    assert!(
        path.split('"').next().unwrap().contains('C'),
        "a curve, not a line: {path}"
    );
}

#[test]
fn processed_phases_show_dislodgements_retreats_and_builds() {
    let mut game = Game::standard();
    game.submit(GERMANY, "A Mun - Tyr\nA Ber - Mun\nF Kie - Den");
    game.submit(AUSTRIA, "A Vie - Boh\nA Bud - Gal\nF Tri - Alb");
    game.process().unwrap();
    game.submit(GERMANY, "A Tyr S A Mun - Boh\nA Mun - Boh\nF Den - Swe");
    let before = game.clone();
    let report = game.process().unwrap().clone();
    let scene = Scene::report(&before, &report);
    assert!(scene.units.iter().any(|u| u.dislodged), "Bohemia is dislodged");
    let svg = renderer(&before).overlay(&scene);
    assert_eq!(count(&svg, r#"class="dislodged""#), 1);

    // The retreat phase shows the dislodged unit beside the attacker, with
    // its possible retreats.
    assert_eq!(game.phase.kind, PhaseKind::Retreat);
    let pending = Scene::pending(&game, [AUSTRIA]);
    assert_eq!(pending.retreat_options.len(), 1);
    let svg = renderer(&game).overlay(&pending);
    assert!(svg.contains(r#"class="unit retreating""#));
    assert!(svg.contains(r#"class="retreat-option""#));

    game.submit(AUSTRIA, "A Boh R Sil");
    let pending = Scene::pending(&game, [AUSTRIA]);
    assert!(pending.retreat_options.is_empty());
    let svg = renderer(&game).overlay(&pending);
    assert!(svg.contains(r#"class="retreat""#));

    game.process().unwrap();
    assert_eq!(game.phase.kind, PhaseKind::Adjustment);
    game.submit(GERMANY, "Build A Ber");
    let svg = renderer(&game).overlay(&Scene::pending(&game, [GERMANY]));
    assert!(svg.contains(r#"class="build""#));
    assert!(svg.contains(r#"class="unit built""#));
}

#[test]
fn a_base_map_is_kept_and_drawn_on() {
    let game = Game::standard();
    let base = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1600 1400"><path id="PAR" d="M0,0"/></svg>"#;
    let r = Renderer::new(game.shared_map(), Some(base.into()), Style::default());
    let svg = r.svg(&Scene::position(&game));
    assert!(
        svg.starts_with(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1600 1400"><path data-territory="PAR" id="PAR" d="M0,0"/>"#
        )
    );
    assert!(svg.contains(r#"<g id="dork-overlay""#));
    assert!(svg.trim_end().ends_with("</svg>"));
    assert!(r.positions_svg().contains(r#"id="dork-positions""#));
}

/// The standard variant's own picture: every province has a shape, every
/// supply center a marker, and the units drawn in it are taken out.
#[test]
fn the_standard_map_picture() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../variants/standard");
    let Some(path) = find_map_svg(&dir) else {
        return; // No picture in the folder: the schematic is used.
    };
    let game = Game::standard();
    let r = Renderer::from_folder(game.shared_map(), &dir).unwrap();
    let report = r.art_report().unwrap();
    assert_eq!(report.error, None, "{}", path.display());
    let map = game.map();
    let provinces: Vec<String> = map
        .province_ids()
        .map(|p| r.layout().key(p).unwrap().to_string())
        .collect();
    let missing: Vec<&String> = provinces.iter().filter(|k| !report.shapes.contains(k)).collect();
    assert!(missing.is_empty(), "provinces without a shape: {missing:?}");
    let centers: Vec<String> = map
        .supply_centers()
        .map(|p| r.layout().key(p).unwrap().to_string())
        .collect();
    // Home centers have two markers (a plain one and a coloured one on top).
    let mut found = report.centers.clone();
    found.dedup();
    let mut expected = centers.clone();
    expected.sort();
    assert_eq!(found, expected);
    assert_eq!(report.unmatched_centers, 0);
    assert_eq!(report.removed_units, 22);

    let svg = r.svg(&Scene::position(&game));
    assert!(svg.contains(r#"[data-sc="PAR"]"#));
    assert!(!svg.contains(r#"id="A""#) && !svg.contains(r#"id="F""#));
}

#[test]
fn provinces_take_the_colour_of_whoever_moved_in() {
    let mut game = Game::standard();
    game.submit(FRANCE, "A Par - Bur");
    game.process().unwrap();
    let svg = renderer(&game).overlay(&Scene::position(&game));
    // France's colour #99c1f1, lightened.
    let rule = |key: &str| format!(r#"path[data-territory="{key}"]"#);
    let style = svg.split("<style>").nth(1).unwrap().split("</style>").next().unwrap();
    assert!(style.contains(&rule("BUR")), "{style}");
    assert!(style.contains(&rule("PAR")), "home centers too");
    assert!(!style.contains(&rule("PIC")), "nobody has been to Picardy");
    assert!(!style.contains(&rule("MAO")), "seas are not coloured");
    let bur = style.split(&rule("BUR")).nth(1).unwrap();
    assert!(bur.split('}').next().unwrap().contains("fill:#c7ddf7"), "{bur}");
}

/// standard2 has positions worked out from its picture (`dork positions`):
/// all on the picture, and different for each coast.
#[test]
fn standard2_positions_are_on_its_picture() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../variants/standard2");
    let Ok(map) = dorkplomacy_render::load_variant(&dir) else {
        return;
    };
    let defs = &map.definition().territories;
    for (key, t) in defs {
        let p = t.pos.unwrap_or_else(|| panic!("{key} has no position"));
        assert!(
            (0.0..=610.0).contains(&p.x) && (0.0..=560.0).contains(&p.y),
            "{key}: {p:?}"
        );
    }
    for (a, b) in [("SPA/nc", "SPA/sc"), ("BUL/ec", "BUL/sc"), ("StP/nc", "StP/sc")] {
        assert_ne!(defs[a].pos, defs[b].pos, "{a} and {b}");
    }
}
