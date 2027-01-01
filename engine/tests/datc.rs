//! Test cases from the Diplomacy Adjudicator Test Cases (DATC) by Lucas
//! Kruijswijk, numbered as in that document. Where the DATC offers options,
//! the expectations follow its preferred choices (and the Szykman rule for
//! convoy paradoxes).
//!
//! Orders the DATC calls illegal are rejected when submitted, so those units
//! hold; such tests also check the rejection.

use std::collections::BTreeMap;

use dorkplomacy_engine::game::{PhaseKind, Season};
use dorkplomacy_engine::map::Map;
use dorkplomacy_engine::map::standard::*;
use dorkplomacy_engine::{Game, Phase, Power, Submission, Unit, UnitType};

/// Sets up a spring movement phase with the given units, written as
/// "England: F Lon, A Yor" lines. Supply centers are as at the start.
fn game(units: &str) -> Game {
    let mut g = Game::with_position(
        Map::standard(),
        Phase {
            year: 1901,
            season: Season::Spring,
            kind: PhaseKind::Movement,
        },
        parse_units(units),
        Map::standard().initial_centers().clone(),
    );
    g.history.clear();
    g
}

fn parse_units(text: &str) -> BTreeMap<dorkplomacy_engine::map::ProvinceId, Unit> {
    let map = Map::standard();
    let mut units = BTreeMap::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (power, list) = line.split_once(':').unwrap();
        let power = map.find_power(power).unwrap();
        for unit in list.split(',').map(str::trim) {
            let (t, at) = unit.split_once(' ').unwrap();
            let unit_type = if t == "A" { UnitType::Army } else { UnitType::Fleet };
            let location = map
                .location(&at.to_lowercase())
                .unwrap_or_else(|| panic!("bad location {at}"));
            units.insert(
                location.province,
                Unit {
                    power,
                    unit_type,
                    location,
                },
            );
        }
    }
    units
}

/// Submits orders (with power labels) and processes the phase.
fn run(g: &mut Game, orders: &str) -> Submission {
    let submission = g.submit_as_master(orders);
    g.process().unwrap();
    submission
}

/// Checks the results of the last processed phase. Each expectation is a
/// unit ("F Nth") and its result ("moves", "bounced, dislodged", ...).
#[track_caller]
fn expect(g: &Game, expected: &[(&str, &str)]) {
    let report = g.history.last().unwrap();
    for (unit, result) in expected {
        let found = report
            .results
            .iter()
            .find(|r| r.order == *unit || r.order.starts_with(&format!("{unit} ")))
            .unwrap_or_else(|| panic!("no result for {unit} in {report:#?}"));
        assert_eq!(&found.result, result, "{} in {report:#?}", found.order);
    }
}

#[track_caller]
fn rejected(s: &Submission, order: &str) {
    assert!(
        s.errors
            .iter()
            .any(|e| e.text == order || e.text.ends_with(&format!(": {order}"))),
        "expected \"{order}\" to be rejected, got {s:#?}"
    );
}

#[track_caller]
fn all_accepted(s: &Submission) {
    assert!(s.errors.is_empty(), "{:#?}", s.errors);
}

#[track_caller]
fn unit_at(g: &Game, power: Power, unit: &str) {
    let expected = parse_units(&format!("{}: {unit}", Map::standard().power_name(power)));
    let (p, u) = expected.into_iter().next().unwrap();
    assert_eq!(g.units.get(&p), Some(&u), "{unit} in {:#?}", g.units);
}

fn retreat_options(g: &Game, at: &str) -> Vec<String> {
    let map = Map::standard();
    let p = map.lookup(at).unwrap();
    g.dislodged[&p].options.iter().map(|&l| map.display(l)).collect()
}

// ----- 6.A Basic checks --------------------------------------------------

#[test]
fn a01_moving_to_an_area_that_is_not_a_neighbour() {
    let mut g = game("England: F Nth");
    let s = run(&mut g, "England: F Nth - Pic");
    rejected(&s, "F Nth - Pic");
    expect(&g, &[("F Nth", "NMR")]);
}

#[test]
fn a02_move_army_to_sea() {
    let mut g = game("England: A Lvp");
    rejected(&run(&mut g, "England: A Lvp - Iri"), "A Lvp - Iri");
}

#[test]
fn a03_move_fleet_to_land() {
    let mut g = game("Germany: F Kie");
    rejected(&run(&mut g, "Germany: F Kie - Mun"), "F Kie - Mun");
}

#[test]
fn a04_move_to_own_sector() {
    let mut g = game("Germany: F Kie");
    rejected(&run(&mut g, "Germany: F Kie - Kie"), "F Kie - Kie");
}

#[test]
fn a05_move_to_own_sector_with_convoy() {
    let mut g = game("England: F Nth, A Yor, A Lvp\nGermany: F Lon, A Wal");
    let s = run(
        &mut g,
        "England: F Nth C A Yor - Yor; A Yor - Yor; A Lvp S A Yor - Yor
         Germany: F Lon - Yor; A Wal S F Lon - Yor",
    );
    rejected(&s, "F Nth C A Yor - Yor");
    rejected(&s, "A Yor - Yor");
    rejected(&s, "A Lvp S A Yor - Yor");
    expect(&g, &[("F Lon", "moves"), ("A Yor", "NMR, dislodged")]);
}

#[test]
fn a06_ordering_a_unit_of_another_country() {
    let mut g = game("England: F Lon");
    rejected(&run(&mut g, "Germany: F Lon - Nth"), "Germany: F Lon - Nth");
    expect(&g, &[("F Lon", "NMR")]);
}

#[test]
fn a07_only_armies_can_be_convoyed() {
    let mut g = game("England: F Lon, F Nth");
    let s = run(&mut g, "England: F Lon - Bel; F Nth C F Lon - Bel");
    rejected(&s, "F Lon - Bel");
    rejected(&s, "F Nth C F Lon - Bel");
}

#[test]
fn a08_support_to_hold_yourself_is_not_possible() {
    let mut g = game("Italy: A Ven, A Tyr\nAustria: F Tri");
    let s = run(
        &mut g,
        "Italy: A Ven - Tri; A Tyr S A Ven - Tri\nAustria: F Tri S F Tri",
    );
    rejected(&s, "F Tri S F Tri");
    expect(&g, &[("A Ven", "moves"), ("F Tri", "NMR, dislodged")]);
}

#[test]
fn a09_fleets_must_follow_coast_if_not_on_sea() {
    let mut g = game("Italy: F Rom");
    rejected(&run(&mut g, "Italy: F Rom - Ven"), "F Rom - Ven");
}

#[test]
fn a10_support_on_unreachable_destination_not_possible() {
    let mut g = game("Austria: A Ven\nItaly: F Rom, A Apu");
    let s = run(&mut g, "Austria: A Ven H\nItaly: F Rom S A Apu - Ven; A Apu - Ven");
    rejected(&s, "F Rom S A Apu - Ven");
    expect(&g, &[("A Apu", "bounced"), ("A Ven", "ok")]);
}

#[test]
fn a11_simple_bounce() {
    let mut g = game("Austria: A Vie\nItaly: A Ven");
    run(&mut g, "Austria: A Vie - Tyr\nItaly: A Ven - Tyr");
    expect(&g, &[("A Vie", "bounced"), ("A Ven", "bounced")]);
}

#[test]
fn a12_bounce_of_three_units() {
    let mut g = game("Austria: A Vie\nGermany: A Mun\nItaly: A Ven");
    run(&mut g, "A Vie - Tyr\nA Mun - Tyr\nA Ven - Tyr");
    expect(&g, &[("A Vie", "bounced"), ("A Mun", "bounced"), ("A Ven", "bounced")]);
}

// ----- 6.B Coastal issues ------------------------------------------------

#[test]
fn b01_moving_with_unspecified_coast_when_coast_is_necessary() {
    let mut g = game("France: F Por");
    rejected(&run(&mut g, "France: F Por - Spa"), "F Por - Spa");
}

#[test]
fn b02_moving_with_unspecified_coast_when_coast_is_not_necessary() {
    let mut g = game("France: F Gas");
    run(&mut g, "France: F Gas - Spa");
    unit_at(&g, FRANCE, "F Spa/nc");
}

#[test]
fn b03_moving_with_wrong_coast_when_coast_is_not_necessary() {
    let mut g = game("France: F Gas");
    rejected(&run(&mut g, "France: F Gas - Spa/sc"), "F Gas - Spa/sc");
    unit_at(&g, FRANCE, "F Gas");
}

#[test]
fn b04_support_to_unreachable_coast_allowed() {
    let mut g = game("France: F Gas, F Mar\nItaly: F Wes");
    let s = run(
        &mut g,
        "France: F Gas - Spa/nc; F Mar S F Gas - Spa\nItaly: F Wes - Spa/sc",
    );
    all_accepted(&s);
    unit_at(&g, FRANCE, "F Spa/nc");
}

#[test]
fn b05_support_from_unreachable_coast_not_allowed() {
    let mut g = game("France: F Mar, F Spa/nc\nItaly: F Lyo");
    let s = run(&mut g, "France: F Mar - Lyo; F Spa/nc S F Mar - Lyo\nItaly: F Lyo H");
    rejected(&s, "F Spa/nc S F Mar - Lyo");
    expect(&g, &[("F Mar", "bounced"), ("F Lyo", "ok")]);
}

