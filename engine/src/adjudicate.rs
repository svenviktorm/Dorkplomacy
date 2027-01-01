//! Movement-phase adjudication.
//!
//! This follows Lucas Kruijswijk's "The Math of Adjudication" (as used by the
//! DATC): every order gets one yes/no decision, decisions are computed
//! recursively from attack, hold, defend and prevent strengths, and cyclic
//! dependencies are broken by guessing. When both guesses give different
//! answers the cycle is either circular movement (all moves succeed) or a
//! convoy paradox, settled by the Szykman rule (the convoyed armies hold).
//!
//! Rule choices where the DATC lists options:
//! - An army moving between adjacent provinces goes by convoy if it says
//!   "via convoy", or if a fleet of its own power is ordered to convoy it.
//! - A move that needs a convoy but has no chain of matching convoy orders
//!   fails. It is still a move, so it can't receive support to hold.
//! - Convoy paradoxes: Szykman rule.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::game::Unit;
use crate::map::{Map, Power, ProvinceId, UnitType};
use crate::order::Order;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    /// Moved, held, gave support or convoyed.
    Success,
    /// The move was stopped by another unit.
    Bounced,
    /// The move needed a convoy that was not there or was disrupted.
    NoConvoy,
    /// The support was cut.
    Cut,
    /// The support or convoy does not match what the other unit did.
    Void,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dislodgement {
    /// Where the unit that dislodged this one came from.
    pub attacker_from: ProvinceId,
    /// A unit dislodged by a convoyed army may retreat to where it came from.
    pub by_convoy: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Resolution {
    /// The order each unit was adjudicated with (hold when it had none),
    /// keyed by the unit's province.
    pub orders: BTreeMap<ProvinceId, Order>,
    pub outcomes: BTreeMap<ProvinceId, Outcome>,
    pub dislodged: BTreeMap<ProvinceId, Dislodgement>,
    /// Provinces left empty by a standoff; nobody may retreat there.
    pub contested: BTreeSet<ProvinceId>,
}

impl Resolution {
    pub fn moved(&self, from: ProvinceId) -> bool {
        matches!(self.orders.get(&from), Some(Order::Move { .. }))
            && self.outcomes.get(&from) == Some(&Outcome::Success)
    }
}

/// Resolves a movement phase. `orders` must already be legal for the units
/// they belong to (see [`crate::game`]); units without an order hold.
pub fn resolve_movement(
    map: &Map,
    units: &BTreeMap<ProvinceId, Unit>,
    orders: &BTreeMap<ProvinceId, Order>,
) -> Resolution {
    let mut adj = Adjudicator::new(map, units, orders);
    for i in 0..adj.units.len() {
        adj.resolve(i);
        debug_assert!(adj.deps.is_empty() && adj.state[i] == State::Resolved);
    }
    adj.into_resolution()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Unresolved,
    Guessing,
    Resolved,
}

/// Units and orders are indexed by position; order `i` belongs to unit `i`.
/// The decision for each order means:
/// - move: the unit moves
/// - support: the support is given (not cut)
/// - hold / convoy: the unit is not dislodged
struct Adjudicator<'a> {
    map: &'a Map,
    provinces: Vec<ProvinceId>,
    units: Vec<Unit>,
    orders: Vec<Order>,
    at: HashMap<ProvinceId, usize>,

    /// Moves that travel by convoy.
    by_convoy: Vec<bool>,
    /// For moves by convoy: the fleets ordered to carry it, by sea province.
    convoys: Vec<HashMap<ProvinceId, usize>>,
    /// Moves needing a convoy that has no possible route.
    no_route: HashSet<usize>,
    /// Supports and convoys whose order matches what the other unit does.
    matched: Vec<bool>,
    /// The supports each order receives.
    supports: Vec<Vec<usize>>,
    moves_to: HashMap<ProvinceId, Vec<usize>>,
    /// For a move, the move coming the opposite way over the same border.
    head_to_head: Vec<Option<usize>>,

    state: Vec<State>,
    result: Vec<bool>,
    deps: Vec<usize>,
    /// Convoyed moves that fail by the Szykman rule.
    paradox: HashSet<usize>,
}

