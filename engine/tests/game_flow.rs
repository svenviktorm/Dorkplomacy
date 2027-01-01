//! Playing through whole turns via the text interface.

use dorkplomacy_engine::game::PhaseKind;
use dorkplomacy_engine::map::standard::*;
use dorkplomacy_engine::{Game, Map, Season};

#[test]
fn first_year_with_builds() {
    let mut g = Game::standard();

    let s = g.submit(FRANCE, "A Par - Bur\nA Mar - Spa\nF Bre - Mid-Atlantic Ocean");
    assert!(s.errors.is_empty(), "{s:#?}");
    let s = g.submit(GERMANY, "A Mun - Ruh; F Kie - Den; A Ber - Kie");
    assert!(s.errors.is_empty(), "{s:#?}");
    g.process().unwrap();
    assert_eq!((g.phase.season, g.phase.kind), (Season::Fall, PhaseKind::Movement));

    g.submit(FRANCE, "A Bur - Bel\nF Mao - Por\nA Spa H");
    g.submit(GERMANY, "A Ruh - Hol\nF Den H\nA Kie H");
    g.process().unwrap();

    assert_eq!((g.phase.year, g.phase.season), (1901, Season::Winter));
    assert_eq!(g.center_count(FRANCE), 6);
    assert_eq!(g.center_count(GERMANY), 5);
    assert_eq!(g.adjustment(FRANCE), 3);
    assert_eq!(g.adjustment(GERMANY), 2);

    let s = g.submit(FRANCE, "Build A Par\nBuild F Bre\nBuild A Mar");
    assert!(s.errors.is_empty(), "{s:#?}");
    // Kiel is occupied, so only one German build is possible.
    let s = g.submit(GERMANY, "Build A Ber\nBuild F Kie");
    assert_eq!(s.errors.len(), 1, "{s:#?}");
    g.process().unwrap();

    assert_eq!(
        (g.phase.year, g.phase.season, g.phase.kind),
        (1902, Season::Spring, PhaseKind::Movement)
    );
    assert_eq!(g.unit_count(FRANCE), 6);
    assert_eq!(g.unit_count(GERMANY), 4);
    assert_eq!(g.history.len(), 3);
}

#[test]
fn resubmitting_replaces_earlier_orders() {
    let mut g = Game::standard();
    g.submit(FRANCE, "A Par - Bur\nA Mar - Spa");
    assert_eq!(g.orders_of(FRANCE), vec!["A Mar - Spa", "A Par - Bur"]);
    g.submit(FRANCE, "A Par - Pic");
    assert_eq!(g.orders_of(FRANCE), vec!["A Par - Pic"]);
}

#[test]
fn amending_replaces_only_the_units_ordered() {
    let mut g = Game::standard();
    g.amend(FRANCE, "A Par - Bur\nA Mar - Spa");
    let s = g.amend(FRANCE, "A Par - Pic\nF Bre - Mao");
    assert!(s.errors.is_empty(), "{s:#?}");
    assert_eq!(g.orders_of(FRANCE), ["F Bre - Mao", "A Mar - Spa", "A Par - Pic"]);
    let s = g.amend(FRANCE, "A Mar H\nA Mar - Bur");
    assert_eq!(s.errors.len(), 1, "two orders for one unit in one go: {s:#?}");
    assert_eq!(g.unordered_units(FRANCE), Vec::<String>::new());

    assert_eq!(
        g.remove_order(FRANCE, Map::standard().lookup("Par").unwrap())
            .as_deref(),
        Some("A Par - Pic")
    );
    assert_eq!(
        g.remove_order(GERMANY, Map::standard().lookup("Mar").unwrap()),
        None,
        "not Germany's"
    );
    assert_eq!(g.orders_of(FRANCE), ["F Bre - Mao", "A Mar H"]);
    assert_eq!(g.unordered_units(FRANCE), ["A Par"]);
    g.clear_orders(FRANCE);
    assert_eq!(g.unordered_units(FRANCE).len(), 3);
}