#[test]
fn b06_support_can_be_cut_with_other_coast() {
    let mut g = game("England: F Iri, F Nao\nFrance: F Spa/nc, F Mao\nItaly: F Lyo");
    let s = run(
        &mut g,
        "England: F Iri S F Nao - Mao; F Nao - Mao
         France: F Spa/nc S F Mao; F Mao H
         Italy: F Lyo - Spa/sc",
    );
    all_accepted(&s);
    expect(
        &g,
        &[("F Spa/nc", "cut"), ("F Nao", "moves"), ("F Mao", "ok, dislodged")],
    );
}

#[test]
fn b07_supporting_with_unspecified_coast() {
    let mut g = game("France: F Por, F Mao\nItaly: F Lyo, F Wes");
    let s = run(
        &mut g,
        "France: F Por S F Mao - Spa; F Mao - Spa/nc
         Italy: F Lyo - Spa/sc; F Wes S F Lyo - Spa/sc",
    );
    all_accepted(&s);
    expect(&g, &[("F Mao", "bounced"), ("F Lyo", "bounced")]);
}

#[test]
fn b08_supporting_with_unspecified_coast_when_only_one_coast_is_possible() {
    let mut g = game("France: F Por, F Gas\nItaly: F Lyo, F Wes");
    let s = run(
        &mut g,
        "France: F Por S F Gas - Spa; F Gas - Spa
         Italy: F Lyo - Spa/sc; F Wes S F Lyo - Spa/sc",
    );
    all_accepted(&s);
    expect(&g, &[("F Gas", "bounced"), ("F Lyo", "bounced")]);
}

#[test]
fn b10_unit_ordered_with_wrong_coast() {
    let mut g = game("France: F Spa/sc");
    all_accepted(&run(&mut g, "France: F Spa/nc - Lyo"));
    unit_at(&g, FRANCE, "F Lyo");
}

#[test]
fn b11_coast_can_not_be_ordered_to_change() {
    let mut g = game("France: F Spa/nc");
    rejected(&run(&mut g, "France: F Spa/sc - Lyo"), "F Spa/sc - Lyo");
    unit_at(&g, FRANCE, "F Spa/nc");
}

#[test]
fn b12_army_movement_with_coastal_specification() {
    let mut g = game("France: A Gas");
    all_accepted(&run(&mut g, "France: A Gas - Spa/nc"));
    unit_at(&g, FRANCE, "A Spa");
}

#[test]
fn b13_coastal_crawl_not_allowed() {
    let mut g = game("Turkey: F Bul/sc, F Con");
    run(&mut g, "Turkey: F Bul/sc - Con; F Con - Bul/ec");
    expect(&g, &[("F Bul/sc", "bounced"), ("F Con", "bounced")]);
}

#[test]
fn b14_building_with_unspecified_coast() {
    let mut g = Game::standard();
    g.units.remove(&Map::standard().lookup("stp").unwrap());
    g.phase = Phase {
        year: 1901,
        season: Season::Winter,
        kind: PhaseKind::Adjustment,
    };
    rejected(&g.submit(RUSSIA, "Build F StP"), "Build F StP");
}

// ----- 6.C Circular movement ---------------------------------------------

#[test]
fn c01_three_army_circular_movement() {
    let mut g = game("Turkey: F Ank, A Con, A Smy");
    run(&mut g, "F Ank - Con; A Con - Smy; A Smy - Ank");
    expect(&g, &[("F Ank", "moves"), ("A Con", "moves"), ("A Smy", "moves")]);
}

#[test]
fn c02_three_army_circular_movement_with_support() {
    let mut g = game("Turkey: F Ank, A Con, A Smy, A Bul");
    run(&mut g, "F Ank - Con; A Con - Smy; A Smy - Ank; A Bul S F Ank - Con");
    expect(&g, &[("F Ank", "moves"), ("A Con", "moves"), ("A Smy", "moves")]);
}

#[test]
fn c03_a_disrupted_three_army_circular_movement() {
    let mut g = game("Turkey: F Ank, A Con, A Smy, A Bul");
    run(&mut g, "F Ank - Con; A Con - Smy; A Smy - Ank; A Bul - Con");
    expect(
        &g,
        &[
            ("F Ank", "bounced"),
            ("A Con", "bounced"),
            ("A Smy", "bounced"),
            ("A Bul", "bounced"),
        ],
    );
}

#[test]
fn c04_a_circular_movement_with_attacked_convoy() {
    let mut g = game("Austria: A Tri, A Ser\nTurkey: A Bul, F Aeg, F Ion, F Adr\nItaly: F Nap");
    let s = run(
        &mut g,
        "Austria: A Tri - Ser; A Ser - Bul
         Turkey: A Bul - Tri; F Aeg C A Bul - Tri; F Ion C A Bul - Tri; F Adr C A Bul - Tri
         Italy: F Nap - Ion",
    );
    all_accepted(&s);
    expect(
        &g,
        &[
            ("A Tri", "moves"),
            ("A Ser", "moves"),
            ("A Bul", "moves"),
            ("F Nap", "bounced"),
        ],
    );
}

#[test]
fn c05_a_disrupted_circular_movement_due_to_dislodged_convoy() {
    let mut g = game("Austria: A Tri, A Ser\nTurkey: A Bul, F Aeg, F Ion, F Adr\nItaly: F Nap, F Tun");
    run(
        &mut g,
        "Austria: A Tri - Ser; A Ser - Bul
         Turkey: A Bul - Tri; F Aeg C A Bul - Tri; F Ion C A Bul - Tri; F Adr C A Bul - Tri
         Italy: F Nap - Ion; F Tun S F Nap - Ion",
    );
    expect(
        &g,
        &[
            ("A Tri", "bounced"),
            ("A Ser", "bounced"),
            ("A Bul", "no convoy"),
            ("F Nap", "moves"),
            ("F Ion", "ok, dislodged"),
        ],
    );
}

#[test]
fn c06_two_armies_with_two_convoys() {
    let mut g = game("England: F Nth, A Lon\nFrance: F Eng, A Bel");
    run(
        &mut g,
        "F Nth C A Lon - Bel; A Lon - Bel\nF Eng C A Bel - Lon; A Bel - Lon",
    );
    expect(&g, &[("A Lon", "moves"), ("A Bel", "moves")]);
}

#[test]
fn c07_disrupted_unit_swap() {
    let mut g = game("England: F Nth, A Lon\nFrance: F Eng, A Bel, A Bur");
    run(
        &mut g,
        "F Nth C A Lon - Bel; A Lon - Bel\nF Eng C A Bel - Lon; A Bel - Lon; A Bur - Bel",
    );
    expect(&g, &[("A Lon", "bounced"), ("A Bel", "bounced"), ("A Bur", "bounced")]);
}

// ----- 6.D Supports and dislodges ----------------------------------------

#[test]
fn d01_supported_hold_can_prevent_dislodgement() {
    let mut g = game("Austria: F Adr, A Tri\nItaly: A Ven, A Tyr");
    run(&mut g, "F Adr S A Tri - Ven; A Tri - Ven\nA Ven H; A Tyr S A Ven");
    expect(&g, &[("A Tri", "bounced"), ("A Ven", "ok")]);
}

#[test]
fn d02_a_move_cuts_support_on_hold() {
    let mut g = game("Austria: F Adr, A Tri, A Vie\nItaly: A Ven, A Tyr");
    run(
        &mut g,
        "F Adr S A Tri - Ven; A Tri - Ven; A Vie - Tyr\nA Ven H; A Tyr S A Ven",
    );
    expect(&g, &[("A Tri", "moves"), ("A Tyr", "cut"), ("A Ven", "ok, dislodged")]);
}

#[test]
fn d03_a_move_cuts_support_on_move() {
    let mut g = game("Austria: F Adr, A Tri\nItaly: A Ven, F Ion");
    run(&mut g, "F Adr S A Tri - Ven; A Tri - Ven\nA Ven H; F Ion - Adr");
    expect(&g, &[("F Adr", "cut"), ("A Tri", "bounced"), ("A Ven", "ok")]);
}

#[test]
fn d04_support_to_hold_on_unit_supporting_a_hold_allowed() {
    let mut g = game("Germany: A Ber, F Kie\nRussia: F Bal, A Pru");
    run(&mut g, "A Ber S F Kie; F Kie S A Ber\nF Bal S A Pru - Ber; A Pru - Ber");
    expect(&g, &[("A Pru", "bounced"), ("A Ber", "cut")]);
}

#[test]
fn d05_support_to_hold_on_unit_supporting_a_move_allowed() {
    let mut g = game("Germany: A Ber, F Kie, A Mun\nRussia: F Bal, A Pru");
    run(
        &mut g,
        "A Ber S A Mun - Sil; F Kie S A Ber; A Mun - Sil\nF Bal S A Pru - Ber; A Pru - Ber",
    );
    expect(&g, &[("A Pru", "bounced"), ("A Ber", "cut"), ("A Mun", "moves")]);
}

#[test]
fn d06_support_to_hold_on_convoying_unit_allowed() {
    let mut g = game("Germany: A Ber, F Bal, F Pru\nRussia: F Lvn, F Bot");
    run(
        &mut g,
        "A Ber - Swe; F Bal C A Ber - Swe; F Pru S F Bal\nF Lvn - Bal; F Bot S F Lvn - Bal",
    );
    expect(&g, &[("A Ber", "moves"), ("F Bal", "ok"), ("F Lvn", "bounced")]);
}

