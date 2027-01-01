//! The order options offered to interfaces must agree with what the game
//! accepts as text.

use dorkplomacy_engine::game::PhaseKind;
use dorkplomacy_engine::map::standard::*;
use dorkplomacy_engine::options::{MovementOptions, PhaseOptions};
use dorkplomacy_engine::{Game, Power};

/// Every order the options describe, as text.
fn option_orders(o: &MovementOptions) -> Vec<String> {
    let u = &o.unit;
    let mut orders = vec![format!("{u} H")];
    for m in &o.moves {
        // Moves that need a convoy may also be written without saying so.
        if m.land || m.convoy {
            orders.push(format!("{u} - {}", m.to));
        }
        if m.convoy {
            orders.push(format!("{u} - {} via convoy", m.to));
        }
    }
    for t in &o.support_hold {
        orders.push(format!("{u} S {t}"));
    }
    for (dest, units) in &o.support_move {
        for t in units {
            orders.push(format!("{u} S {t} - {dest}"));
        }
    }
    for (dest, armies) in &o.convoy {
        for a in armies {
            orders.push(format!("{u} C {a} - {dest}"));
        }
    }
    orders
}

fn movement(game: &Game, power: Power) -> Vec<MovementOptions> {
    match game.options(power) {
        PhaseOptions::Movement { units } => units,
        other => panic!("expected movement options, got {other:?}"),
    }
}

/// Every option is accepted when submitted on its own.
fn all_options_accepted(game: &Game) -> usize {
    let mut checked = 0;
    for power in game.map().powers() {
        for unit in movement(game, power) {
            for order in option_orders(&unit) {
                let mut g = game.clone();
                let s = g.submit(power, &order);
                assert!(s.errors.is_empty(), "offered but rejected: {order}: {:?}", s.errors);
                checked += 1;
            }
        }
    }
    checked
}

/// Tries every move and every support to move for `power`'s units, and
/// checks that what is accepted is exactly what is offered.
fn nothing_missing(game: &Game, power: Power) {
    let map = game.map();
    let places: Vec<String> = map
        .definition()
        .territories
        .keys()
        .map(|k| map.display(map.location(k).unwrap()))
        .collect();
    let provinces: Vec<String> = map.province_ids().map(|p| map.abbr(p).to_string()).collect();
    let others: Vec<String> = game
        .units
        .values()
        .map(|u| format!("{} {}", u.unit_type, map.display(u.location)))
        .collect();
    for unit in movement(game, power) {
        let offered = option_orders(&unit);
        // Armies ignore coasts, so only try those for fleets.
        let army = unit.unit.starts_with('A');
        let mut tried: Vec<String> = places
            .iter()
            .filter(|p| !army || !p.contains('/'))
            .map(|p| format!("{} - {p}", unit.unit))
            .collect();
        for other in &others {
            for dest in &provinces {
                tried.push(format!("{} S {other} - {dest}", unit.unit));
            }
            tried.push(format!("{} S {other}", unit.unit));
        }
        for order in tried {
            let mut g = game.clone();
            if g.submit(power, &order).errors.is_empty() && !offered.contains(&order) {
                // Allowed: supporting an army that only fleets not on the
                // board could convoy there.
                let parts: Vec<&str> = order.split(' ').collect();
                let far_army = matches!(parts.as_slice(), [_, _, "S", "A", from, "-", to]
                    if !map.army_adjacent(map.lookup(from).unwrap(), map.lookup(to).unwrap()));
                assert!(far_army, "accepted but not offered: {order}");
            }
        }
    }
}

#[test]
fn opening_options() {
    let game = Game::standard();
    let n = all_options_accepted(&game);
    assert!(n > 200, "{n}");
    nothing_missing(&game, FRANCE);
    nothing_missing(&game, RUSSIA);

    let france = movement(&game, FRANCE);
    let par = france.iter().find(|u| u.unit == "A Par").unwrap();
    let mut moves: Vec<&str> = par.moves.iter().map(|m| m.to.as_str()).collect();
    moves.sort();
    assert_eq!(moves, ["Bre", "Bur", "Gas", "Pic"]);
    assert_eq!(par.support_hold, ["F Bre"]);
    assert_eq!(par.support_move["Bur"], ["A Mar", "A Mun"]);
    // No fleets at sea yet, so no far-away armies to support.
    let bre = france.iter().find(|u| u.unit == "F Bre").unwrap();
    assert_eq!(bre.support_move["Gas"], ["A Mar", "A Par"]);
    assert!(par.convoy.is_empty());

    // Fleets name the coast where there are several.
    let russia = movement(&game, RUSSIA);
    let sev = russia.iter().find(|u| u.unit == "F Sev").unwrap();
    assert!(sev.moves.iter().any(|m| m.to == "Rum"));
    let mar = france.iter().find(|u| u.unit == "A Mar").unwrap();
    assert!(mar.moves.iter().any(|m| m.to == "Spa" && m.land));
    assert!(!bre.moves.iter().any(|m| m.to.starts_with("Spa")));
}