impl<'a> Adjudicator<'a> {
    fn new(map: &'a Map, units: &BTreeMap<ProvinceId, Unit>, orders: &BTreeMap<ProvinceId, Order>) -> Self {
        let provinces: Vec<ProvinceId> = units.keys().copied().collect();
        let n = provinces.len();
        let mut adj = Adjudicator {
            map,
            units: units.values().cloned().collect(),
            orders: provinces
                .iter()
                .map(|p| orders.get(p).copied().unwrap_or(Order::Hold))
                .collect(),
            at: provinces.iter().enumerate().map(|(i, &p)| (p, i)).collect(),
            provinces,
            by_convoy: vec![false; n],
            convoys: vec![HashMap::new(); n],
            no_route: HashSet::new(),
            matched: vec![false; n],
            supports: vec![Vec::new(); n],
            moves_to: HashMap::new(),
            head_to_head: vec![None; n],
            state: vec![State::Unresolved; n],
            result: vec![false; n],
            deps: Vec::new(),
            paradox: HashSet::new(),
        };
        adj.find_convoyed_moves();
        adj.link_orders();
        adj
    }

    fn unit_at(&self, p: ProvinceId) -> Option<usize> {
        self.at.get(&p).copied()
    }

    fn dest(&self, i: usize) -> Option<ProvinceId> {
        self.orders[i].destination()
    }

    fn convoy_orders_for(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let from = self.provinces[i];
        let to = self.dest(i);
        (0..self.units.len()).filter(move |&j| {
            matches!(self.orders[j], Order::Convoy { from: f, to: t } if f == from && Some(t) == to)
                && self.units[j].unit_type == UnitType::Fleet
                && self.map.is_sea(self.provinces[j])
        })
    }

    /// Decides which army moves go by convoy, and finds those that have no
    /// possible convoy route.
    fn find_convoyed_moves(&mut self) {
        for i in 0..self.units.len() {
            let Order::Move { to, via_convoy } = self.orders[i] else {
                continue;
            };
            if self.units[i].unit_type != UnitType::Army {
                continue;
            }
            let from = self.provinces[i];
            let own_convoy = self
                .convoy_orders_for(i)
                .any(|j| self.units[j].power == self.units[i].power);
            if !(via_convoy || own_convoy || !self.map.army_adjacent(from, to.province)) {
                continue;
            }
            self.by_convoy[i] = true;
            self.convoys[i] = self.convoy_orders_for(i).map(|j| (self.provinces[j], j)).collect();
            let fleets = &self.convoys[i];
            if !self
                .map
                .convoy_route(from, to.province, |sea| fleets.contains_key(&sea))
            {
                self.no_route.insert(i);
            }
        }
    }

    /// Matches supports and convoys to the orders they refer to, and finds
    /// all moves into each province and the head-to-head battles.
    fn link_orders(&mut self) {
        for i in 0..self.units.len() {
            match self.orders[i] {
                Order::Move { to, .. } => {
                    self.moves_to.entry(to.province).or_default().push(i);
                    if let Some(j) = self.unit_at(to.province)
                        && self.dest(j) == Some(self.provinces[i])
                        && !self.by_convoy[i]
                        && !self.by_convoy[j]
                    {
                        self.head_to_head[i] = Some(j);
                    }
                }
                Order::SupportHold { target } => {
                    if let Some(j) = self.unit_at(target)
                        && !matches!(self.orders[j], Order::Move { .. })
                    {
                        self.matched[i] = true;
                        self.supports[j].push(i);
                    }
                }
                Order::SupportMove { from, to } => {
                    if let Some(j) = self.unit_at(from)
                        && self.dest(j) == Some(to)
                    {
                        self.matched[i] = true;
                        self.supports[j].push(i);
                    }
                }
                Order::Convoy { from, .. } => {
                    self.matched[i] = self
                        .unit_at(from)
                        .is_some_and(|j| self.convoys[j].get(&self.provinces[i]) == Some(&i));
                }
                Order::Hold => {}
            }
        }
    }