#[test]
fn d07_support_to_hold_on_moving_unit_not_allowed() {
    let mut g = game("Germany: F Bal, F Pru\nRussia: F Lvn, F Bot, A Fin");
    run(
        &mut g,
        "F Bal - Swe; F Pru S F Bal\nF Lvn - Bal; F Bot S F Lvn - Bal; A Fin - Swe",
    );
    expect(
        &g,
        &[("F Pru", "void"), ("F Lvn", "moves"), ("F Bal", "bounced, dislodged")],
    );
}

#[test]
fn d08_failed_convoy_can_not_receive_hold_support() {
    let mut g = game("Austria: F Ion, A Ser, A Alb\nTurkey: A Gre, A Bul");
    run(
        &mut g,
        "F Ion H; A Ser S A Alb - Gre; A Alb - Gre\nA Gre - Nap; A Bul S A Gre",
    );
    expect(
        &g,
        &[("A Gre", "no convoy, dislodged"), ("A Bul", "void"), ("A Alb", "moves")],
    );
}

#[test]
fn d09_support_to_move_on_holding_unit_not_allowed() {
    let mut g = game("Italy: A Ven, A Tyr\nAustria: A Alb, A Tri");
    run(&mut g, "A Ven - Tri; A Tyr S A Ven - Tri\nA Alb S A Tri - Ser; A Tri H");
    expect(&g, &[("A Alb", "void"), ("A Tri", "ok, dislodged")]);
}

#[test]
fn d10_self_dislodgment_prohibited() {
    let mut g = game("Germany: A Ber, F Kie, A Mun");
    run(&mut g, "A Ber H; F Kie - Ber; A Mun S F Kie - Ber");
    expect(&g, &[("F Kie", "bounced"), ("A Ber", "ok")]);
}

#[test]
fn d11_no_self_dislodgment_of_returning_unit() {
    let mut g = game("Germany: A Ber, F Kie, A Mun\nRussia: A War");
    run(&mut g, "A Ber - Pru; F Kie - Ber; A Mun S F Kie - Ber\nA War - Pru");
    expect(&g, &[("A Ber", "bounced"), ("F Kie", "bounced"), ("A War", "bounced")]);
}

#[test]
fn d12_supporting_a_foreign_unit_to_dislodge_own_unit_prohibited() {
    let mut g = game("Austria: F Tri, A Vie\nItaly: A Ven");
    run(&mut g, "F Tri H; A Vie S A Ven - Tri\nA Ven - Tri");
    expect(&g, &[("A Ven", "bounced"), ("F Tri", "ok")]);
}

#[test]
fn d13_supporting_a_foreign_unit_to_dislodge_a_returning_own_unit_prohibited() {
    let mut g = game("Austria: F Tri, A Vie\nItaly: A Ven, F Apu");
    run(&mut g, "F Tri - Adr; A Vie S A Ven - Tri\nA Ven - Tri; F Apu - Adr");
    expect(&g, &[("F Tri", "bounced"), ("A Ven", "bounced"), ("F Apu", "bounced")]);
}

#[test]
fn d14_supporting_a_foreign_unit_is_not_enough_to_prevent_dislodgement() {
    let mut g = game("Austria: F Tri, A Vie\nItaly: A Ven, A Tyr, F Adr");
    run(
        &mut g,
        "F Tri H; A Vie S A Ven - Tri\nA Ven - Tri; A Tyr S A Ven - Tri; F Adr S A Ven - Tri",
    );
    expect(&g, &[("A Ven", "moves"), ("F Tri", "ok, dislodged")]);
}

#[test]
fn d15_defender_can_not_cut_support_for_attack_on_itself() {
    let mut g = game("Russia: F Con, F Bla\nTurkey: F Ank");
    run(&mut g, "F Con S F Bla - Ank; F Bla - Ank\nF Ank - Con");
    expect(
        &g,
        &[("F Con", "ok"), ("F Bla", "moves"), ("F Ank", "bounced, dislodged")],
    );
}

#[test]
fn d16_convoying_a_unit_dislodging_a_unit_of_same_power_is_allowed() {
    let mut g = game("England: A Lon, F Nth\nFrance: F Eng, A Bel");
    run(&mut g, "A Lon H; F Nth C A Bel - Lon\nF Eng S A Bel - Lon; A Bel - Lon");
    expect(&g, &[("A Bel", "moves"), ("A Lon", "ok, dislodged")]);
}

#[test]
fn d17_dislodgement_cuts_supports() {
    let mut g = game("Russia: F Con, F Bla\nTurkey: F Ank, A Smy, A Arm");
    run(
        &mut g,
        "F Con S F Bla - Ank; F Bla - Ank\nF Ank - Con; A Smy S F Ank - Con; A Arm - Ank",
    );
    expect(
        &g,
        &[
            ("F Con", "cut, dislodged"),
            ("F Bla", "bounced"),
            ("F Ank", "moves"),
            ("A Arm", "bounced"),
        ],
    );
}

#[test]
fn d18_a_surviving_unit_will_sustain_support() {
    let mut g = game("Russia: F Con, F Bla, A Bul\nTurkey: F Ank, A Smy, A Arm");
    run(
        &mut g,
        "F Con S F Bla - Ank; F Bla - Ank; A Bul S F Con\nF Ank - Con; A Smy S F Ank - Con; A Arm - Ank",
    );
    expect(
        &g,
        &[
            ("F Bla", "moves"),
            ("F Ank", "bounced, dislodged"),
            ("A Arm", "bounced"),
        ],
    );
}

#[test]
fn d19_even_when_surviving_is_in_alternative_way() {
    let mut g = game("Russia: F Con, F Bla, A Smy\nTurkey: F Ank");
    run(
        &mut g,
        "F Con S F Bla - Ank; F Bla - Ank; A Smy S F Ank - Con\nF Ank - Con",
    );
    expect(&g, &[("F Bla", "moves"), ("F Ank", "bounced, dislodged")]);
}

#[test]
fn d20_unit_can_not_cut_support_of_its_own_country() {
    let mut g = game("England: F Lon, F Nth, A Yor\nFrance: F Eng");
    run(&mut g, "F Lon S F Nth - Eng; F Nth - Eng; A Yor - Lon\nF Eng H");
    expect(
        &g,
        &[("F Nth", "moves"), ("F Eng", "ok, dislodged"), ("A Yor", "bounced")],
    );
}

#[test]
fn d21_dislodging_does_not_cancel_a_support_cut() {
    let mut g = game("Austria: F Tri\nItaly: A Ven, A Tyr\nGermany: A Mun\nRussia: A Sil, A Ber");
    run(
        &mut g,
        "F Tri H\nA Ven - Tri; A Tyr S A Ven - Tri\nA Mun - Tyr\nA Sil - Mun; A Ber S A Sil - Mun",
    );
    expect(
        &g,
        &[
            ("A Ven", "bounced"),
            ("A Tyr", "cut"),
            ("A Mun", "bounced, dislodged"),
            ("A Sil", "moves"),
        ],
    );
}

#[test]
fn d22_impossible_fleet_move_can_not_be_supported() {
    let mut g = game("Germany: F Kie, A Bur\nRussia: A Mun, A Ber");
    let s = run(
        &mut g,
        "F Kie - Mun; A Bur S F Kie - Mun\nA Mun - Kie; A Ber S A Mun - Kie",
    );
    rejected(&s, "F Kie - Mun");
    rejected(&s, "A Bur S F Kie - Mun");
    expect(&g, &[("A Mun", "moves"), ("F Kie", "NMR, dislodged")]);
}

#[test]
fn d23_impossible_coast_move_can_not_be_supported() {
    let mut g = game("Italy: F Lyo, F Wes\nFrance: F Spa/nc, F Mar");
    let s = run(
        &mut g,
        "F Lyo - Spa/sc; F Wes S F Lyo - Spa/sc\nF Spa/nc - Lyo; F Mar S F Spa/nc - Lyo",
    );
    rejected(&s, "F Spa/nc - Lyo");
    rejected(&s, "F Mar S F Spa/nc - Lyo");
    expect(&g, &[("F Lyo", "moves"), ("F Spa/nc", "NMR, dislodged")]);
}

#[test]
fn d24_impossible_army_move_can_not_be_supported() {
    let mut g = game("France: A Mar, F Spa/sc\nItaly: F Lyo\nTurkey: F Tys, F Wes");
    let s = run(
        &mut g,
        "A Mar - Lyo; F Spa/sc S A Mar - Lyo\nF Lyo H\nF Tys S F Wes - Lyo; F Wes - Lyo",
    );
    rejected(&s, "A Mar - Lyo");
    rejected(&s, "F Spa/sc S A Mar - Lyo");
    expect(&g, &[("F Wes", "moves"), ("F Lyo", "ok, dislodged")]);
}

#[test]
fn d25_failing_hold_support_can_be_supported() {
    let mut g = game("Germany: A Ber, F Kie\nRussia: F Bal, A Pru");
    run(&mut g, "A Ber S A Pru; F Kie S A Ber\nF Bal S A Pru - Ber; A Pru - Ber");
    expect(&g, &[("A Ber", "void"), ("A Pru", "bounced")]);
}

#[test]
fn d26_failing_move_support_can_be_supported() {
    let mut g = game("Germany: A Ber, F Kie\nRussia: F Bal, A Pru");
    run(
        &mut g,
        "A Ber S A Pru - Sil; F Kie S A Ber\nF Bal S A Pru - Ber; A Pru - Ber",
    );
    expect(&g, &[("A Ber", "void"), ("A Pru", "bounced")]);
}

