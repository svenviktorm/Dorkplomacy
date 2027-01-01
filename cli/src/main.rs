//! `dork`: run a Diplomacy game stored in a JSON file from the command line.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use dorkplomacy_engine::map::ProvinceId;
use dorkplomacy_engine::variant::{Position, VariantFile};
use dorkplomacy_engine::{Game, Map, PhaseReport};
use dorkplomacy_render::{Renderer, Scene};

const USAGE: &str = "\
usage:
  dork new <game.json> [variant]           start a new game (standard map by default);
                                           a variant is a folder or its variant.json
  dork variant <variant>                   check a variant and summarise it
  dork positions <variant folder>          work out where units stand from the folder's map
                                           picture and write them into its variant.json (_pos)
  dork show <game.json>                    show the board and who still has to order
  dork orders <game.json> <power> [file]   submit a power's orders (from file or stdin),
                                           replacing what it submitted before
  dork process <game.json>                 adjudicate the current phase
  dork history <game.json>                 show the results of all past phases
  dork render <game.json> [orders.txt] [options]
                                           draw the board as SVG with the orders submitted,
                                           or with the orders in the file (- for stdin)
      -o <out.svg>       where to write (default: the game file with .svg)
      --map <folder>     variant folder with map.svg / render.json
                         (default: variants/<variant name>, if it exists)
      --results          adjudicate the orders and draw how they went
      --positions        mark every territory position, to line up a new map.svg";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[&str]) -> Result<(), String> {
    match args {
        ["new", path] => {
            if std::path::Path::new(path).exists() {
                return Err(format!("{path} already exists"));
            }
            let game = Game::standard();
            save(path, &game)?;
            print!("{}", game.describe());
        }
        ["new", path, variant] => {
            if std::path::Path::new(path).exists() {
                return Err(format!("{path} already exists"));
            }
            let game = Game::new(Arc::new(load_variant(variant)?));
            save(path, &game)?;
            print!("{}", game.describe());
        }
        ["variant", variant] => {
            let map = load_variant(variant)?;
            println!(
                "{}: {} provinces, {} supply centers, {} to win",
                map.name(),
                map.province_ids().count(),
                map.supply_centers().count(),
                map.victory_centers()
            );
            let names = |ids: Vec<ProvinceId>| -> String {
                ids.iter()
                    .map(|&p| map.province(p).name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let mut rules = vec![format!("starts in {}", map.start_year())];
            if !map.victory_requires().is_empty() {
                rules.push(format!(
                    "the winner must own {}",
                    names(map.victory_requires().to_vec())
                ));
            }
            if map.build_anywhere() {
                rules.push("builds on any owned supply center".to_string());
            }
            let immobile: Vec<ProvinceId> = map.province_ids().filter(|&p| map.province(p).immobile).collect();
            if !immobile.is_empty() {
                rules.push(format!("the unit starting in {} can't move", names(immobile)));
            }
            let spheres = map
                .province_ids()
                .filter(|&p| map.province(p).influence.is_some())
                .count();
            if spheres > 0 {
                rules.push(format!("{spheres} territories in a power's sphere"));
            }
            println!("  {}", rules.join("; "));
            let width = map
                .powers()
                .map(|p| map.power_name(p).chars().count())
                .max()
                .unwrap_or(0);
            for power in map.powers() {
                let units: Vec<String> = map
                    .starting_units()
                    .iter()
                    .filter(|u| u.0 == power)
                    .map(|u| format!("{} {}", u.1, map.display(u.2)))
                    .collect();
                let neutral = if map.is_neutral(power) {
                    " (neutral: always hold)"
                } else {
                    ""
                };
                println!("  {:width$} {}{neutral}", map.power_name(power), units.join(", "));
            }
            let dir = Path::new(variant);
            if dir.is_dir() {
                print_art(dir, Arc::new(map))?;
            }
        }
        ["show", path] => {
            let game = load(path)?;
            print!("{}", game.describe());
            for power in game.map().powers().filter(|&p| game.has_orders_to_give(p)) {
                let orders = game.orders_of(power);
                let name = game.power_name(power);
                if orders.is_empty() {
                    println!("{name}: no orders yet");
                } else {
                    println!("{name}: {} order(s) in", orders.len());
                }
            }
        }
        ["orders", path, power, rest @ ..] => {
            let mut game = load(path)?;
            let power = game
                .map()
                .find_power(power)
                .ok_or_else(|| format!("unknown power {power}"))?;
            let text = match rest {
                [] | ["-"] => {
                    let mut s = String::new();
                    std::io::stdin().read_to_string(&mut s).map_err(|e| e.to_string())?;
                    s
                }
                [file] => std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?,
                _ => return Err(USAGE.into()),
            };
            let submission = game.submit(power, &text);
            save(path, &game)?;
            for a in &submission.accepted {
                println!("  ok     {}", a.order);
            }
            for e in &submission.errors {
                println!("  ERROR  line {}: {}: {}", e.line, e.text, e.message);
            }
        }
        ["process", path] => {
            let mut game = load(path)?;
            let report = game.process().map_err(|e| e.to_string())?.clone();
            save(path, &game)?;
            print_report(&game, &report);
            println!();
            print!("{}", game.describe());
        }
        ["render", path, rest @ ..] => render(path, rest)?,
        ["positions", folder] => positions(Path::new(folder))?,
        ["history", path] => {
            let game = load(path)?;
            for report in &game.history {
                print_report(&game, report);
                println!();
            }
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn print_report(game: &Game, report: &PhaseReport) {
    println!("Results of {}:", report.phase);
    let mut power = None;
    for r in &report.results {
        if power != Some(r.power) {
            println!("  {}", game.power_name(r.power));
            power = Some(r.power);
        }
        println!("    {:28} {}", r.order, r.result);
    }
}

/// What was found in a variant folder's map picture.
fn print_art(dir: &Path, map: Arc<Map>) -> Result<(), String> {
    let Some(svg) = dorkplomacy_render::find_map_svg(dir) else {
        println!("map picture: none (a schematic map is drawn)");
        return Ok(());
    };
    let renderer = Renderer::from_folder(Arc::clone(&map), dir)?;
    let report = renderer.art_report().expect("the folder has a picture");
    println!("map picture: {}", svg.display());
    if let Some(e) = &report.error {
        println!("  can't read it ({e}); it is used as it is, without clickable provinces or coloured centers");
        return Ok(());
    }
    let layout = renderer.layout();
    let keys = |ids: Vec<_>| -> Vec<String> {
        ids.into_iter()
            .filter_map(|p| layout.key(p))
            .map(String::from)
            .collect()
    };
    let no_shape: Vec<String> = keys(map.province_ids().collect())
        .into_iter()
        .filter(|k| !report.shapes.contains(k))
        .collect();
    let no_marker: Vec<String> = keys(map.supply_centers().collect())
        .into_iter()
        .filter(|k| !report.centers.contains(k))
        .collect();
    let list = |v: &[String]| if v.is_empty() { "none".to_string() } else { v.join(" ") };
    println!(
        "  {} of {} provinces have a shape; missing: {}",
        map.province_ids().count() - no_shape.len(),
        map.province_ids().count(),
        list(&no_shape)
    );
    println!(
        "  {} of {} supply centers have a marker; missing: {}",
        map.supply_centers().count() - no_marker.len(),
        map.supply_centers().count(),
        list(&no_marker)
    );
    if report.unmatched_centers > 0 {
        println!(
            "  {} supply-center marker(s) are not inside any province",
            report.unmatched_centers
        );
    }
    if report.removed_units > 0 {
        println!(
            "  {} unit picture(s) removed (units are drawn from the game)",
            report.removed_units
        );
    }
    Ok(())
}

/// Sets each territory's `_pos` from the variant folder's map picture.
fn positions(dir: &Path) -> Result<(), String> {
    let file = dir.join(dorkplomacy_render::VARIANT_JSON);
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut def: VariantFile = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let map = Arc::new(Map::from_definition(def.clone()).map_err(|e| format!("{}: {e}", file.display()))?);
    let svg_path =
        dorkplomacy_render::find_map_svg(dir).ok_or_else(|| format!("{}: no .svg map picture", dir.display()))?;
    let svg = std::fs::read_to_string(&svg_path).map_err(|e| format!("{}: {e}", svg_path.display()))?;
    let radius = Renderer::from_folder(Arc::clone(&map), dir)?.style().unit_radius;
    let places = dorkplomacy_render::place_units(&map, &svg, radius)?;
    let mut kept = Vec::new();
    for (key, t) in &mut def.territories {
        match places.get(key) {
            Some(p) => t.pos = Some(Position { x: p.x, y: p.y }),
            None => kept.push(key.clone()),
        }
    }
    let out = serde_json::to_string_pretty(&def).map_err(|e| e.to_string())? + "\n";
    std::fs::write(&file, out).map_err(|e| format!("{}: {e}", file.display()))?;
    println!(
        "{}: placed {} of {} territories from {}",
        file.display(),
        def.territories.len() - kept.len(),
        def.territories.len(),
        svg_path.display()
    );
    if !kept.is_empty() {
        println!("  no shape found, position left as it was: {}", kept.join(" "));
    }
    Ok(())
}

fn load_variant(path: &str) -> Result<Map, String> {
    dorkplomacy_render::load_variant(Path::new(path))
}

fn render(path: &str, args: &[&str]) -> Result<(), String> {
    let mut orders_file = None;
    let mut out = None;
    let mut art = None;
    let (mut results, mut positions) = (false, false);
    let mut args = args.iter();
    while let Some(&arg) = args.next() {
        match arg {
            "-o" => out = Some(PathBuf::from(*args.next().ok_or(USAGE)?)),
            "--map" => art = Some(PathBuf::from(*args.next().ok_or(USAGE)?)),
            "--results" => results = true,
            "--positions" => positions = true,
            _ if orders_file.is_none() && (arg == "-" || !arg.starts_with('-')) => orders_file = Some(arg),
            _ => return Err(USAGE.into()),
        }
    }
    let game = load(path)?;
    let art = art.or_else(|| {
        let guess = Path::new("variants").join(game.map().name().to_lowercase().replace(' ', "_"));
        guess.is_dir().then_some(guess)
    });
    let renderer = match &art {
        Some(dir) => Renderer::from_folder(game.shared_map(), dir)?,
        None => Renderer::new(game.shared_map(), None, Default::default()),
    };
    let text = match orders_file {
        None => None,
        Some("-") => {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s).map_err(|e| e.to_string())?;
            Some(s)
        }
        Some(file) => Some(std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?),
    };
    let svg = if positions {
        renderer.positions_svg()
    } else {
        let (scene, errors) = match (&text, results) {
            (Some(text), true) => {
                let (scene, errors, report) = Scene::adjudicated(&game, text).map_err(|e| e.to_string())?;
                print_report(&game, &report);
                (scene, errors)
            }
            (Some(text), false) => Scene::with_orders(&game, text),
            (None, true) => {
                let text = submitted_orders(&game);
                let (scene, errors, report) = Scene::adjudicated(&game, &text).map_err(|e| e.to_string())?;
                print_report(&game, &report);
                (scene, errors)
            }
            (None, false) => (Scene::pending(&game, game.map().powers()), Vec::new()),
        };
        for e in &errors {
            println!("  ERROR  line {}: {}: {}", e.line, e.text, e.message);
        }
        renderer.svg(&scene)
    };
    let out = out.unwrap_or_else(|| Path::new(path).with_extension("svg"));
    std::fs::write(&out, svg).map_err(|e| format!("{}: {e}", out.display()))?;
    match art {
        Some(dir) => println!("wrote {} (map from {})", out.display(), dir.display()),
        None => println!(
            "wrote {} (schematic map: no variant folder found, use --map)",
            out.display()
        ),
    }
    Ok(())
}

/// Every power's submitted orders, labelled so they can be read back.
fn submitted_orders(game: &Game) -> String {
    let mut text = String::new();
    for power in game.map().powers() {
        text += &format!("{}:\n", game.map().power(power).key);
        for order in game.orders_of(power) {
            text += &order;
            text.push('\n');
        }
    }
    text
}

fn load(path: &str) -> Result<Game, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))
}

fn save(path: &str, game: &Game) -> Result<(), String> {
    let text = serde_json::to_string_pretty(game).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("{path}: {e}"))
}