#[test]
fn amending_builds_replaces_the_build_in_that_province() {
    let mut g = Game::standard();
    g.submit(FRANCE, "A Mar - Spa\nF Bre - Mao");
    g.process().unwrap();
    g.submit(FRANCE, "F Mao - Por");
    g.process().unwrap();
    assert_eq!(g.adjustment(FRANCE), 2);
    g.amend(FRANCE, "Build A Mar\nBuild F Bre");
    let s = g.amend(FRANCE, "Build F Mar");
    assert!(s.errors.is_empty(), "{s:#?}");
    assert_eq!(g.orders_of(FRANCE), ["Build F Bre", "Build F Mar"]);
    let s = g.amend(FRANCE, "Waive");
    assert_eq!(s.errors.len(), 1, "both builds are used: {s:#?}");
    assert!(g.remove_order(FRANCE, Map::standard().lookup("Bre").unwrap()).is_some());
    assert!(g.amend(FRANCE, "Waive").errors.is_empty());
}

#[test]
fn players_get_useful_errors() {
    let mut g = Game::standard();
    let s = g.submit(
        ENGLAND,
        "F Lon - Nth
         A Par - Bur
         F Edi - Yorkshire Pudding
         A Lvp - Mos
         F Lon H
         Germany: A Ber - Kie",
    );
    let messages: Vec<&str> = s.errors.iter().map(|e| e.message.as_str()).collect();
    assert_eq!(
        messages,
        vec![
            "the unit in Paris belongs to France",
            "unknown province \"Yorkshire Pudding\"",
            "Lvp is not next to Moscow",
            "F Lon already has an order",
            "you are England, not Germany",
        ]
    );
    assert_eq!(s.accepted.len(), 1);
}

#[test]
fn retreat_phase_round_trip() {
    let mut g = Game::standard();
    g.submit(ITALY, "A Ven - Tyr");
    g.submit(GERMANY, "A Mun - Boh");
    g.submit(AUSTRIA, "A Bud - Gal");
    g.process().unwrap();

    // Fall: Italy, supported by Germany, dislodges the army in Vienna.
    g.submit(ITALY, "A Tyr - Vie");
    g.submit(GERMANY, "A Boh S A Tyr - Vie");
    g.submit(AUSTRIA, "A Vie H");
    g.process().unwrap();
    assert_eq!((g.phase.season, g.phase.kind), (Season::Fall, PhaseKind::Retreat));
    let vie = g.map().lookup("vie").unwrap();
    // Boh, Gal and Tri are occupied, and Tyr is where the attack came from.
    assert_eq!(g.dislodged[&vie].options.len(), 1);

    let s = g.submit(AUSTRIA, "A Vie - Tyr");
    assert_eq!(s.errors[0].message, "cannot retreat to Tyr; possible: Bud");
    let s = g.submit(AUSTRIA, "A Vie R Bud");
    assert!(s.errors.is_empty(), "{s:#?}");
    g.process().unwrap();

    // Austria lost Vienna and must disband; it orders nothing.
    assert_eq!(g.phase.kind, PhaseKind::Adjustment);
    assert_eq!(g.adjustment(AUSTRIA), -1);
    assert_eq!(g.adjustment(ITALY), 1);
    g.submit(ITALY, "Build A Ven");
    g.process().unwrap();
    let report = g.history.last().unwrap();
    assert!(
        report
            .results
            .iter()
            .any(|r| r.result == "disbanded (civil disorder)" && r.power == AUSTRIA)
    );
    assert_eq!(g.unit_count(AUSTRIA), 2);
    assert_eq!(g.unit_count(ITALY), 4);
}

/// Saves and reloads a game, checking nothing is lost.
fn round_trip(g: &Game) -> Game {
    let json = serde_json::to_string_pretty(g).unwrap();
    let back: Game = serde_json::from_str(&json).unwrap();
    assert_eq!(back.describe(), g.describe());
    assert_eq!(back.history, g.history);
    assert_eq!(back.dislodged, g.dislodged);
    for p in g.map().powers() {
        assert_eq!(back.orders_of(p), g.orders_of(p));
    }
    back
}

#[test]
fn saved_games_keep_everything() {
    let mut g = Game::standard();
    g.submit(ITALY, "A Ven - Tyr");
    g.submit(GERMANY, "A Mun - Boh");
    g.submit(AUSTRIA, "A Bud - Gal");
    let mut g = round_trip(&g);
    g.process().unwrap();
    g.submit(ITALY, "A Tyr - Vie");
    g.submit(GERMANY, "A Boh S A Tyr - Vie");
    g.submit(FRANCE, "A Mar - Spa\nF Bre - Mao\nA Par - Bur");
    g.submit(ENGLAND, "A Lvp - Bel via convoy");
    let mut g = round_trip(&g);
    g.process().unwrap();
    assert_eq!(g.phase.kind, PhaseKind::Retreat);
    g.submit(AUSTRIA, "A Vie R Bud");
    let mut g = round_trip(&g);
    g.process().unwrap();
    g.submit(ITALY, "Build A Ven");
    round_trip(&g);

    let json = serde_json::to_value(&g).unwrap();
    assert_eq!(json["units"]["FRA"], serde_json::json!(["A Bur", "F Mao", "A Spa"]));
    assert_eq!(json["orders"]["ITA"], serde_json::json!(["Build A Ven"]));
}