#[test]
fn d27_failing_convoy_can_be_supported() {
    let mut g = game("England: F Swe, F Den\nGermany: A Ber\nRussia: F Bal, F Pru");
    run(
        &mut g,
        "F Swe - Bal; F Den S F Swe - Bal\nA Ber H\nF Bal C A Ber - Lvn; F Pru S F Bal",
    );
    expect(&g, &[("F Swe", "bounced"), ("F Bal", "void")]);
}

#[test]
fn d28_impossible_move_and_support() {
    let mut g = game("Austria: A Bud\nRussia: F Rum\nTurkey: F Bla, A Bul");
    let s = run(&mut g, "A Bud S F Rum\nF Rum - Hol\nF Bla - Rum; A Bul S F Bla - Rum");
    rejected(&s, "F Rum - Hol");
    expect(&g, &[("F Bla", "bounced"), ("F Rum", "NMR")]);
}

#[test]
fn d29_move_to_impossible_coast_and_support() {
    let mut g = game("Austria: A Bud\nRussia: F Rum\nTurkey: F Bla, A Bul");
    let s = run(
        &mut g,
        "A Bud S F Rum\nF Rum - Bul/sc\nF Bla - Rum; A Bul S F Bla - Rum",
    );
    rejected(&s, "F Rum - Bul/sc");
    expect(&g, &[("F Bla", "bounced"), ("F Rum", "NMR")]);
}

#[test]
fn d30_move_without_coast_and_support() {
    let mut g = game("Italy: F Aeg\nRussia: F Con\nTurkey: F Bla, A Bul");
    let s = run(&mut g, "F Aeg S F Con\nF Con - Bul\nF Bla - Con; A Bul S F Bla - Con");
    rejected(&s, "F Con - Bul");
    expect(&g, &[("F Bla", "bounced"), ("F Con", "NMR")]);
}

#[test]
fn d32_a_missing_fleet() {
    let mut g = game("England: F Edi, A Lvp\nFrance: F Lon\nGermany: A Yor");
    let s = run(&mut g, "F Edi S A Lvp - Yor; A Lvp - Yor\nF Lon S A Yor\nA Yor - Hol");
    rejected(&s, "A Yor - Hol");
    expect(&g, &[("A Lvp", "bounced"), ("A Yor", "NMR")]);
}

#[test]
fn d33_unwanted_support_allowed() {
    let mut g = game("Austria: A Ser, A Vie\nRussia: A Gal\nTurkey: A Bul");
    run(&mut g, "A Ser - Bud; A Vie - Bud\nA Gal S A Ser - Bud\nA Bul - Ser");
    expect(&g, &[("A Ser", "moves"), ("A Vie", "bounced"), ("A Bul", "moves")]);
}

#[test]
fn d34_support_targeting_own_area_not_allowed() {
    let mut g = game("Germany: A Ber, A Sil, F Bal\nItaly: A Pru\nRussia: A War, A Lvn");
    let s = run(
        &mut g,
        "A Ber - Pru; A Sil S A Ber - Pru; F Bal S A Ber - Pru\nA Pru S A Lvn - Pru\nA War S A Lvn - Pru; A Lvn - Pru",
    );
    rejected(&s, "A Pru S A Lvn - Pru");
    expect(
        &g,
        &[("A Ber", "moves"), ("A Lvn", "bounced"), ("A Pru", "NMR, dislodged")],
    );
}

// ----- 6.E Head-to-head battles and beleaguered garrisons ----------------

#[test]
fn e01_dislodged_unit_has_no_effect_on_attackers_area() {
    let mut g = game("Germany: A Ber, F Kie, A Sil\nRussia: A Pru");
    run(&mut g, "A Ber - Pru; F Kie - Ber; A Sil S A Ber - Pru\nA Pru - Ber");
    expect(
        &g,
        &[("A Ber", "moves"), ("F Kie", "moves"), ("A Pru", "bounced, dislodged")],
    );
}

#[test]
fn e02_no_self_dislodgement_in_head_to_head_battle() {
    let mut g = game("Germany: A Ber, F Kie, A Mun");
    run(&mut g, "A Ber - Kie; F Kie - Ber; A Mun S A Ber - Kie");
    expect(&g, &[("A Ber", "bounced"), ("F Kie", "bounced")]);
}

#[test]
fn e03_no_help_in_dislodging_own_unit() {
    let mut g = game("Germany: A Ber, A Mun\nEngland: F Kie");
    run(&mut g, "A Ber - Kie; A Mun S F Kie - Ber\nF Kie - Ber");
    expect(&g, &[("A Ber", "bounced"), ("F Kie", "bounced")]);
}

#[test]
fn e04_non_dislodged_loser_has_still_effect() {
    let mut g =
        game("Germany: F Hol, F Hel, F Ska\nFrance: F Nth, F Bel\nEngland: F Edi, F Yor, F Nwg\nAustria: A Kie, A Ruh");
    run(
        &mut g,
        "F Hol - Nth; F Hel S F Hol - Nth; F Ska S F Hol - Nth
         F Nth - Hol; F Bel S F Nth - Hol
         F Edi S F Nwg - Nth; F Yor S F Nwg - Nth; F Nwg - Nth
         A Kie S A Ruh - Hol; A Ruh - Hol",
    );
    expect(
        &g,
        &[
            ("F Hol", "bounced"),
            ("F Nth", "bounced"),
            ("F Nwg", "bounced"),
            ("A Ruh", "bounced"),
        ],
    );
}

#[test]
fn e05_loser_dislodged_by_another_army_has_still_effect() {
    let mut g = game(
        "Germany: F Hol, F Hel, F Ska\nFrance: F Nth, F Bel\nEngland: F Edi, F Yor, F Nwg, F Lon\nAustria: A Kie, A Ruh",
    );
    run(
        &mut g,
        "F Hol - Nth; F Hel S F Hol - Nth; F Ska S F Hol - Nth
         F Nth - Hol; F Bel S F Nth - Hol
         F Edi S F Nwg - Nth; F Yor S F Nwg - Nth; F Nwg - Nth; F Lon S F Nwg - Nth
         A Kie S A Ruh - Hol; A Ruh - Hol",
    );
    expect(
        &g,
        &[
            ("F Nwg", "moves"),
            ("F Nth", "bounced, dislodged"),
            ("F Hol", "bounced"),
            ("A Ruh", "bounced"),
        ],
    );
}

#[test]
fn e06_not_dislodge_because_of_own_support_has_still_effect() {
    let mut g = game("Germany: F Hol, F Hel\nFrance: F Nth, F Bel, F Eng\nAustria: A Kie, A Ruh");
    run(
        &mut g,
        "F Hol - Nth; F Hel S F Hol - Nth
         F Nth - Hol; F Bel S F Nth - Hol; F Eng S F Hol - Nth
         A Kie S A Ruh - Hol; A Ruh - Hol",
    );
    expect(&g, &[("F Hol", "bounced"), ("F Nth", "bounced"), ("A Ruh", "bounced")]);
}

#[test]
fn e07_no_self_dislodgement_with_beleaguered_garrison() {
    let mut g = game("England: F Nth, F Yor\nGermany: F Hol, F Hel\nRussia: F Ska, F Nwy");
    run(
        &mut g,
        "F Nth H; F Yor S F Nwy - Nth\nF Hol S F Hel - Nth; F Hel - Nth\nF Ska S F Nwy - Nth; F Nwy - Nth",
    );
    expect(&g, &[("F Nth", "ok"), ("F Hel", "bounced"), ("F Nwy", "bounced")]);
}

#[test]
fn e08_no_self_dislodgement_with_beleaguered_garrison_and_head_to_head_battle() {
    let mut g = game("England: F Nth, F Yor\nGermany: F Hol, F Hel\nRussia: F Ska, F Nwy");
    run(
        &mut g,
        "F Nth - Nwy; F Yor S F Nwy - Nth\nF Hol S F Hel - Nth; F Hel - Nth\nF Ska S F Nwy - Nth; F Nwy - Nth",
    );
    expect(&g, &[("F Nth", "bounced"), ("F Hel", "bounced"), ("F Nwy", "bounced")]);
}

#[test]
fn e09_almost_self_dislodgement_with_beleaguered_garrison() {
    let mut g = game("England: F Nth, F Yor\nGermany: F Hol, F Hel\nRussia: F Ska, F Nwy");
    run(
        &mut g,
        "F Nth - Nwg; F Yor S F Nwy - Nth\nF Hol S F Hel - Nth; F Hel - Nth\nF Ska S F Nwy - Nth; F Nwy - Nth",
    );
    expect(&g, &[("F Nth", "moves"), ("F Hel", "bounced"), ("F Nwy", "moves")]);
}

#[test]
fn e11_no_self_dislodgement_with_beleaguered_garrison_unit_swap_with_adjacent_convoying_and_two_coasts() {
    let mut g = game("France: A Spa, F Mao, F Lyo\nGermany: A Mar, A Gas\nItaly: F Por, F Wes");
    let s = run(
        &mut g,
        "A Spa - Por via convoy; F Mao C A Spa - Por; F Lyo S F Por - Spa/nc
         A Mar S A Gas - Spa; A Gas - Spa
         F Por - Spa/nc; F Wes S F Por - Spa/nc",
    );
    all_accepted(&s);
    expect(&g, &[("A Spa", "moves"), ("F Por", "moves"), ("A Gas", "bounced")]);
}

