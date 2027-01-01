//! The optional variant rules: neutral units, building anywhere, a unit
//! that can't move, a required center to win, another start year and land
//! owned at the start.

use std::sync::Arc;

use dorkplomacy_engine::map::{Location, ProvinceId};
use dorkplomacy_engine::{Game, Map, Phase, PhaseKind, Power, Season, Unit, UnitType};

/// ```text
///   NOR ---- WES ---- MID ---- EAS
///     \       |      /  |  \    |
///      `------+-----'   |   `- SOU
///             |         |      /
///             `------- CAP ---'
/// ```
/// Northland starts with two armies but one center. Southland's army in its
/// capital can't move. A neutral army holds the middle; the east lies in
/// Southland's sphere.
const RULES: &str = r#"{
  "variant_name": "Rules",
  "start_year": 1454,
  "build_anywhere": true,
  "victory_centers": 3,
  "victory_requires": ["CAP"],
  "powers": {
    "N": { "name": "Northland", "home_supply_centers": ["NOR"], "starting_units": ["A NOR", "A WES"] },
    "S": { "name": "Southland", "home_supply_centers": ["SOU", "CAP"], "starting_units": ["A SOU", "A CAP"] },
    "X": { "name": "Neutral", "neutral": true, "home_supply_centers": [], "starting_units": ["A MID"] }
  },
  "territories": {
    "NOR": { "type": "land", "supply_center": true, "adjacent": { "WES": "army", "MID": "army" } },
    "WES": { "type": "land", "owner": "N", "name": "West", "adjacent": { "NOR": "army", "MID": "army", "CAP": "army" } },
    "MID": { "type": "land", "supply_center": true, "name": "Middle",
             "adjacent": { "NOR": "army", "WES": "army", "EAS": "army", "CAP": "army", "SOU": "army" } },
    "EAS": { "type": "land", "supply_center": true, "influence": "S", "name": "East",
             "adjacent": { "MID": "army", "SOU": "army" } },
    "CAP": { "type": "land", "supply_center": true, "immobile": true, "name": "Capital",
             "adjacent": { "WES": "army", "MID": "army", "SOU": "army" } },
    "SOU": { "type": "land", "supply_center": true, "name": "South",
             "adjacent": { "MID": "army", "EAS": "army", "CAP": "army" } }
  }
}"#;

fn map() -> Arc<Map> {
    Arc::new(Map::from_json(RULES).unwrap())
}

struct Setup {
    game: Game,
    n: Power,
    s: Power,
    x: Power,
}

fn setup() -> Setup {
    let game = Game::new(map());
    let power = |name| game.map().find_power(name).unwrap();
    let (n, s, x) = (power("Northland"), power("Southland"), power("Neutral"));
    Setup { game, n, s, x }
}

fn p(g: &Game, name: &str) -> ProvinceId {
    g.map().lookup(name).unwrap()
}

fn army(power: Power, at: ProvinceId) -> Unit {
    Unit {
        power,
        unit_type: UnitType::Army,
        location: Location::new(at),
    }
}

fn result_of(g: &Game, order: &str) -> String {
    let report = g.history.last().unwrap();
    let r = report.results.iter().find(|r| r.order == order);
    r.unwrap_or_else(|| panic!("no result for {order}: {report:#?}"))
        .result
        .clone()
}

#[test]
fn the_variant_loads_with_its_rules() {
    let Setup { game: g, n, s, x } = setup();
    let map = g.map();
    assert_eq!(g.phase.year, 1454);
    assert!(map.build_anywhere());
    assert_eq!(map.victory_requires(), [p(&g, "cap")]);
    assert!(map.is_neutral(x) && !map.is_neutral(n));
    assert_eq!(map.playable_powers().collect::<Vec<_>>(), [n, s]);
    assert_eq!(map.province(p(&g, "east")).influence, Some(s));
    // West isn't a center but is Northland's from the start.
    assert_eq!(g.control.get(&p(&g, "wes")), Some(&n));
    assert!(!g.centers.contains_key(&p(&g, "wes")));
    // The neutral army stands in Middle, which nobody owns.
    assert!(!g.centers.contains_key(&p(&g, "mid")));
    assert_eq!(g.immobile.iter().copied().collect::<Vec<_>>(), [p(&g, "cap")]);
    assert!(!g.has_orders_to_give(x));
    assert_eq!(g.adjustment(x), 0);
}