    fn resolve(&mut self, nr: usize) -> bool {
        match self.state[nr] {
            State::Resolved => return self.result[nr],
            State::Guessing => {
                // Recorded even if already listed: whoever is asking now
                // depends on a guess too and must not count as resolved.
                self.deps.push(nr);
                return self.result[nr];
            }
            State::Unresolved => {}
        }

        let old_len = self.deps.len();
        self.result[nr] = false;
        self.state[nr] = State::Guessing;
        let first = self.adjudicate(nr);

        if self.deps.len() == old_len {
            // The outcome did not depend on any guess.
            if self.state[nr] != State::Resolved {
                self.result[nr] = first;
                self.state[nr] = State::Resolved;
            }
            return first;
        }
        if self.deps[old_len] != nr {
            // It depends on a guess made further up; let that one decide.
            self.deps.push(nr);
            self.result[nr] = first;
            return first;
        }

        // It depends on its own guess: try the other one.
        self.forget_deps(old_len);
        self.result[nr] = true;
        self.state[nr] = State::Guessing;
        let second = self.adjudicate(nr);

        if first == second {
            self.forget_deps(old_len);
            self.result[nr] = first;
            self.state[nr] = State::Resolved;
            return first;
        }

        // No guess or both guesses are consistent: a paradox or a cycle.
        self.backup_rule(old_len);
        self.resolve(nr)
    }

    fn forget_deps(&mut self, from: usize) {
        for d in self.deps.drain(from..) {
            self.state[d] = State::Unresolved;
        }
    }

    fn backup_rule(&mut self, old_len: usize) {
        let cycle: Vec<usize> = self.deps.drain(old_len..).collect();
        let convoys: Vec<usize> = cycle
            .iter()
            .copied()
            .filter(|&o| matches!(self.orders[o], Order::Convoy { .. }))
            .collect();

        if convoys.is_empty() {
            // Circular movement: everybody moves.
            for &o in &cycle {
                if matches!(self.orders[o], Order::Move { .. }) {
                    self.result[o] = true;
                    self.state[o] = State::Resolved;
                } else {
                    self.state[o] = State::Unresolved;
                }
            }
        } else {
            // Convoy paradox, Szykman rule: the convoyed armies hold.
            for &c in &convoys {
                if let Order::Convoy { from, .. } = self.orders[c]
                    && let Some(army) = self.unit_at(from)
                {
                    self.paradox.insert(army);
                }
            }
            for &o in &cycle {
                self.state[o] = State::Unresolved;
            }
        }
    }

    fn adjudicate(&mut self, i: usize) -> bool {
        match self.orders[i] {
            Order::Move { .. } => self.move_succeeds(i),
            Order::SupportHold { .. } | Order::SupportMove { .. } => self.support_given(i),
            Order::Hold | Order::Convoy { .. } => !self.dislodged(i),
        }
    }

    fn moves_into(&self, p: ProvinceId) -> Vec<usize> {
        self.moves_to.get(&p).cloned().unwrap_or_default()
    }

    fn dislodged(&mut self, i: usize) -> bool {
        self.moves_into(self.provinces[i]).into_iter().any(|k| self.resolve(k))
    }

    fn move_succeeds(&mut self, i: usize) -> bool {
        let dest = self.dest(i).expect("move order");
        let attack = self.attack_strength(i);
        if attack == 0 {
            return false;
        }
        let defence = match self.head_to_head[i] {
            Some(j) => self.defend_strength(j),
            None => self.hold_strength(dest),
        };
        if attack <= defence {
            return false;
        }
        for k in self.moves_into(dest) {
            if k != i && attack <= self.prevent_strength(k) {
                return false;
            }
        }
        true
    }

    fn support_given(&mut self, s: usize) -> bool {
        let power = self.units[s].power;
        let aimed_at = match self.orders[s] {
            Order::SupportMove { to, .. } => Some(to),
            _ => None,
        };
        for k in self.moves_into(self.provinces[s]) {
            if self.units[k].power == power {
                continue;
            }
            if Some(self.provinces[k]) == aimed_at {
                // An attack from where the support is aimed only cuts it by
                // dislodging the supporter.
                if self.resolve(k) {
                    return false;
                }
            } else if self.path(k) {
                return false;
            }
        }
        true
    }