#[test]
fn e12_support_on_attack_on_own_unit_can_be_used_for_other_means() {
    let mut g = game("Austria: A Bud, A Ser\nItaly: A Vie\nRussia: A Gal, A Rum");
    run(
        &mut g,
        "A Bud - Rum; A Ser S A Vie - Bud\nA Vie - Bud\nA Gal - Bud; A Rum S A Gal - Bud",
    );
    expect(&g, &[("A Bud", "bounced"), ("A Vie", "bounced"), ("A Gal", "bounced")]);
}

#[test]
fn e13_three_way_beleaguered_garrison() {
    let mut g = game("England: F Edi, F Yor\nFrance: F Bel, F Eng\nGermany: F Nth\nRussia: F Nwg, F Nwy");
    run(
        &mut g,
        "F Edi S F Yor - Nth; F Yor - Nth\nF Bel - Nth; F Eng S F Bel - Nth\nF Nth H\nF Nwg - Nth; F Nwy S F Nwg - Nth",
    );
    expect(
        &g,
        &[
            ("F Yor", "bounced"),
            ("F Bel", "bounced"),
            ("F Nwg", "bounced"),
            ("F Nth", "ok"),
        ],
    );
}

#[test]
fn e14_illegal_head_to_head_battle_can_still_defend() {
    let mut g = game("England: A Lvp\nRussia: F Edi");
    let s = run(&mut g, "A Lvp - Edi\nF Edi - Lvp");
    rejected(&s, "F Edi - Lvp");
    expect(&g, &[("A Lvp", "bounced"), ("F Edi", "NMR")]);
}

#[test]
fn e15_the_friendly_head_to_head_battle() {
    let mut g =
        game("England: F Hol, A Ruh\nFrance: A Kie, A Mun, A Sil\nGermany: A Ber, F Den, F Hel\nRussia: F Bal, A Pru");
    run(
        &mut g,
        "F Hol S A Ruh - Kie; A Ruh - Kie
         A Kie - Ber; A Mun S A Kie - Ber; A Sil S A Kie - Ber
         A Ber - Kie; F Den S A Ber - Kie; F Hel S A Ber - Kie
         F Bal S A Ruh - Kie; A Pru - Ber",
    );
    expect(
        &g,
        &[
            ("A Ruh", "bounced"),
            ("A Kie", "bounced"),
            ("A Ber", "bounced"),
            ("A Pru", "bounced"),
        ],
    );
}

// ----- 6.F Convoys -------------------------------------------------------

#[test]
fn f01_no_convoy_in_coastal_areas() {
    let mut g = game("Turkey: A Gre, F Aeg, F Con, F Bla");
    let s = run(
        &mut g,
        "A Gre - Sev; F Aeg C A Gre - Sev; F Con C A Gre - Sev; F Bla C A Gre - Sev",
    );
    rejected(&s, "F Con C A Gre - Sev");
    rejected(&s, "A Gre - Sev");
    unit_at(&g, TURKEY, "A Gre");
}

#[test]
fn f02_an_army_being_convoyed_can_bounce_as_normal() {
    let mut g = game("England: F Eng, A Lon\nFrance: A Par");
    run(&mut g, "F Eng C A Lon - Bre; A Lon - Bre\nA Par - Bre");
    expect(&g, &[("A Lon", "bounced"), ("A Par", "bounced")]);
}

#[test]
fn f03_an_army_being_convoyed_can_receive_support() {
    let mut g = game("England: F Eng, A Lon, F Mao\nFrance: A Par");
    run(
        &mut g,
        "F Eng C A Lon - Bre; A Lon - Bre; F Mao S A Lon - Bre\nA Par - Bre",
    );
    expect(&g, &[("A Lon", "moves"), ("A Par", "bounced")]);
}

#[test]
fn f04_an_attacked_convoy_is_not_disrupted() {
    let mut g = game("England: F Nth, A Lon\nGermany: F Ska");
    run(&mut g, "F Nth C A Lon - Hol; A Lon - Hol\nF Ska - Nth");
    expect(&g, &[("A Lon", "moves"), ("F Ska", "bounced")]);
}

#[test]
fn f05_a_beleaguered_convoy_is_not_disrupted() {
    let mut g = game("England: F Nth, A Lon\nFrance: F Eng, F Bel\nGermany: F Ska, F Den");
    run(
        &mut g,
        "F Nth C A Lon - Hol; A Lon - Hol\nF Eng - Nth; F Bel S F Eng - Nth\nF Ska - Nth; F Den S F Ska - Nth",
    );
    expect(&g, &[("A Lon", "moves"), ("F Eng", "bounced"), ("F Ska", "bounced")]);
}

#[test]
fn f06_dislodged_convoy_does_not_cut_support() {
    let mut g = game("England: F Nth, A Lon\nGermany: A Hol, A Bel, F Hel, F Ska\nFrance: A Pic, A Bur");
    run(
        &mut g,
        "F Nth C A Lon - Hol; A Lon - Hol
         A Hol S A Bel; A Bel S A Hol; F Hel S F Ska - Nth; F Ska - Nth
         A Pic - Bel; A Bur S A Pic - Bel",
    );
    expect(
        &g,
        &[
            ("A Lon", "no convoy"),
            ("F Nth", "ok, dislodged"),
            ("A Hol", "ok"),
            ("A Pic", "bounced"),
        ],
    );
}

#[test]
fn f07_dislodged_convoy_does_not_cause_contested_area() {
    let mut g = game("England: F Nth, A Lon\nGermany: F Hel, F Ska");
    run(
        &mut g,
        "F Nth C A Lon - Hol; A Lon - Hol\nF Hel S F Ska - Nth; F Ska - Nth",
    );
    assert!(retreat_options(&g, "nth").contains(&"Hol".to_string()));
    run(&mut g, "F Nth - Hol");
    unit_at(&g, ENGLAND, "F Hol");
}

#[test]
fn f08_dislodged_convoy_does_not_cause_a_bounce() {
    let mut g = game("England: F Nth, A Lon\nGermany: F Hel, F Ska, A Bel");
    run(
        &mut g,
        "F Nth C A Lon - Hol; A Lon - Hol\nF Hel S F Ska - Nth; F Ska - Nth; A Bel - Hol",
    );
    expect(&g, &[("A Lon", "no convoy"), ("A Bel", "moves")]);
}

#[test]
fn f09_dislodge_of_multi_route_convoy() {
    let mut g = game("England: F Eng, F Nth, A Lon\nFrance: F Bre, F Mao");
    run(
        &mut g,
        "F Eng C A Lon - Bel; F Nth C A Lon - Bel; A Lon - Bel\nF Bre S F Mao - Eng; F Mao - Eng",
    );
    expect(&g, &[("A Lon", "moves"), ("F Eng", "ok, dislodged")]);
}

#[test]
fn f10_dislodge_of_multi_route_convoy_with_foreign_fleet() {
    let mut g = game("England: F Nth, A Lon\nGermany: F Eng\nFrance: F Bre, F Mao");
    run(
        &mut g,
        "F Nth C A Lon - Bel; A Lon - Bel\nF Eng C A Lon - Bel\nF Bre S F Mao - Eng; F Mao - Eng",
    );
    expect(&g, &[("A Lon", "moves"), ("F Eng", "ok, dislodged")]);
}

#[test]
fn f11_dislodge_of_multi_route_convoy_with_only_foreign_fleets() {
    let mut g = game("England: A Lon\nGermany: F Eng\nRussia: F Nth\nFrance: F Bre, F Mao");
    run(
        &mut g,
        "A Lon - Bel\nF Eng C A Lon - Bel\nF Nth C A Lon - Bel\nF Bre S F Mao - Eng; F Mao - Eng",
    );
    expect(&g, &[("A Lon", "moves"), ("F Eng", "ok, dislodged")]);
}

#[test]
fn f12_dislodged_convoying_fleet_not_on_route() {
    let mut g = game("England: F Eng, A Lon, F Iri\nFrance: F Nao, F Mao");
    run(
        &mut g,
        "F Eng C A Lon - Bel; A Lon - Bel; F Iri C A Lon - Bel\nF Nao S F Mao - Iri; F Mao - Iri",
    );
    expect(&g, &[("A Lon", "moves"), ("F Iri", "ok, dislodged")]);
}

#[test]
fn f13_the_unwanted_alternative() {
    let mut g = game("England: A Lon, F Nth\nFrance: F Eng\nGermany: F Hol, F Den");
    run(
        &mut g,
        "A Lon - Bel; F Nth C A Lon - Bel\nF Eng C A Lon - Bel\nF Hol S F Den - Nth; F Den - Nth",
    );
    expect(&g, &[("A Lon", "moves"), ("F Nth", "ok, dislodged")]);
}

#[test]
fn f14_simple_convoy_paradox() {
    let mut g = game("England: F Lon, F Wal\nFrance: A Bre, F Eng");
    run(
        &mut g,
        "F Lon S F Wal - Eng; F Wal - Eng\nA Bre - Lon; F Eng C A Bre - Lon",
    );
    expect(
        &g,
        &[
            ("F Wal", "moves"),
            ("F Eng", "ok, dislodged"),
            ("A Bre", "no convoy"),
            ("F Lon", "ok"),
        ],
    );
}

#[test]
fn f15_simple_convoy_paradox_with_additional_convoy() {
    let mut g = game("England: F Lon, F Wal\nFrance: A Bre, F Eng\nItaly: F Iri, F Mao, A Naf");
    run(
        &mut g,
        "F Lon S F Wal - Eng; F Wal - Eng
         A Bre - Lon; F Eng C A Bre - Lon
         F Iri C A Naf - Wal; F Mao C A Naf - Wal; A Naf - Wal",
    );
    expect(
        &g,
        &[
            ("F Wal", "moves"),
            ("F Eng", "ok, dislodged"),
            ("A Bre", "no convoy"),
            ("A Naf", "moves"),
        ],
    );
}