#[test]
fn bad_rules_are_reported() {
    let text = RULES
        .replace(
            r#""home_supply_centers": [], "starting_units": ["A MID"]"#,
            r#""home_supply_centers": ["MID"], "starting_units": ["A MID"]"#,
        )
        .replace(r#""victory_requires": ["CAP"]"#, r#""victory_requires": ["WES"]"#)
        .replace(r#""influence": "S""#, r#""influence": "X""#);
    let problems = Map::from_json(&text).unwrap_err().problems;
    assert_eq!(
        problems,
        [
            "X: a neutral power can't have home supply centers",
            "EAS: influence X is a neutral power",
            "victory_requires: WES is not a supply center",
        ]
    );
}

#[test]
fn neutral_units_hold_and_take_no_orders() {
    let Setup { mut game, n, .. } = setup();
    let g = &mut game;
    let sub = g.submit(n, "A Mid - Eas");
    assert!(sub.errors[0].message.contains("nobody orders it"), "{sub:#?}");
    let sub = g.submit_as_master("Neutral: A Mid H");
    assert_eq!(sub.errors.len(), 1, "{sub:#?}");
    // Supporting a neutral unit to hold is fine; supporting it to move isn't.
    assert!(g.submit(n, "A Wes S A Mid").errors.is_empty());
    let sub = g.submit(n, "A Wes S A Mid - Nor");
    assert!(sub.errors[0].message.contains("only holds"), "{sub:#?}");

    g.submit(n, "A Nor - Mid");
    g.process().unwrap();
    assert_eq!(result_of(g, "A Mid H"), "holds");
    assert_eq!(result_of(g, "A Nor - Mid"), "bounced");
}

#[test]
fn dislodged_neutral_units_are_disbanded_and_never_own_centers() {
    let Setup { mut game, n, s, x } = setup();
    let g = &mut game;
    // A year in which the neutral army keeps Middle: nobody gets it.
    g.process().unwrap();
    g.process().unwrap();
    assert_eq!(g.phase.season, Season::Winter);
    assert!(!g.centers.contains_key(&p(g, "mid")));
    assert_eq!(g.center_count(x), 0);
    // Northland disbands the army farther from its center (West).
    g.process().unwrap();
    assert_eq!(g.unit_count(n), 1);

    // Spring 1455: Northland dislodges it; there is no retreat phase.
    let sub = g.submit(n, "A Nor - Mid");
    assert!(sub.errors.is_empty(), "{sub:#?}");
    assert!(g.submit(s, "A Sou S A Nor - Mid").errors.is_empty());
    g.process().unwrap();
    assert_eq!(result_of(g, "A Mid H"), "holds, dislodged");
    assert_eq!(result_of(g, "A Mid D"), "disbanded (neutral units don't retreat)");
    assert_eq!((g.phase.season, g.phase.kind), (Season::Fall, PhaseKind::Movement));
    assert_eq!(g.unit_count(x), 0);
}

#[test]
fn a_power_with_more_units_than_centers_disbands_in_the_first_winter() {
    let Setup { mut game, n, .. } = setup();
    let g = &mut game;
    g.process().unwrap();
    g.process().unwrap();
    assert_eq!((g.phase.year, g.phase.season), (1454, Season::Winter));
    assert_eq!(g.adjustment(n), -1);
    assert!(g.has_orders_to_give(n));
    g.process().unwrap();
    assert_eq!(g.unit_count(n), 1);
    assert_eq!(g.phase.year, 1455);
}

#[test]
fn powers_build_on_any_center_they_own() {
    let Setup { mut game, n, s, .. } = setup();
    let g = &mut game;
    let (nor, mid, eas, sou) = (p(g, "nor"), p(g, "mid"), p(g, "eas"), p(g, "sou"));
    let centers = [(nor, n), (mid, n), (eas, n), (sou, s)].into_iter().collect();
    let phase = Phase {
        year: 1460,
        season: Season::Winter,
        kind: PhaseKind::Adjustment,
    };
    g.set_position(phase, [army(n, nor), army(s, sou)], centers).unwrap();
    assert_eq!(g.adjustment(n), 2);
    assert_eq!(g.build_sites(n), [eas, mid]);
    let sub = g.submit(n, "Build A Wes");
    assert_eq!(sub.errors[0].message, "West is not a supply center");
    let sub = g.submit(n, "Build A Sou");
    assert_eq!(sub.errors[0].message, "Northland does not control South");
    let sub = g.submit(n, "Build A Mid\nBuild A East");
    assert!(sub.errors.is_empty(), "{sub:#?}");
    g.process().unwrap();
    assert_eq!(g.unit_count(n), 3);
}

#[test]
fn the_immobile_unit_can_support_but_not_move_until_dislodged() {
    let Setup { mut game, n, s, .. } = setup();
    let g = &mut game;
    let sub = g.submit(s, "A Cap - Wes");
    assert!(sub.errors[0].message.contains("can't move"), "{sub:#?}");
    let sub = g.submit(s, "A Sou S A Cap - Mid");
    assert!(sub.errors[0].message.contains("can't move"), "{sub:#?}");
    assert!(g.submit(s, "A Cap S A Sou - Mid").errors.is_empty());
    let options = format!("{:?}", g.options(s));
    assert!(!options.contains(r#"to: "Wes""#), "{options}");

    // Northland takes the capital with a supported attack; the unit there
    // retreats and can move from then on.
    let (wes, mid, cap, sou, eas) = (p(g, "wes"), p(g, "mid"), p(g, "cap"), p(g, "sou"), p(g, "eas"));
    let units = [army(n, wes), army(n, mid), army(s, cap), army(s, sou)];
    let phase = Phase {
        year: 1455,
        season: Season::Spring,
        kind: PhaseKind::Movement,
    };
    let centers = g.centers.clone();
    g.set_position(phase, units, centers).unwrap();
    assert_eq!(
        g.immobile.len(),
        1,
        "the unit stayed where it was, so it still can't move"
    );
    g.submit(n, "A Mid - Cap\nA Wes S A Mid - Cap");
    g.submit(s, "A Sou - Eas");
    g.process().unwrap();
    assert!(g.immobile.is_empty());
    assert_eq!(g.phase.kind, PhaseKind::Retreat);
    assert!(g.submit(s, "A Cap - Sou").errors.is_empty());
    g.process().unwrap();
    assert_eq!(g.units[&sou].power, s);
    let sub = g.submit(s, "A Sou - Mid\nA Eas H");
    assert!(sub.errors.is_empty(), "{sub:#?}");
    // Northland's army in the capital moves freely.
    assert!(g.submit(n, "A Cap - Wes").errors.is_empty());
    assert!(g.units.contains_key(&eas));
}

#[test]
fn winning_needs_the_required_center() {
    let Setup { mut game, n, s, .. } = setup();
    let g = &mut game;
    let (nor, mid, eas, cap, sou) = (p(g, "nor"), p(g, "mid"), p(g, "eas"), p(g, "cap"), p(g, "sou"));
    let fall = Phase {
        year: 1460,
        season: Season::Fall,
        kind: PhaseKind::Movement,
    };
    // Three centers but not the capital: no winner.
    let units = [army(n, nor), army(n, mid), army(n, eas), army(s, cap)];
    g.set_position(fall, units, Default::default()).unwrap();
    g.process().unwrap();
    assert_eq!(g.center_count(n), 3);
    assert_eq!(g.winner, None);

    // With the capital as well, Northland wins.
    let units = [army(n, nor), army(n, mid), army(n, cap), army(s, sou)];
    g.set_position(fall, units, Default::default()).unwrap();
    g.process().unwrap();
    assert_eq!(g.winner, Some(n));
}

#[test]
fn saved_games_keep_which_units_cannot_move() {
    let Setup { game, .. } = setup();
    let text = serde_json::to_string(&game).unwrap();
    assert!(text.contains(r#""immobile":["Cap"]"#), "{text}");
    let mut again: Game = serde_json::from_str(&text).unwrap();
    assert_eq!(again.immobile, game.immobile);
    assert_eq!(again.phase.year, 1454);
    assert_eq!(again.control, game.control);

    // Freed: the empty list is kept, not worked out again from the map.
    again.immobile.clear();
    let text = serde_json::to_string(&again).unwrap();
    assert!(text.contains(r#""immobile":[]"#), "{text}");
    let loaded: Game = serde_json::from_str(&text).unwrap();
    assert!(loaded.immobile.is_empty());

    // Maps without immobile units don't save the field.
    let standard = serde_json::to_string(&Game::standard()).unwrap();
    assert!(!standard.contains("immobile"));
}