    /// Can the moving unit get to its destination at all (only in doubt for
    /// convoyed armies)?
    fn path(&mut self, i: usize) -> bool {
        if !self.by_convoy[i] {
            return true;
        }
        if self.paradox.contains(&i) || self.no_route.contains(&i) {
            return false;
        }
        let fleets = self.convoys[i].clone();
        let map = self.map;
        map.convoy_route(self.provinces[i], self.dest(i).expect("move order"), |sea| {
            fleets.get(&sea).is_some_and(|&j| self.resolve(j))
        })
    }

    fn successful_supports(&mut self, i: usize, except_power: Option<Power>) -> u32 {
        let mut n = 0;
        for s in self.supports[i].clone() {
            if Some(self.units[s].power) != except_power && self.resolve(s) {
                n += 1;
            }
        }
        n
    }

    fn hold_strength(&mut self, p: ProvinceId) -> u32 {
        match self.unit_at(p) {
            None => 0,
            Some(j) if matches!(self.orders[j], Order::Move { .. }) => {
                if self.resolve(j) {
                    0
                } else {
                    1
                }
            }
            Some(j) => 1 + self.successful_supports(j, None),
        }
    }

    fn attack_strength(&mut self, i: usize) -> u32 {
        if !self.path(i) {
            return 0;
        }
        let dest = self.dest(i).expect("move order");
        let Some(j) = self.unit_at(dest) else {
            return 1 + self.successful_supports(i, None);
        };
        let leaves = matches!(self.orders[j], Order::Move { .. }) && self.head_to_head[i] != Some(j) && self.resolve(j);
        if leaves {
            1 + self.successful_supports(i, None)
        } else if self.units[j].power == self.units[i].power {
            // Nobody dislodges their own units...
            0
        } else {
            // ...or helps anyone else do it.
            1 + self.successful_supports(i, Some(self.units[j].power))
        }
    }

    fn defend_strength(&mut self, i: usize) -> u32 {
        1 + self.successful_supports(i, None)
    }

    fn prevent_strength(&mut self, i: usize) -> u32 {
        if !self.path(i) {
            return 0;
        }
        // A unit that loses a head-to-head battle can't stop anyone else.
        if let Some(j) = self.head_to_head[i]
            && self.resolve(j)
        {
            return 0;
        }
        1 + self.successful_supports(i, None)
    }

    fn into_resolution(mut self) -> Resolution {
        let mut res = Resolution::default();
        for i in 0..self.units.len() {
            let p = self.provinces[i];
            let success = self.resolve(i);
            let has_path = self.path(i);
            let outcome = match self.orders[i] {
                _ if self.no_route.contains(&i) => Outcome::NoConvoy,
                Order::Move { .. } if success => Outcome::Success,
                Order::Move { .. } if !has_path => Outcome::NoConvoy,
                Order::Move { .. } => Outcome::Bounced,
                Order::SupportHold { .. } | Order::SupportMove { .. } | Order::Convoy { .. } if !self.matched[i] => {
                    Outcome::Void
                }
                Order::SupportHold { .. } | Order::SupportMove { .. } if !success => Outcome::Cut,
                _ => Outcome::Success,
            };
            res.orders.insert(p, self.orders[i]);
            res.outcomes.insert(p, outcome);

            let moved = matches!(self.orders[i], Order::Move { .. }) && success;
            if !moved && let Some(k) = self.moves_into(p).into_iter().find(|&k| self.result[k]) {
                res.dislodged.insert(
                    p,
                    Dislodgement {
                        attacker_from: self.provinces[k],
                        by_convoy: self.by_convoy[k],
                    },
                );
            }
        }
        let targets: Vec<ProvinceId> = self.moves_to.keys().copied().collect();
        for p in targets {
            let moves = self.moves_into(p);
            if moves.iter().all(|&k| !self.result[k]) && moves.into_iter().any(|k| self.prevent_strength(k) > 0) {
                res.contested.insert(p);
            }
        }
        res
    }
}