#[test]
fn f16_pandins_paradox() {
    let mut g = game("England: F Lon, F Wal\nFrance: A Bre, F Eng\nGermany: F Nth, F Bel");
    run(
        &mut g,
        "F Lon S F Wal - Eng; F Wal - Eng\nA Bre - Lon; F Eng C A Bre - Lon\nF Nth S F Bel - Eng; F Bel - Eng",
    );
    expect(
        &g,
        &[
            ("F Wal", "bounced"),
            ("F Bel", "bounced"),
            ("A Bre", "no convoy"),
            ("F Eng", "ok"),
        ],
    );
}

#[test]
fn f17_pandins_extended_paradox() {
    let mut g = game("England: F Lon, F Wal\nFrance: A Bre, F Eng, F Yor\nGermany: F Nth, F Bel");
    run(
        &mut g,
        "F Lon S F Wal - Eng; F Wal - Eng
         A Bre - Lon; F Eng C A Bre - Lon; F Yor S A Bre - Lon
         F Nth S F Bel - Eng; F Bel - Eng",
    );
    expect(
        &g,
        &[
            ("F Wal", "bounced"),
            ("F Bel", "bounced"),
            ("A Bre", "no convoy"),
            ("F Eng", "ok"),
        ],
    );
}

#[test]
fn f18_betrayal_paradox() {
    let mut g = game("England: F Nth, A Lon, F Eng\nFrance: F Bel\nGermany: F Hel, F Ska");
    run(
        &mut g,
        "F Nth C A Lon - Bel; A Lon - Bel; F Eng S A Lon - Bel\nF Bel S F Nth\nF Hel S F Ska - Nth; F Ska - Nth",
    );
    expect(
        &g,
        &[
            ("A Lon", "no convoy"),
            ("F Ska", "bounced"),
            ("F Nth", "ok"),
            ("F Bel", "ok"),
        ],
    );
}

#[test]
fn f19_multi_route_convoy_disruption_paradox() {
    let mut g = game("France: A Tun, F Tys, F Ion\nItaly: F Nap, F Rom");
    run(
        &mut g,
        "A Tun - Nap; F Tys C A Tun - Nap; F Ion C A Tun - Nap\nF Nap S F Rom - Tys; F Rom - Tys",
    );
    // The route through the Ionian Sea is never in danger, so there is no
    // paradox: the army arrives (and bounces) and cuts the support.
    expect(
        &g,
        &[
            ("A Tun", "bounced"),
            ("F Nap", "cut"),
            ("F Rom", "bounced"),
            ("F Tys", "ok"),
        ],
    );
}

#[test]
fn f20_unwanted_multi_route_convoy_paradox() {
    let mut g = game("France: A Tun, F Tys\nItaly: F Nap, F Ion\nTurkey: F Aeg, F Eas");
    run(
        &mut g,
        "A Tun - Nap; F Tys C A Tun - Nap\nF Nap S F Ion; F Ion C A Tun - Nap\nF Aeg S F Eas - Ion; F Eas - Ion",
    );
    // The Tyrrhenian route is safe, so the Italian convoy is not needed and
    // the army cuts the support of its own convoying fleet.
    expect(
        &g,
        &[
            ("A Tun", "bounced"),
            ("F Nap", "cut"),
            ("F Eas", "moves"),
            ("F Ion", "ok, dislodged"),
        ],
    );
}

#[test]
fn f22_second_order_paradox_with_two_resolutions() {
    let mut g = game("England: F Edi, F Lon\nFrance: A Bre, F Eng\nGermany: F Bel, F Pic\nRussia: A Nwy, F Nth");
    run(
        &mut g,
        "F Edi - Nth; F Lon S F Edi - Nth
         A Bre - Lon; F Eng C A Bre - Lon
         F Bel S F Pic - Eng; F Pic - Eng
         A Nwy - Bel; F Nth C A Nwy - Bel",
    );
    expect(
        &g,
        &[
            ("F Edi", "moves"),
            ("F Nth", "ok, dislodged"),
            ("F Pic", "moves"),
            ("F Eng", "ok, dislodged"),
            ("A Bre", "no convoy"),
            ("A Nwy", "no convoy"),
        ],
    );
}

#[test]
fn f23_second_order_paradox_with_two_exclusive_convoys() {
    let mut g = game(
        "England: F Edi, F Yor\nFrance: A Bre, F Eng\nGermany: F Bel, F Lon\nItaly: F Mao, F Iri\nRussia: A Nwy, F Nth",
    );
    run(
        &mut g,
        "F Edi - Nth; F Yor S F Edi - Nth
         A Bre - Lon; F Eng C A Bre - Lon
         F Bel S F Eng; F Lon S F Nth
         F Mao - Eng; F Iri S F Mao - Eng
         A Nwy - Bel; F Nth C A Nwy - Bel",
    );
    expect(
        &g,
        &[
            ("F Edi", "bounced"),
            ("F Mao", "bounced"),
            ("A Bre", "no convoy"),
            ("A Nwy", "no convoy"),
            ("F Nth", "ok"),
            ("F Eng", "ok"),
        ],
    );
}

#[test]
fn f24_second_order_paradox_with_no_resolution() {
    let mut g = game("England: F Edi, F Lon, F Iri, F Mao\nFrance: A Bre, F Eng, F Bel\nRussia: A Nwy, F Nth");
    run(
        &mut g,
        "F Edi - Nth; F Lon S F Edi - Nth; F Iri - Eng; F Mao S F Iri - Eng
         A Bre - Lon; F Eng C A Bre - Lon; F Bel S F Eng
         A Nwy - Bel; F Nth C A Nwy - Bel",
    );
    expect(
        &g,
        &[
            ("F Edi", "moves"),
            ("F Nth", "ok, dislodged"),
            ("F Iri", "bounced"),
            ("F Eng", "ok"),
            ("A Bre", "no convoy"),
        ],
    );
}

// ----- 6.G Convoying to adjacent places ----------------------------------

#[test]
fn g01_two_units_can_swap_places_by_convoy() {
    let mut g = game("England: A Nwy, F Ska\nRussia: A Swe");
    run(&mut g, "A Nwy - Swe; F Ska C A Nwy - Swe\nA Swe - Nwy");
    expect(&g, &[("A Nwy", "moves"), ("A Swe", "moves")]);
}

#[test]
fn g02_kidnapping_an_army() {
    let mut g = game("England: A Nwy\nRussia: F Swe\nGermany: F Ska");
    run(&mut g, "A Nwy - Swe\nF Swe - Nwy\nF Ska C A Nwy - Swe");
    expect(&g, &[("A Nwy", "bounced"), ("F Swe", "bounced"), ("F Ska", "void")]);
}

#[test]
fn g03_kidnapping_with_a_disrupted_convoy() {
    let mut g = game("France: F Bre, A Pic, A Bur, F Mao\nEngland: F Eng");
    run(
        &mut g,
        "F Bre - Eng; A Pic - Bel; A Bur S A Pic - Bel; F Mao S F Bre - Eng\nF Eng C A Pic - Bel",
    );
    expect(
        &g,
        &[("A Pic", "moves"), ("F Bre", "moves"), ("F Eng", "void, dislodged")],
    );
}

#[test]
fn g04_kidnapping_with_a_disrupted_convoy_and_opposite_move() {
    let mut g = game("France: F Bre, A Pic, A Bur, F Mao\nEngland: F Eng, A Bel");
    run(
        &mut g,
        "F Bre - Eng; A Pic - Bel; A Bur S A Pic - Bel; F Mao S F Bre - Eng\nF Eng C A Pic - Bel; A Bel - Pic",
    );
    expect(
        &g,
        &[
            ("A Pic", "moves"),
            ("A Bel", "bounced, dislodged"),
            ("F Eng", "void, dislodged"),
        ],
    );
}

#[test]
fn g05_swapping_with_intent() {
    let mut g = game("Italy: A Rom, F Tys\nTurkey: A Apu, F Ion");
    run(
        &mut g,
        "A Rom - Apu; F Tys C A Apu - Rom\nA Apu - Rom; F Ion C A Apu - Rom",
    );
    expect(&g, &[("A Rom", "moves"), ("A Apu", "moves")]);
}

#[test]
fn g06_swapping_with_unintended_intent() {
    let mut g = game("England: A Lvp, F Eng\nGermany: A Edi\nFrance: F Iri, F Nth\nRussia: F Nwg, F Nao");
    let s = run(
        &mut g,
        "A Lvp - Edi; F Eng C A Lvp - Edi\nA Edi - Lvp\nF Iri H; F Nth H\nF Nwg C A Lvp - Edi; F Nao C A Lvp - Edi",
    );
    all_accepted(&s);
    expect(&g, &[("A Lvp", "moves"), ("A Edi", "moves")]);
}

#[test]
fn g08_explicit_convoy_that_isnt_there() {
    let mut g = game("France: A Bel\nEngland: F Nth\nGermany: A Hol");
    run(&mut g, "A Bel - Hol via convoy\nF Nth - Hol\nA Hol - Kie");
    expect(&g, &[("A Bel", "no convoy"), ("F Nth", "moves"), ("A Hol", "moves")]);
}

