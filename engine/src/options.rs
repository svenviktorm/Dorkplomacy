//! Everything a power could order in the current phase, for interfaces that
//! offer choices (menus, clicking on the map) instead of free text.
//!
//! The options use the same rules as order validation (see [`crate::game`]),
//! and everything is written the way the text interface reads it: units as
//! "A Par" or "F Spa/nc", places as "Bur" or "StP/nc". Turning a choice into
//! an order is just joining the parts:
//!
//! | Choice        | Order text                         |
//! |---------------|------------------------------------|
//! | hold          | `A Par H`                          |
//! | move          | `A Par - Bur` (+ ` via convoy`)    |
//! | support hold  | `A Par S A Mar`                    |
//! | support move  | `A Par S A Mar - Bur`              |
//! | convoy        | `F Nth C A Lon - Bel`              |
//! | retreat       | `A Mun R Boh`, `A Mun D`           |
//! | build         | `Build F StP/nc`, `Waive`          |
//! | disband       | `Disband A Mun`                    |

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::game::{Game, PhaseKind, Unit, can_ever_move};
use crate::map::{Location, Map, Power, ProvinceId, Terrain, UnitType};
use crate::order::Notation;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PhaseOptions {
    Movement {
        units: Vec<MovementOptions>,
    },
    Retreat {
        units: Vec<RetreatOptions>,
    },
    Adjustment {
        /// Units the power may build (it may also waive them).
        builds: u32,
        /// Units the power must disband.
        disbands: u32,
        /// Where it can build, if it has builds.
        sites: Vec<BuildSite>,
        /// Its units, if it has to disband.
        units: Vec<String>,
    },
}