#[test]
fn provinces_stay_coloured_by_whoever_moved_in_last() {
    let mut g = Game::standard();
    let p = |name: &str| g.map().lookup(name).unwrap();
    let (par, bur, pic, mao) = (p("par"), p("bur"), p("pic"), p("mao"));
    assert_eq!(g.control.get(&par), Some(&FRANCE), "home centers start controlled");
    assert_eq!(g.control.get(&bur), None);

    g.submit(FRANCE, "A Par - Bur\nF Bre - Mao");
    g.process().unwrap();
    assert_eq!(g.control.get(&bur), Some(&FRANCE), "moving in takes control at once");
    assert_eq!(g.control.get(&par), Some(&FRANCE), "leaving doesn't give it up");
    assert_eq!(g.control.get(&mao), None, "seas are never controlled");

    g.submit(FRANCE, "A Bur - Pic");
    g.submit(GERMANY, "A Mun - Bur");
    g.process().unwrap();
    assert_eq!(g.control.get(&pic), Some(&FRANCE));
    assert_eq!(g.control.get(&bur), Some(&GERMANY), "until someone else moves in");

    let json = serde_json::to_string(&g).unwrap();
    let back: Game = serde_json::from_str(&json).unwrap();
    assert_eq!(back.control, g.control);
}

#[test]
fn a_position_can_be_set_up_by_hand() {
    use dorkplomacy_engine::{Phase, Unit, UnitType};
    use std::collections::BTreeMap;

    let mut g = Game::standard();
    let map = g.shared_map();
    let at = |s: &str| map.location(s).unwrap();
    let unit = |power, unit_type, s: &str| Unit {
        power,
        unit_type,
        location: at(s),
    };
    g.submit(FRANCE, "A Par - Bur");
    g.process().unwrap();
    let fall = Phase {
        year: 1903,
        season: Season::Fall,
        kind: PhaseKind::Movement,
    };
    let centers = BTreeMap::from([(at("par").province, GERMANY)]);

    // Units have to be able to stand where they are put.
    let army_at_sea = [unit(FRANCE, UnitType::Army, "nth")];
    assert!(g.set_position(fall, army_at_sea, centers.clone()).is_err());
    let no_coast = [unit(FRANCE, UnitType::Fleet, "spa")];
    assert!(g.set_position(fall, no_coast, centers.clone()).is_err());
    let two = [
        unit(FRANCE, UnitType::Army, "bur"),
        unit(GERMANY, UnitType::Army, "bur"),
    ];
    assert!(g.set_position(fall, two, centers.clone()).is_err());
    let retreat = Phase {
        kind: PhaseKind::Retreat,
        ..fall
    };
    assert!(g.set_position(retreat, [], centers.clone()).is_err());

    g.submit(FRANCE, "A Bur - Mun");
    let units = [
        unit(FRANCE, UnitType::Fleet, "spa/sc"),
        unit(GERMANY, UnitType::Army, "par"),
    ];
    g.set_position(fall, units, centers).unwrap();
    assert_eq!(g.phase, fall);
    assert_eq!(g.units.len(), 2);
    assert_eq!(g.center_count(GERMANY), 1);
    assert_eq!(g.center_count(FRANCE), 0);
    assert!(g.orders_of(FRANCE).is_empty(), "orders are dropped");
    assert_eq!(g.history.len(), 1, "the history is kept");
    assert_eq!(g.control.get(&at("par").province), Some(&GERMANY));

    // And it plays on from there.
    g.submit(GERMANY, "A Par - Bre");
    g.process().unwrap();
    assert_eq!(g.center_count(GERMANY), 2);
    // Germany owns no home center to build in, so winter is skipped.
    assert_eq!((g.phase.season, g.phase.year), (Season::Spring, 1904));
}