#[test]
fn convoy_options() {
    let mut game = Game::standard();
    game.submit(ENGLAND, "F Lon - Nth\nA Lvp - Yor\nF Edi - Nwg");
    game.submit(FRANCE, "F Bre - Mao\nA Par - Pic");
    game.process().unwrap();
    assert_eq!(game.phase.kind, PhaseKind::Movement);
    all_options_accepted(&game);
    nothing_missing(&game, ENGLAND);

    let england = movement(&game, ENGLAND);
    let nth = england.iter().find(|u| u.unit == "F Nth").unwrap();
    assert!(nth.convoy["Nwy"].contains(&"A Yor".to_string()));
    assert!(nth.convoy.contains_key("Bel"));
    // North Sea and Norwegian Sea together reach further.
    assert!(nth.convoy["Cly"].contains(&"A Yor".to_string()));
    // Picardy borders only the Channel, which has no fleet.
    assert!(!nth.convoy.values().flatten().any(|a| a == "A Pic"));
    let yor = england.iter().find(|u| u.unit == "A Yor").unwrap();
    let nwy = yor.moves.iter().find(|m| m.to == "Nwy").unwrap();
    assert!(!nwy.land && nwy.convoy);
    let lon = yor.moves.iter().find(|m| m.to == "Lon").unwrap();
    assert!(lon.land && lon.convoy, "through the North Sea as well");
    let wal = yor.moves.iter().find(|m| m.to == "Wal").unwrap();
    assert!(wal.land && !wal.convoy, "the Channel has no fleet");
    // Armies can't be convoyed by a fleet on a coast.
    let mao = movement(&game, FRANCE).into_iter().find(|u| u.unit == "F Mao").unwrap();
    assert!(mao.convoy.is_empty(), "no French army touches the Mid-Atlantic");
}

#[test]
fn retreat_and_adjustment_options() {
    let mut game = Game::standard();
    game.submit(GERMANY, "A Mun - Tyr\nA Ber - Mun\nF Kie - Den");
    game.submit(AUSTRIA, "A Vie - Boh\nA Bud - Gal\nF Tri - Alb");
    game.process().unwrap();
    game.submit(GERMANY, "A Tyr S A Mun - Boh\nA Mun - Boh\nF Den - Swe");
    game.process().unwrap();
    assert_eq!(game.phase.kind, PhaseKind::Retreat);

    let PhaseOptions::Retreat { units } = game.options(AUSTRIA) else {
        panic!()
    };
    assert_eq!(units.len(), 1);
    assert_eq!(units[0].unit, "A Boh");
    assert!(units[0].retreats.contains(&"Sil".to_string()));
    assert!(
        !units[0].retreats.contains(&"Mun".to_string()),
        "where the attacker came from"
    );
    for to in &units[0].retreats {
        assert!(game.clone().submit(AUSTRIA, &format!("A Boh R {to}")).errors.is_empty());
    }
    let PhaseOptions::Retreat { units } = game.options(GERMANY) else {
        panic!()
    };
    assert!(units.is_empty());

    game.submit(AUSTRIA, "A Boh R Sil");
    game.process().unwrap();
    assert_eq!(game.phase.kind, PhaseKind::Adjustment);
    let PhaseOptions::Adjustment {
        builds,
        disbands,
        sites,
        ..
    } = game.options(GERMANY)
    else {
        panic!()
    };
    // Sweden gained, nothing lost.
    assert_eq!((builds, disbands), (1, 0));
    assert_eq!(sites.len(), 3);
    let kiel = sites.iter().find(|s| s.province == "Kie").unwrap();
    assert_eq!(kiel.units, ["A Kie", "F Kie"]);
    let ber = sites.iter().find(|s| s.province == "Ber").unwrap();
    assert_eq!(ber.units, ["A Ber", "F Ber"]);
    for site in &sites {
        for u in &site.units {
            assert!(
                game.clone().submit(GERMANY, &format!("Build {u}")).errors.is_empty(),
                "{u}"
            );
        }
    }
}

#[test]
fn split_coast_builds() {
    let mut game = Game::standard();
    game.submit(RUSSIA, "F StP/sc - Bot");
    game.process().unwrap();
    game.submit(RUSSIA, "F Bot - Swe");
    game.process().unwrap();
    assert_eq!(game.phase.kind, PhaseKind::Adjustment);
    let PhaseOptions::Adjustment { builds, sites, .. } = game.options(RUSSIA) else {
        panic!()
    };
    assert_eq!(builds, 1);
    let stp = sites.iter().find(|s| s.province == "StP").unwrap();
    assert_eq!(stp.units, ["A StP", "F StP/nc", "F StP/sc"]);
}