/// One unit in a movement phase.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovementOptions {
    /// "A Par", "F StP/sc".
    pub unit: String,
    /// The province it is in: "Par", "StP".
    pub province: String,
    pub moves: Vec<MoveOption>,
    /// Units it can support to hold.
    pub support_hold: Vec<String>,
    /// For each province it can support a move into, the units that could
    /// move there.
    pub support_move: BTreeMap<String, Vec<String>>,
    /// Fleets at sea: for each place it could help carry an army to, the
    /// armies it could carry there.
    pub convoy: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveOption {
    /// "Bur", "Spa/nc" (fleets name the coast where there are several).
    pub to: String,
    /// Possible without a convoy.
    pub land: bool,
    /// Possible by convoy with the fleets now on the board.
    pub convoy: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetreatOptions {
    pub unit: String,
    pub province: String,
    /// Where it may retreat to; it may always disband instead.
    pub retreats: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildSite {
    pub province: String,
    /// The units that could be built there: "A Par", "F StP/nc", ...
    pub units: Vec<String>,
}

impl Game {
    /// What `power` can order in the current phase. Empty lists when it has
    /// nothing to order (or the game is over).
    pub fn options(&self, power: Power) -> PhaseOptions {
        let over = self.winner.is_some() || self.map().is_neutral(power);
        match self.phase.kind {
            PhaseKind::Movement => PhaseOptions::Movement {
                units: if over { Vec::new() } else { self.movement_options(power) },
            },
            PhaseKind::Retreat => PhaseOptions::Retreat {
                units: if over { Vec::new() } else { self.retreat_options(power) },
            },
            PhaseKind::Adjustment => {
                let due = if over { 0 } else { self.adjustment(power) };
                let n = Notation { map: self.map() };
                let mut sites = Vec::new();
                if due > 0 {
                    for p in self.build_sites(power) {
                        let province = self.map().province(p);
                        let mut units = vec![n.unit(UnitType::Army, Location::new(p))];
                        if province.terrain == Terrain::Coastal {
                            if province.coasts.is_empty() {
                                units.push(n.unit(UnitType::Fleet, Location::new(p)));
                            }
                            for &c in &province.coasts {
                                units.push(n.unit(UnitType::Fleet, Location::with_coast(p, c)));
                            }
                        }
                        sites.push(BuildSite {
                            province: province.abbr.clone(),
                            units,
                        });
                    }
                }
                let units = if due < 0 {
                    self.units_of(power).map(|u| n.unit(u.unit_type, u.location)).collect()
                } else {
                    Vec::new()
                };
                PhaseOptions::Adjustment {
                    builds: due.max(0) as u32,
                    disbands: (-due).max(0) as u32,
                    sites,
                    units,
                }
            }
        }
    }

    fn units_of(&self, power: Power) -> impl Iterator<Item = &Unit> {
        self.units.values().filter(move |u| u.power == power)
    }

    fn movement_options(&self, power: Power) -> Vec<MovementOptions> {
        let map = self.map();
        let n = Notation { map };
        let name = |u: &Unit| n.unit(u.unit_type, u.location);
        let fleet_at = |p: ProvinceId| self.units.get(&p).is_some_and(|u| u.unit_type == UnitType::Fleet);

        let mut all = Vec::new();
        for unit in self.units_of(power) {
            let at = unit.location.province;
            let mut options = MovementOptions {
                unit: name(unit),
                province: map.abbr(at).to_string(),
                ..Default::default()
            };

            // Moves.
            match unit.unit_type {
                _ if self.immobile.contains(&at) => {}
                UnitType::Army => {
                    for to in map.province_ids().filter(|&p| p != at && !map.is_sea(p)) {
                        let land = map.army_adjacent(at, to);
                        let convoy = map.convoy_route(at, to, fleet_at);
                        if land || convoy {
                            options.moves.push(MoveOption {
                                to: map.abbr(to).to_string(),
                                land,
                                convoy,
                            });
                        }
                    }
                }
                UnitType::Fleet => {
                    for &to in map.fleet_neighbours(unit.location) {
                        options.moves.push(MoveOption {
                            to: map.display(to),
                            land: true,
                            convoy: false,
                        });
                    }
                }
            }

            // Supports: to hold, a unit in a province this one could move to;
            // to move, a unit that could get to such a province. The rules
            // allow supporting any army that could ever be convoyed there,
            // but only those the fleets now on the board could carry are
            // offered, to keep the lists short (they can still be typed).
            let reachable: Vec<ProvinceId> = map
                .province_ids()
                .filter(|&p| p != at && map.can_reach(unit.unit_type, unit.location, p))
                .collect();
            for other in self.units.values().filter(|o| o.location.province != at) {
                let target = other.location.province;
                if reachable.contains(&target) {
                    options.support_hold.push(name(other));
                }
                if self.immobile.contains(&target) || map.is_neutral(other.power) {
                    continue;
                }
                for &dest in reachable.iter().filter(|&&d| d != target) {
                    let could_move = match other.unit_type {
                        UnitType::Army => map.army_adjacent(target, dest) || map.convoy_route(target, dest, fleet_at),
                        UnitType::Fleet => can_ever_move(map, other, dest),
                    };
                    if could_move {
                        options
                            .support_move
                            .entry(map.abbr(dest).to_string())
                            .or_default()
                            .push(name(other));
                    }
                }
            }

            // Convoys: the armies on the shores of this fleet's group of
            // fleets, to any other shore of the group.
            if unit.unit_type == UnitType::Fleet && map.is_sea(at) {
                let seas = fleet_group(map, at, fleet_at);
                let shores: BTreeSet<ProvinceId> = seas
                    .iter()
                    .flat_map(|&s| map.neighbours(s))
                    .filter(|&p| map.province(p).terrain == Terrain::Coastal)
                    .collect();
                for army in self.units.values().filter(|u| u.unit_type == UnitType::Army) {
                    let from = army.location.province;
                    if !shores.contains(&from) || self.immobile.contains(&from) || map.is_neutral(army.power) {
                        continue;
                    }
                    for &to in shores.iter().filter(|&&p| p != from) {
                        options
                            .convoy
                            .entry(map.abbr(to).to_string())
                            .or_default()
                            .push(name(army));
                    }
                }
            }
            all.push(options);
        }
        all
    }

    fn retreat_options(&self, power: Power) -> Vec<RetreatOptions> {
        let map = self.map();
        let n = Notation { map };
        self.dislodged
            .values()
            .filter(|r| r.unit.power == power)
            .map(|r| RetreatOptions {
                unit: n.unit(r.unit.unit_type, r.unit.location),
                province: map.abbr(r.unit.location.province).to_string(),
                retreats: r.options.iter().map(|&l| map.display(l)).collect(),
            })
            .collect()
    }
}

/// The seas holding fleets that are connected to the fleet at `sea`
/// (including it): the ones an army could be carried through together.
fn fleet_group(map: &Map, sea: ProvinceId, fleet_at: impl Fn(ProvinceId) -> bool) -> BTreeSet<ProvinceId> {
    let mut group = BTreeSet::from([sea]);
    let mut stack = vec![sea];
    while let Some(s) = stack.pop() {
        for next in map.neighbours(s) {
            if map.is_sea(next) && fleet_at(next) && group.insert(next) {
                stack.push(next);
            }
        }
    }
    group
}