#[test]
fn g09_swapped_or_dislodged() {
    let mut g = game("England: A Nwy, F Ska, F Fin\nRussia: A Swe");
    run(
        &mut g,
        "A Nwy - Swe; F Ska C A Nwy - Swe; F Fin S A Nwy - Swe\nA Swe - Nwy",
    );
    expect(&g, &[("A Nwy", "moves"), ("A Swe", "moves")]);
}

#[test]
fn g10_swapped_or_a_head_to_head_battle() {
    let mut g = game("England: A Nwy, F Den, F Fin\nGermany: F Ska\nRussia: A Swe, F Bar\nFrance: F Nwg, F Nth");
    run(
        &mut g,
        "A Nwy - Swe via convoy; F Den S A Nwy - Swe; F Fin S A Nwy - Swe
         F Ska C A Nwy - Swe
         A Swe - Nwy; F Bar S A Swe - Nwy
         F Nwg - Nwy; F Nth S F Nwg - Nwy",
    );
    expect(
        &g,
        &[
            ("A Nwy", "moves"),
            ("A Swe", "bounced, dislodged"),
            ("F Nwg", "bounced"),
        ],
    );
}

#[test]
fn g11_a_convoy_to_an_adjacent_place_with_a_paradox() {
    let mut g = game("England: F Nwy, F Nth\nRussia: A Swe, F Ska, F Bar");
    run(
        &mut g,
        "F Nwy S F Nth - Ska; F Nth - Ska\nA Swe - Nwy; F Ska C A Swe - Nwy; F Bar S A Swe - Nwy",
    );
    expect(
        &g,
        &[("F Nth", "moves"), ("F Ska", "ok, dislodged"), ("A Swe", "no convoy")],
    );
}

#[test]
fn g12_swapping_two_units_with_two_convoys() {
    let mut g = game("England: A Lvp, F Nao, F Nwg\nGermany: A Edi, F Nth, F Eng, F Iri");
    run(
        &mut g,
        "A Lvp - Edi via convoy; F Nao C A Lvp - Edi; F Nwg C A Lvp - Edi
         A Edi - Lvp via convoy; F Nth C A Edi - Lvp; F Eng C A Edi - Lvp; F Iri C A Edi - Lvp",
    );
    expect(&g, &[("A Lvp", "moves"), ("A Edi", "moves")]);
}

#[test]
fn g14_bounce_by_convoy_to_adjacent_place() {
    let mut g = game("England: A Nwy, F Den, F Fin\nFrance: F Nwg, F Nth\nGermany: F Ska\nRussia: A Swe, F Bar");
    run(
        &mut g,
        "A Nwy - Swe; F Den S A Nwy - Swe; F Fin S A Nwy - Swe
         F Nwg - Nwy; F Nth S F Nwg - Nwy
         F Ska C A Swe - Nwy
         A Swe - Nwy via convoy; F Bar S A Swe - Nwy",
    );
    expect(
        &g,
        &[
            ("A Nwy", "moves"),
            ("A Swe", "bounced, dislodged"),
            ("F Nwg", "bounced"),
        ],
    );
}

#[test]
fn g15_bounce_and_dislodge_with_double_convoy() {
    let mut g = game("England: F Nth, A Hol, A Yor, A Lon\nFrance: F Eng, A Bel");
    run(
        &mut g,
        "F Nth C A Lon - Bel; A Hol S A Lon - Bel; A Yor - Lon; A Lon - Bel via convoy
         F Eng C A Bel - Lon; A Bel - Lon via convoy",
    );
    expect(
        &g,
        &[
            ("A Lon", "moves"),
            ("A Yor", "bounced"),
            ("A Bel", "bounced, dislodged"),
        ],
    );
}

#[test]
fn g16_the_two_unit_in_one_area_bug_moving_by_convoy() {
    let mut g = game("England: A Nwy, A Den, F Bal, F Nth\nRussia: A Swe, F Ska, F Nwg");
    run(
        &mut g,
        "A Nwy - Swe; A Den S A Nwy - Swe; F Bal S A Nwy - Swe; F Nth - Nwy
         A Swe - Nwy via convoy; F Ska C A Swe - Nwy; F Nwg S A Swe - Nwy",
    );
    expect(&g, &[("A Nwy", "moves"), ("A Swe", "moves"), ("F Nth", "bounced")]);
}

#[test]
fn g17_the_two_unit_in_one_area_bug_moving_over_land() {
    let mut g = game("England: A Nwy, A Den, F Bal, F Ska, F Nth\nRussia: A Swe, F Nwg");
    run(
        &mut g,
        "A Nwy - Swe via convoy; A Den S A Nwy - Swe; F Bal S A Nwy - Swe; F Ska C A Nwy - Swe; F Nth - Nwy
         A Swe - Nwy; F Nwg S A Swe - Nwy",
    );
    expect(&g, &[("A Nwy", "moves"), ("A Swe", "moves"), ("F Nth", "bounced")]);
}

#[test]
fn g18_the_two_unit_in_one_area_bug_with_double_convoy() {
    let mut g = game("England: F Nth, A Hol, A Yor, A Lon, A Ruh\nFrance: F Eng, A Bel, A Wal");
    run(
        &mut g,
        "F Nth C A Lon - Bel; A Hol S A Lon - Bel; A Yor - Lon; A Lon - Bel; A Ruh S A Lon - Bel
         F Eng C A Bel - Lon; A Bel - Lon; A Wal S A Bel - Lon",
    );
    expect(&g, &[("A Lon", "moves"), ("A Bel", "moves"), ("A Yor", "bounced")]);
}

// ----- 6.H Retreating ----------------------------------------------------

#[test]
fn h01_no_supports_during_retreat() {
    let mut g = game("Austria: F Tri, A Ser\nTurkey: F Gre\nItaly: A Ven, A Tyr, F Ion, F Aeg");
    run(
        &mut g,
        "F Tri H; A Ser H\nF Gre H\nA Ven S A Tyr - Tri; A Tyr - Tri; F Ion - Gre; F Aeg S F Ion - Gre",
    );
    assert_eq!(g.phase.kind, PhaseKind::Retreat);
    let s = run(&mut g, "F Tri - Alb; A Ser S F Tri - Alb\nF Gre - Alb");
    rejected(&s, "A Ser S F Tri - Alb");
    expect(&g, &[("F Tri", "bounced, disbanded"), ("F Gre", "bounced, disbanded")]);
}

#[test]
fn h02_no_supports_from_retreating_unit() {
    let mut g = game("England: A Lvp, F Yor, F Nwy\nGermany: A Kie, A Ruh\nRussia: F Edi, A Swe, A Fin, F Hol");
    run(
        &mut g,
        "A Lvp - Edi; F Yor S A Lvp - Edi; F Nwy H
         A Kie S A Ruh - Hol; A Ruh - Hol
         F Edi H; A Swe S A Fin - Nwy; A Fin - Nwy; F Hol H",
    );
    let s = run(&mut g, "F Nwy - Nth\nF Edi - Nth; F Hol S F Edi - Nth");
    rejected(&s, "F Hol S F Edi - Nth");
    expect(
        &g,
        &[
            ("F Nwy", "bounced, disbanded"),
            ("F Edi", "bounced, disbanded"),
            ("F Hol", "NMR, disbanded"),
        ],
    );
}

#[test]
fn h03_no_convoy_during_retreat() {
    let mut g = game("England: F Nth, A Hol\nGermany: F Kie, A Ruh");
    run(&mut g, "F Nth H; A Hol H\nF Kie S A Ruh - Hol; A Ruh - Hol");
    let s = run(&mut g, "A Hol - Yor; F Nth C A Hol - Yor");
    rejected(&s, "A Hol - Yor");
    rejected(&s, "F Nth C A Hol - Yor");
    expect(&g, &[("A Hol", "NMR, disbanded")]);
}

#[test]
fn h04_no_other_moves_during_retreat() {
    let mut g = game("England: F Nth, A Hol\nGermany: F Kie, A Ruh");
    run(&mut g, "F Nth H; A Hol H\nF Kie S A Ruh - Hol; A Ruh - Hol");
    let s = run(&mut g, "A Hol - Bel; F Nth - Nwg");
    rejected(&s, "F Nth - Nwg");
    unit_at(&g, ENGLAND, "A Bel");
    unit_at(&g, ENGLAND, "F Nth");
}

#[test]
fn h05_a_unit_may_not_retreat_to_the_area_from_which_it_is_attacked() {
    let mut g = game("Russia: F Con, F Bla\nTurkey: F Ank");
    run(&mut g, "F Con S F Bla - Ank; F Bla - Ank\nF Ank H");
    assert!(!retreat_options(&g, "ank").contains(&"Bla".to_string()));
    rejected(&run(&mut g, "F Ank - Bla"), "F Ank - Bla");
}

#[test]
fn h06_unit_may_not_retreat_to_a_contested_area() {
    let mut g = game("Austria: A Bud, A Tri\nGermany: A Mun, A Sil\nItaly: A Vie");
    run(
        &mut g,
        "A Bud S A Tri - Vie; A Tri - Vie\nA Mun - Boh; A Sil - Boh\nA Vie H",
    );
    rejected(&run(&mut g, "A Vie - Boh"), "A Vie - Boh");
}

#[test]
fn h07_multiple_retreat_to_same_area_will_disband_units() {
    let mut g = game("Austria: A Bud, A Tri\nGermany: A Mun, A Sil\nItaly: A Vie, A Boh");
    run(
        &mut g,
        "A Bud S A Tri - Vie; A Tri - Vie\nA Mun S A Sil - Boh; A Sil - Boh\nA Vie H; A Boh H",
    );
    run(&mut g, "A Boh - Tyr; A Vie - Tyr");
    expect(&g, &[("A Boh", "bounced, disbanded"), ("A Vie", "bounced, disbanded")]);
}

#[test]
fn h09_dislodged_unit_will_not_make_attackers_area_contested() {
    let mut g = game("England: F Hel, F Den\nGermany: A Ber, F Kie, A Sil\nRussia: A Pru");
    run(
        &mut g,
        "F Hel - Kie; F Den S F Hel - Kie\nA Ber - Pru; F Kie H; A Sil S A Ber - Pru\nA Pru - Ber",
    );
    all_accepted(&run(&mut g, "F Kie - Ber"));
    unit_at(&g, GERMANY, "F Ber");
}

#[test]
fn h10_not_retreating_to_attacker_does_not_mean_contested() {
    let mut g = game("England: A Kie\nGermany: A Ber, A Mun, A Pru\nRussia: A War, A Sil");
    run(
        &mut g,
        "A Kie H\nA Ber - Kie; A Mun S A Ber - Kie; A Pru H\nA War - Pru; A Sil S A War - Pru",
    );
    let s = run(&mut g, "England: A Kie - Ber\nGermany: A Pru - Ber");
    rejected(&s, "England: A Kie - Ber");
    unit_at(&g, GERMANY, "A Ber");
}

#[test]
fn h11_retreat_when_dislodged_by_adjacent_convoy() {
    let mut g = game("France: A Gas, A Bur, F Mao, F Wes, F Lyo\nItaly: A Mar");
    run(
        &mut g,
        "A Gas - Mar via convoy; A Bur S A Gas - Mar; F Mao C A Gas - Mar; F Wes C A Gas - Mar; F Lyo C A Gas - Mar
         A Mar H",
    );
    all_accepted(&run(&mut g, "A Mar - Gas"));
    unit_at(&g, ITALY, "A Gas");
}

#[test]
fn h15_no_coastal_crawl_in_retreat() {
    // Spa/nc is off limits as the attacker came from Spain, and Mao is
    // occupied, so the fleet is disbanded without a retreat phase.
    let mut g = game("England: F Por\nFrance: F Spa/sc, F Mao");
    run(&mut g, "F Por H\nF Spa/sc - Por; F Mao S F Spa/sc - Por");
    expect(
        &g,
        &[
            ("F Por H", "ok, dislodged"),
            ("F Por D", "disbanded (no retreat possible)"),
        ],
    );
    assert_eq!(g.phase.season, Season::Fall);
}

#[test]
fn h16_contested_for_both_coasts() {
    let mut g = game("France: F Mao, F Gas\nItaly: F Wes, F Tun, F Lyo\nAustria: F Tys, F Pie");
    run(
        &mut g,
        "F Mao - Spa/nc; F Gas H\nF Wes - Spa/sc; F Lyo H\nF Tys - Lyo; F Pie S F Tys - Lyo",
    );
    let options = retreat_options(&g, "lyo");
    assert!(!options.iter().any(|o| o.starts_with("Spa")), "{options:?}");
    assert!(
        options.contains(&"Mar".to_string()) && options.contains(&"Tus".to_string()),
        "{options:?}"
    );
}

// ----- 6.I Building ------------------------------------------------------

fn winter(units: &str, centers: &[(&str, Power)]) -> Game {
    let map = Map::standard();
    let mut owned = Map::standard().initial_centers().clone();
    for &(c, p) in centers {
        owned.insert(map.lookup(c).unwrap(), p);
    }
    Game::with_position(
        Map::standard(),
        Phase {
            year: 1901,
            season: Season::Winter,
            kind: PhaseKind::Adjustment,
        },
        parse_units(units),
        owned,
    )
}

#[test]
fn i01_too_many_build_orders() {
    // Germany owns its three home centers plus Den, with three units: one build.
    let mut g = winter("Germany: A Ruh, F Den, A Pru", &[("den", GERMANY)]);
    let s = g.submit(GERMANY, "Build A War\nBuild A Kie\nBuild A Mun");
    rejected(&s, "Build A War");
    rejected(&s, "Build A Mun");
    g.process().unwrap();
    unit_at(&g, GERMANY, "A Kie");
    assert_eq!(g.unit_count(GERMANY), 4);
}

#[test]
fn i02_fleets_can_not_be_built_in_land_areas() {
    let mut g = winter("Russia: A Ukr", &[]);
    rejected(&g.submit(RUSSIA, "Build F Mos"), "Build F Mos");
}

#[test]
fn i03_supply_center_must_be_empty_for_building() {
    let mut g = winter("Germany: A Ber", &[]);
    rejected(&g.submit(GERMANY, "Build A Ber"), "Build A Ber");
}

#[test]
fn i04_both_coasts_must_be_empty_for_building() {
    let mut g = winter("Russia: F StP/sc", &[]);
    rejected(&g.submit(RUSSIA, "Build A StP"), "Build A StP");
}

#[test]
fn i05_building_in_home_supply_center_that_is_not_owned() {
    let mut g = winter("Germany: A Mun", &[("ber", RUSSIA)]);
    rejected(&g.submit(GERMANY, "Build A Ber"), "Build A Ber");
}

#[test]
fn i06_building_in_owned_supply_center_that_is_not_a_home_supply_center() {
    let mut g = winter("Germany: A Mun", &[("war", GERMANY)]);
    rejected(&g.submit(GERMANY, "Build A War"), "Build A War");
}

#[test]
fn i07_only_one_build_in_a_home_supply_center() {
    let mut g = winter("Russia: A Ukr", &[]);
    let s = g.submit(RUSSIA, "Build A Mos\nBuild A Mos");
    assert_eq!(s.accepted.len(), 1);
    assert_eq!(s.errors.len(), 1);
    g.process().unwrap();
    assert_eq!(g.unit_count(RUSSIA), 2);
}

// ----- 6.J Civil disorder and disbands -----------------------------------

#[test]
fn j01_too_many_remove_orders() {
    // France owns its three home centers but has four units.
    let mut g = winter("France: A Pic, A Par, A Bur, F Lyo\nItaly: A Tus", &[]);
    let s = g.submit_as_master("France: Remove F Lyo\nFrance: Remove A Pic\nFrance: Remove A Tus");
    rejected(&s, "France: Remove A Pic");
    rejected(&s, "France: Remove A Tus");
    g.process().unwrap();
    assert_eq!(g.unit_count(FRANCE), 3);
    unit_at(&g, FRANCE, "A Pic");
}

#[test]
fn j02_removing_the_same_unit_twice() {
    let mut g = winter("France: A Par, F Lyo, F Eng, A Bur, A Pic", &[]);
    let s = g.submit(FRANCE, "Remove A Par\nRemove A Par");
    assert_eq!(s.errors.len(), 1);
    g.process().unwrap();
    assert_eq!(g.unit_count(FRANCE), 3);
}

#[test]
fn j03_civil_disorder_two_armies_with_different_distance() {
    // Russia owns only Mos, War, StP and Sev with five units.
    let mut g = winter("Russia: A Lvn, A Swe, A Mos, A War, F Sev", &[]);
    g.process().unwrap();
    expect(&g, &[("Disband A Swe", "disbanded (civil disorder)")]);
}

#[test]
fn j04_civil_disorder_two_armies_with_equal_distance() {
    let mut g = winter("Russia: A Lvn, A Ukr, A Mos, A War, F Sev", &[]);
    g.process().unwrap();
    expect(&g, &[("Disband A Lvn", "disbanded (civil disorder)")]);
}

#[test]
fn j05_civil_disorder_two_fleets_with_different_distance() {
    let mut g = winter("Russia: F Ska, F Bar, A Mos, A War, F Sev", &[]);
    g.process().unwrap();
    expect(&g, &[("Disband F Ska", "disbanded (civil disorder)")]);
}

#[test]
fn j06_civil_disorder_two_fleets_with_equal_distance() {
    let mut g = winter("Russia: F Bot, F Bar, A Mos, A War, F Sev", &[]);
    g.process().unwrap();
    expect(&g, &[("Disband F Bar", "disbanded (civil disorder)")]);
}

#[test]
fn j07_civil_disorder_fleet_before_army_at_equal_distance() {
    let mut g = winter("Russia: F Bot, A Lvn, A Mos, A War, F Sev", &[]);
    g.process().unwrap();
    expect(&g, &[("Disband F Bot", "disbanded (civil disorder)")]);
}

#[test]
fn j08_civil_disorder_a_fleet_with_shorter_distance_than_the_army() {
    let mut g = winter("Russia: F Bot, A Swe, A Mos, A War, F Sev", &[]);
    g.process().unwrap();
    expect(&g, &[("Disband A Swe", "disbanded (civil disorder)")]);
}

#[test]
fn j10_civil_disorder_counting_convoying_distance() {
    // Tunis is two steps from Rome or Naples by sea, as is Marseilles from
    // Venice over land: equal, so alphabetical order decides.
    let mut g = winter("Italy: A Tun, A Mar, A Ven, A Rom", &[]);
    g.process().unwrap();
    expect(&g, &[("Disband A Mar", "disbanded (civil disorder)")]);
}

#[test]
fn j11_distance_to_owned_supply_center() {
    // Italy only owns Naples: Tyrolia is three moves away, Apulia one.
    let mut g = winter("Italy: A Tyr, A Apu", &[("ven", AUSTRIA), ("rom", FRANCE)]);
    g.process().unwrap();
    expect(&g, &[("Disband A Tyr", "disbanded (civil disorder)")]);
}
