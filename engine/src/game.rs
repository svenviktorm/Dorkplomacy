//! A game in progress: the board, the orders submitted so far, and moving
//! from one phase to the next.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::adjudicate::{Outcome, resolve_movement};
use crate::map::{Location, Map, Power, ProvinceId, Terrain, UnitType};
use crate::order::{AdjustmentOrder, Notation, Order, ParsedOrder, RetreatOrder, UnitRef};
use crate::parser::{OrderError, parse_orders};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unit {
    pub power: Power,
    pub unit_type: UnitType,
    pub location: Location,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Season {
    Spring,
    Fall,
    Winter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PhaseKind {
    Movement,
    Retreat,
    Adjustment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Phase {
    pub year: u16,
    pub season: Season,
    pub kind: PhaseKind,
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.kind {
            PhaseKind::Movement => "movement",
            PhaseKind::Retreat => "retreats",
            PhaseKind::Adjustment => "adjustments",
        };
        write!(f, "{:?} {} {kind}", self.season, self.year)
    }
}

/// A dislodged unit waiting to retreat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Retreating {
    pub unit: Unit,
    pub options: Vec<Location>,
}

/// What happened to one order when a phase was processed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderResult {
    pub power: Power,
    pub order: String,
    /// "ok", "moves", "bounced", "cut", "dislodged", ...; "NMR" (no moves
    /// received) for a unit that was given no order.
    pub result: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhaseReport {
    pub phase: Phase,
    pub results: Vec<OrderResult>,
}

/// An order the game accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accepted {
    pub line: usize,
    pub power: Power,
    /// The order in standard notation, e.g. "A Par - Bur".
    pub order: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Submission {
    pub accepted: Vec<Accepted>,
    pub errors: Vec<OrderError>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum GameError {
    #[error("the game is over, {0} won")]
    GameOver(String),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PendingOrders {
    movement: BTreeMap<ProvinceId, Order>,
    retreats: BTreeMap<ProvinceId, RetreatOrder>,
    adjustments: BTreeMap<Power, Vec<AdjustmentOrder>>,
}

/// An accepted order, before it is stored.
enum Valid {
    Movement(ProvinceId, Order),
    Retreat(ProvinceId, RetreatOrder),
    Adjustment(AdjustmentOrder),
}

/// Saved as JSON that carries the variant and lists units and orders in
/// standard notation (see `save.rs`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(into = "crate::save::GameFile", try_from = "crate::save::GameFile")]
pub struct Game {
    pub(crate) map: Arc<Map>,
    pub phase: Phase,
    pub units: BTreeMap<ProvinceId, Unit>,
    /// Units dislodged in the last movement phase, by where they were.
    pub dislodged: BTreeMap<ProvinceId, Retreating>,
    /// Owner of each owned supply center.
    pub centers: BTreeMap<ProvinceId, Power>,
    /// The power that last had a unit in each land province (starting with
    /// the home centers). Doesn't affect play; maps colour provinces by it.
    pub control: BTreeMap<ProvinceId, Power>,
    /// Where the units that can't move stand (see the variant's
    /// `immobile`); a unit is freed when it is dislodged.
    pub immobile: BTreeSet<ProvinceId>,
    pub winner: Option<Power>,
    pub history: Vec<PhaseReport>,
    pub(crate) orders: PendingOrders,
}

impl Game {
    /// A new game of the standard variant.
    pub fn standard() -> Self {
        Self::new(Map::standard())
    }

    /// A new game in the variant's first spring (usually 1901) with its
    /// starting position.
    pub fn new(map: Arc<Map>) -> Self {
        let units = map
            .starting_units()
            .iter()
            .map(|&(power, unit_type, location)| {
                (
                    location.province,
                    Unit {
                        power,
                        unit_type,
                        location,
                    },
                )
            })
            .collect();
        let centers = map.initial_centers().clone();
        let year = map.start_year();
        // Land owned at the start (`map.initial_control()`) isn't controlled
        // yet: maps stripe it in its owner's colour until a unit has been there.
        Self::with_position(
            map,
            Phase {
                year,
                season: Season::Spring,
                kind: PhaseKind::Movement,
            },
            units,
            centers,
        )
    }

    /// A game starting from an arbitrary position (used for tests and
    /// variants of the opening).
    pub fn with_position(
        map: Arc<Map>,
        phase: Phase,
        units: BTreeMap<ProvinceId, Unit>,
        centers: BTreeMap<ProvinceId, Power>,
    ) -> Self {
        let immobile = units.keys().filter(|&&p| map.province(p).immobile).copied().collect();
        let mut game = Game {
            map,
            phase,
            units,
            dislodged: BTreeMap::new(),
            control: centers.clone(),
            centers,
            immobile,
            winner: None,
            history: Vec::new(),
            orders: PendingOrders::default(),
        };
        game.update_control();
        game
    }

    /// Puts a different position on the board, as a sandbox does when you
    /// edit it: the phase (a movement phase in spring or fall, builds in
    /// winter), the units and who owns each supply center. Pending orders and
    /// dislodged units are dropped and nobody has won; the history and the
    /// colours of provinces nobody stands in are kept.
    pub fn set_position(
        &mut self,
        phase: Phase,
        units: impl IntoIterator<Item = Unit>,
        centers: BTreeMap<ProvinceId, Power>,
    ) -> Result<(), String> {
        let map = Arc::clone(&self.map);
        let n = Notation { map: &map };
        let expected = match phase.season {
            Season::Spring | Season::Fall => PhaseKind::Movement,
            Season::Winter => PhaseKind::Adjustment,
        };
        if phase.kind != expected {
            return Err(format!(
                "{:?} has no {:?} phase to start from",
                phase.season, phase.kind
            ));
        }
        let mut board = BTreeMap::new();
        for unit in units {
            if usize::from(unit.power.0) >= map.powers().count() {
                return Err("there is no such power".into());
            }
            if !map.is_valid_location(unit.unit_type, unit.location) {
                return Err(format!("{} can't stand there", n.unit(unit.unit_type, unit.location)));
            }
            if board.insert(unit.location.province, unit).is_some() {
                return Err(format!(
                    "there are two units in {}",
                    map.display(unit.location.province.into())
                ));
            }
        }
        if let Some(&p) = centers.keys().find(|&&p| !map.province(p).supply_center) {
            return Err(format!("{} isn't a supply center", map.display(p.into())));
        }
        if let Some(&power) = centers.values().find(|&&power| map.is_neutral(power)) {
            return Err(format!("{} can't own supply centers", map.power_name(power)));
        }
        // Units that can't move stay so if they are left where they were.
        let old = std::mem::take(&mut self.units);
        self.immobile
            .retain(|p| board.get(p).is_some_and(|u| old.get(p) == Some(u)));
        self.phase = phase;
        self.units = board;
        self.centers = centers;
        self.dislodged.clear();
        self.winner = None;
        self.orders = PendingOrders::default();
        self.update_control();
        Ok(())
    }

    /// Drops every power's pending orders.
    pub fn clear_all_orders(&mut self) {
        self.orders = PendingOrders::default();
    }

    /// Land provinces now occupied are controlled by the occupier.
    fn update_control(&mut self) {
        for (&p, unit) in &self.units {
            if !self.map.is_sea(p) {
                self.control.insert(p, unit.power);
            }
        }
    }

    pub fn map(&self) -> &Map {
        &self.map
    }

    /// The map, for keeping beyond the game's lifetime (e.g. in a renderer).
    pub fn shared_map(&self) -> Arc<Map> {
        Arc::clone(&self.map)
    }

    pub fn power_name(&self, power: Power) -> &str {
        self.map.power_name(power)
    }

    fn notation(&self) -> Notation<'_> {
        Notation { map: &self.map }
    }

    pub fn center_count(&self, power: Power) -> usize {
        self.centers.values().filter(|&&p| p == power).count()
    }

    pub fn unit_count(&self, power: Power) -> usize {
        self.units.values().filter(|u| u.power == power).count()
    }

    /// Builds (positive) or disbands (negative) a power is due in an
    /// adjustment phase. Always 0 for neutral powers.
    pub fn adjustment(&self, power: Power) -> i32 {
        if self.map.is_neutral(power) {
            return 0;
        }
        self.center_count(power) as i32 - self.unit_count(power) as i32
    }

    /// Where `power` could build right now: its home centers that it owns
    /// and that are empty (in variants where powers build anywhere: any
    /// such supply center).
    pub fn build_sites(&self, power: Power) -> Vec<ProvinceId> {
        let owned_and_empty = |p: &ProvinceId| self.centers.get(p) == Some(&power) && !self.units.contains_key(p);
        if self.map.build_anywhere() {
            self.map.supply_centers().filter(owned_and_empty).collect()
        } else {
            self.map.home_centers(power).filter(owned_and_empty).collect()
        }
    }

    /// Does `power` have anything to order in the current phase? Never true
    /// for neutral powers.
    pub fn has_orders_to_give(&self, power: Power) -> bool {
        if self.map.is_neutral(power) {
            return false;
        }
        match self.phase.kind {
            PhaseKind::Movement => self.unit_count(power) > 0,
            PhaseKind::Retreat => self.dislodged.values().any(|r| r.unit.power == power),
            PhaseKind::Adjustment => {
                let n = self.adjustment(power);
                n < 0 || n > 0 && !self.build_sites(power).is_empty()
            }
        }
    }

    // ----- Submitting orders ---------------------------------------------

    /// Submits `power`'s orders for the current phase as text, replacing any
    /// it submitted before. Orders that can't be parsed or aren't possible
    /// are returned as errors; the rest are kept.
    pub fn submit(&mut self, power: Power, text: &str) -> Submission {
        self.clear_orders(power);
        self.submit_lines(Some(power), text, false)
    }

    /// Adds `power`'s orders in `text` to those it submitted before. An
    /// order for a unit (or, in winter, a province) that already has one
    /// replaces it, as when a player sends their orders a few at a time.
    pub fn amend(&mut self, power: Power, text: &str) -> Submission {
        self.submit_lines(Some(power), text, true)
    }

    /// Submits orders for several powers at once, as a game master would.
    /// The power of each order is taken from labels ("England:") or else
    /// from the unit it is for. Orders are added to what was submitted
    /// before.
    pub fn submit_as_master(&mut self, text: &str) -> Submission {
        self.submit_lines(None, text, false)
    }

    /// Drops `power`'s pending orders.
    pub fn clear_orders(&mut self, power: Power) {
        let units = &self.units;
        self.orders.movement.retain(|p, _| units[p].power != power);
        let dislodged = &self.dislodged;
        self.orders.retreats.retain(|p, _| dislodged[p].unit.power != power);
        self.orders.adjustments.remove(&power);
    }

    /// Removes `power`'s order for the unit in `province` (or, in winter,
    /// its build or disband there). Returns the removed order.
    pub fn remove_order(&mut self, power: Power, province: ProvinceId) -> Option<String> {
        let old = self.orders_of(power);
        match self.phase.kind {
            PhaseKind::Movement => {
                if self.units.get(&province)?.power != power {
                    return None;
                }
                self.orders.movement.remove(&province)?;
            }
            PhaseKind::Retreat => {
                if self.dislodged.get(&province)?.unit.power != power {
                    return None;
                }
                self.orders.retreats.remove(&province)?;
            }
            PhaseKind::Adjustment => {
                let given = self.orders.adjustments.get_mut(&power)?;
                let at = given.iter().position(|o| adjustment_province(o) == Some(province))?;
                given.remove(at);
            }
        }
        let now = self.orders_of(power);
        old.into_iter().find(|o| !now.contains(o))
    }

    /// `power`'s units (in a retreat phase: dislodged units) that have no
    /// order yet, in standard notation. Empty in winter.
    pub fn unordered_units(&self, power: Power) -> Vec<String> {
        let n = self.notation();
        match self.phase.kind {
            PhaseKind::Movement => self
                .units
                .iter()
                .filter(|(p, u)| u.power == power && !self.orders.movement.contains_key(p))
                .map(|(_, u)| n.unit(u.unit_type, u.location))
                .collect(),
            PhaseKind::Retreat => self
                .dislodged
                .iter()
                .filter(|(p, r)| r.unit.power == power && !self.orders.retreats.contains_key(p))
                .map(|(_, r)| n.unit(r.unit.unit_type, r.unit.location))
                .collect(),
            PhaseKind::Adjustment => Vec::new(),
        }
    }

    /// In amend mode, makes room for `valid` by dropping the earlier order
    /// it replaces, unless that order came in the same submission.
    fn replace_earlier(&mut self, power: Power, valid: &Valid, fresh: &mut BTreeSet<ProvinceId>) {
        match valid {
            Valid::Movement(at, _) => {
                if fresh.insert(*at) {
                    self.orders.movement.remove(at);
                }
            }
            Valid::Retreat(at, _) => {
                if fresh.insert(*at) {
                    self.orders.retreats.remove(at);
                }
            }
            Valid::Adjustment(order) => {
                if let Some(p) = adjustment_province(order)
                    && fresh.insert(p)
                    && let Some(given) = self.orders.adjustments.get_mut(&power)
                {
                    given.retain(|o| adjustment_province(o) != Some(p));
                }
            }
        }
    }

    fn submit_lines(&mut self, submitter: Option<Power>, text: &str, amend: bool) -> Submission {
        let mut submission = Submission::default();
        let mut fresh = BTreeSet::new();
        for parsed in parse_orders(self.map(), text) {
            let parsed = match parsed {
                Ok(p) => p,
                Err(e) => {
                    submission.errors.push(e);
                    continue;
                }
            };
            let error = |message: String| OrderError {
                line: parsed.line,
                text: parsed.text.clone(),
                message,
            };
            let power = match (submitter, parsed.power) {
                (Some(s), Some(l)) if s != l => {
                    let (s, l) = (self.power_name(s), self.power_name(l));
                    submission.errors.push(error(format!("you are {s}, not {l}")));
                    continue;
                }
                (s, l) => s.or(l),
            };
            match self.validate(power, &parsed.order).and_then(|(power, v)| {
                if amend {
                    self.replace_earlier(power, &v, &mut fresh);
                }
                self.store(power, v)
            }) {
                Ok((power, order)) => submission.accepted.push(Accepted {
                    line: parsed.line,
                    power,
                    order,
                }),
                Err(message) => submission.errors.push(error(message)),
            }
        }
        submission
    }

    /// Stores a valid order, unless it clashes with one already given.
    /// Returns the order in standard notation.
    fn store(&mut self, power: Power, valid: Valid) -> Result<(Power, String), String> {
        let map = Arc::clone(&self.map);
        let n = Notation { map: &map };
        let name = map.power_name(power);
        match valid {
            Valid::Movement(at, order) => {
                let unit = self.units[&at];
                let text = n.order(unit.unit_type, unit.location, &order, |p| {
                    self.units.get(&p).map(|u| u.unit_type)
                });
                if self.orders.movement.contains_key(&at) {
                    return Err(format!(
                        "{} already has an order",
                        n.unit(unit.unit_type, unit.location)
                    ));
                }
                self.orders.movement.insert(at, order);
                Ok((power, text))
            }
            Valid::Retreat(at, order) => {
                let unit = self.dislodged[&at].unit;
                let text = n.retreat(unit.unit_type, unit.location, &order);
                if self.orders.retreats.contains_key(&at) {
                    return Err(format!(
                        "{} already has an order",
                        n.unit(unit.unit_type, unit.location)
                    ));
                }
                self.orders.retreats.insert(at, order);
                Ok((power, text))
            }
            Valid::Adjustment(order) => {
                let text = n.adjustment(&order, |p| self.units.get(&p).map(|u| (u.unit_type, u.location)));
                let due = self.adjustment(power);
                let given = self.orders.adjustments.get(&power).map_or(&[][..], Vec::as_slice);
                match adjustment_province(&order) {
                    Some(p) if given.iter().any(|o| adjustment_province(o) == Some(p)) => {
                        return Err(format!("there is already an order for {}", map.display(p.into())));
                    }
                    _ => {}
                }
                match order {
                    AdjustmentOrder::Build(..) | AdjustmentOrder::Waive if given.len() as i32 >= due => {
                        return Err(format!("{name} may only build {} unit(s)", due.max(0)));
                    }
                    AdjustmentOrder::Disband(_) if given.len() as i32 >= -due => {
                        return Err(format!("{name} only has to disband {} unit(s)", (-due).max(0)));
                    }
                    _ => {}
                }
                self.orders.adjustments.entry(power).or_default().push(order);
                Ok((power, text))
            }
        }
    }

    /// The orders `power` has submitted for this phase, in standard notation.
    pub fn orders_of(&self, power: Power) -> Vec<String> {
        let n = self.notation();
        let unit_type = |p: ProvinceId| self.units.get(&p).map(|u| u.unit_type);
        match self.phase.kind {
            PhaseKind::Movement => self
                .orders
                .movement
                .iter()
                .filter(|(p, _)| self.units[p].power == power)
                .map(|(p, o)| n.order(self.units[p].unit_type, self.units[p].location, o, unit_type))
                .collect(),
            PhaseKind::Retreat => self
                .orders
                .retreats
                .iter()
                .filter(|(p, _)| self.dislodged[p].unit.power == power)
                .map(|(p, o)| n.retreat(self.dislodged[p].unit.unit_type, self.dislodged[p].unit.location, o))
                .collect(),
            PhaseKind::Adjustment => self
                .orders
                .adjustments
                .get(&power)
                .into_iter()
                .flatten()
                .map(|o| n.adjustment(o, |p| self.units.get(&p).map(|u| (u.unit_type, u.location))))
                .collect(),
        }
    }

    // ----- Validation ----------------------------------------------------

    fn validate(&self, power: Option<Power>, order: &ParsedOrder) -> Result<(Power, Valid), String> {
        if let Some(winner) = self.winner {
            return Err(format!("the game is over, {} won", self.power_name(winner)));
        }
        match self.phase.kind {
            PhaseKind::Movement => self.validate_movement(power, order),
            PhaseKind::Retreat => self.validate_retreat(power, order),
            PhaseKind::Adjustment => self.validate_adjustment(power, order),
        }
    }

    /// Finds the unit an order is for and checks it matches what the player
    /// said and belongs to them.
    fn find_unit(
        &self,
        units: impl Fn(ProvinceId) -> Option<Unit>,
        power: Option<Power>,
        r: &UnitRef,
    ) -> Result<Unit, String> {
        let map = self.map();
        let place = &map.province(r.location.province).name;
        let unit = units(r.location.province).ok_or_else(|| format!("there is no unit in {place}"))?;
        check_unit_ref(map, &unit, r)?;
        if map.is_neutral(unit.power) {
            return Err(format!(
                "the unit in {place} is {}: nobody orders it, it always holds",
                self.power_name(unit.power)
            ));
        }
        if let Some(power) = power
            && power != unit.power
        {
            return Err(format!(
                "the unit in {place} belongs to {}",
                self.power_name(unit.power)
            ));
        }
        Ok(unit)
    }

    fn validate_movement(&self, power: Option<Power>, order: &ParsedOrder) -> Result<(Power, Valid), String> {
        let map = self.map();
        let n = self.notation();
        let board = |p| self.units.get(&p).copied();
        let unit_ref = match order {
            ParsedOrder::Hold { unit }
            | ParsedOrder::Move { unit, .. }
            | ParsedOrder::Support { unit, .. }
            | ParsedOrder::Convoy { unit, .. } => unit,
            ParsedOrder::Retreat { .. } => return Err("retreats are only ordered after a unit is dislodged".into()),
            ParsedOrder::Disband { .. } | ParsedOrder::Build { .. } | ParsedOrder::Waive => {
                return Err("builds and disbands are only ordered in winter".into());
            }
        };
        let unit = self.find_unit(board, power, unit_ref)?;
        let at = unit.location.province;
        let me = n.unit(unit.unit_type, unit.location);

        let stuck = |p: ProvinceId, who: &str| {
            format!(
                "{who} can't move: it stays in {} until it is dislodged",
                map.province(p).name
            )
        };
        let order = match *order {
            ParsedOrder::Hold { .. } => Order::Hold,
            ParsedOrder::Move { .. } if self.immobile.contains(&at) => return Err(stuck(at, &me)),
            ParsedOrder::Move { to, via_convoy, .. } => {
                let fleet_at = |sea| self.units.get(&sea).is_some_and(|u| u.unit_type == UnitType::Fleet);
                move_order(map, &unit, to, via_convoy, fleet_at)?
            }
            ParsedOrder::Support { supported, to, .. } => {
                let target = supported.location.province;
                if target == at {
                    return Err("a unit cannot support itself".into());
                }
                // Neutral units may be supported, so they are looked up
                // without `find_unit`'s check.
                let other =
                    board(target).ok_or_else(|| format!("there is no unit in {}", map.province(target).name))?;
                check_unit_ref(map, &other, &supported)?;
                let them = n.unit(other.unit_type, other.location);
                match to {
                    None => {
                        if !map.can_reach(unit.unit_type, unit.location, target) {
                            return Err(format!(
                                "{me} cannot reach {}, so it cannot support {them} there",
                                map.display(target.into())
                            ));
                        }
                        Order::SupportHold { target }
                    }
                    Some(dest) => {
                        let dest = dest.province;
                        let dest_name = map.display(dest.into());
                        if dest == at {
                            return Err(format!("{me} cannot support a move into its own province"));
                        }
                        if !map.can_reach(unit.unit_type, unit.location, dest) {
                            return Err(format!(
                                "{me} cannot reach {dest_name}, so it cannot support a move there"
                            ));
                        }
                        if dest == target || !can_ever_move(map, &other, dest) {
                            return Err(format!("{them} cannot move to {dest_name}"));
                        }
                        if self.immobile.contains(&target) {
                            return Err(stuck(target, &them));
                        }
                        if map.is_neutral(other.power) {
                            return Err(format!("{them} is neutral: it only holds"));
                        }
                        Order::SupportMove { from: target, to: dest }
                    }
                }
            }
            ParsedOrder::Convoy { convoyed, to, .. } => {
                if unit.unit_type != UnitType::Fleet || !map.is_sea(at) {
                    return Err("only fleets at sea can convoy".into());
                }
                let other = self.find_unit(board, None, &convoyed)?;
                if other.unit_type != UnitType::Army {
                    return Err("only armies can be convoyed".into());
                }
                let from = other.location.province;
                if self.immobile.contains(&from) {
                    return Err(stuck(from, &n.unit(other.unit_type, other.location)));
                }
                let fleets_at_sea =
                    |sea| sea == at || self.units.get(&sea).is_some_and(|u| u.unit_type == UnitType::Fleet);
                if !map.convoy_route(from, to.province, fleets_at_sea) {
                    return Err(format!(
                        "there is no chain of fleets that could convoy {} to {}",
                        n.unit(other.unit_type, other.location),
                        map.display(to.province.into())
                    ));
                }
                Order::Convoy { from, to: to.province }
            }
            _ => unreachable!(),
        };
        Ok((unit.power, Valid::Movement(at, order)))
    }

    fn validate_retreat(&self, power: Option<Power>, order: &ParsedOrder) -> Result<(Power, Valid), String> {
        let map = self.map();
        let dislodged = |p| self.dislodged.get(&p).map(|r| r.unit);
        let (unit_ref, to) = match *order {
            ParsedOrder::Retreat { unit, to } | ParsedOrder::Move { unit, to, .. } => (unit, Some(to)),
            ParsedOrder::Disband { unit } => (unit, None),
            ParsedOrder::Hold { unit } | ParsedOrder::Support { unit, .. } | ParsedOrder::Convoy { unit, .. }
                if !self.dislodged.contains_key(&unit.location.province) =>
            {
                return Err("only dislodged units are ordered now".into());
            }
            _ => return Err("dislodged units can only retreat or disband".into()),
        };
        let unit = self.find_unit(dislodged, power, &unit_ref)?;
        let at = unit.location.province;
        let Some(to) = to else {
            return Ok((unit.power, Valid::Retreat(at, RetreatOrder::Disband)));
        };
        let options = &self.dislodged[&at].options;
        let fits = |l: &&Location| l.province == to.province && (to.coast.is_none() || l.coast == to.coast);
        let matching: Vec<Location> = options.iter().filter(fits).copied().collect();
        match matching.as_slice() {
            [only] => Ok((unit.power, Valid::Retreat(at, RetreatOrder::Retreat(*only)))),
            [] => {
                let list: Vec<String> = options.iter().map(|&l| map.display(l)).collect();
                Err(if list.is_empty() {
                    "this unit has nowhere to retreat to and must disband".into()
                } else {
                    format!("cannot retreat to {}; possible: {}", map.display(to), list.join(", "))
                })
            }
            _ => Err(format!(
                "say which coast of {} to retreat to",
                map.province(to.province).name
            )),
        }
    }

    fn validate_adjustment(&self, power: Option<Power>, order: &ParsedOrder) -> Result<(Power, Valid), String> {
        let map = self.map();
        let need_power =
            || power.ok_or_else(|| "say which power this order is for (e.g. \"France: Build A Par\")".to_string());
        match *order {
            ParsedOrder::Build { unit_type, location } => {
                let power = need_power()?;
                let power_name = self.power_name(power);
                let p = location.province;
                let name = &map.province(p).name;
                if self.adjustment(power) <= 0 {
                    return Err(format!("{power_name} has no builds"));
                }
                if map.build_anywhere() {
                    if !map.province(p).supply_center {
                        return Err(format!("{name} is not a supply center"));
                    }
                } else if map.province(p).home != Some(power) {
                    return Err(format!("{name} is not a home supply center of {power_name}"));
                }
                if self.centers.get(&p) != Some(&power) {
                    return Err(format!("{power_name} does not control {name}"));
                }
                if self.units.contains_key(&p) {
                    return Err(format!("{name} is occupied"));
                }
                let location = match unit_type {
                    UnitType::Army => Location::new(p),
                    UnitType::Fleet if map.province(p).terrain != Terrain::Coastal => {
                        return Err(format!("fleets cannot be built in {name}"));
                    }
                    UnitType::Fleet if map.has_split_coasts(p) && location.coast.is_none() => {
                        return Err(format!("say which coast of {name} to build the fleet on"));
                    }
                    UnitType::Fleet => location,
                };
                Ok((power, Valid::Adjustment(AdjustmentOrder::Build(unit_type, location))))
            }
            ParsedOrder::Disband { unit } => {
                let unit = self.find_unit(|p| self.units.get(&p).copied(), power, &unit)?;
                if self.adjustment(unit.power) >= 0 {
                    return Err(format!("{} has no units to disband", self.power_name(unit.power)));
                }
                Ok((
                    unit.power,
                    Valid::Adjustment(AdjustmentOrder::Disband(unit.location.province)),
                ))
            }
            ParsedOrder::Waive => {
                let power = need_power()?;
                if self.adjustment(power) <= 0 {
                    return Err(format!("{} has no builds to waive", self.power_name(power)));
                }
                Ok((power, Valid::Adjustment(AdjustmentOrder::Waive)))
            }
            _ => Err("only builds, disbands and waives are ordered in winter".into()),
        }
    }

    // ----- Processing ----------------------------------------------------

    /// Adjudicates the current phase with the orders submitted so far
    /// (units without orders hold, retreat-less units disband, missing
    /// builds are waived and missing disbands are chosen by the rules), then
    /// moves on to the next phase that needs orders.
    pub fn process(&mut self) -> Result<&PhaseReport, GameError> {
        if let Some(winner) = self.winner {
            return Err(GameError::GameOver(self.power_name(winner).to_string()));
        }
        let mut results = match self.phase.kind {
            PhaseKind::Movement => self.process_movement(),
            PhaseKind::Retreat => self.process_retreats(),
            PhaseKind::Adjustment => self.process_adjustments(),
        };
        results.sort_by_key(|r| r.power);
        self.history.push(PhaseReport {
            phase: self.phase,
            results,
        });
        self.orders = PendingOrders::default();
        self.update_control();
        self.advance();
        Ok(self.history.last().expect("just pushed"))
    }

    fn process_movement(&mut self) -> Vec<OrderResult> {
        let map = Arc::clone(&self.map);
        let map = &*map;
        let n = Notation { map };
        let res = resolve_movement(map, &self.units, &self.orders.movement);

        let mut results = Vec::new();
        let mut board = BTreeMap::new();
        let mut dislodged = Vec::new();
        for (&p, &unit) in &self.units {
            let given = self.orders.movement.get(&p).copied();
            let order = given.unwrap_or(Order::Hold);
            let mut result = match res.outcomes[&p] {
                _ if map.is_neutral(unit.power) => "holds",
                _ if given.is_none() => "NMR",
                Outcome::Success if matches!(order, Order::Move { .. }) => "moves",
                Outcome::Success => "ok",
                Outcome::Bounced => "bounced",
                Outcome::NoConvoy => "no convoy",
                Outcome::Cut => "cut",
                Outcome::Void => "void",
            }
            .to_string();
            if let Some(d) = res.dislodged.get(&p) {
                result.push_str(", dislodged");
                dislodged.push((p, unit, *d));
            } else if res.moved(p) {
                let Order::Move { to, .. } = res.orders[&p] else {
                    unreachable!()
                };
                board.insert(to.province, Unit { location: to, ..unit });
            } else {
                board.insert(p, unit);
            }
            let text = n.order(unit.unit_type, unit.location, &order, |q| {
                self.units.get(&q).map(|u| u.unit_type)
            });
            results.push(OrderResult {
                power: unit.power,
                order: text,
                result,
            });
        }

        // Units that couldn't move are freed once dislodged.
        self.immobile
            .retain(|p| !res.dislodged.contains_key(p) && !res.moved(*p));
        self.dislodged.clear();
        for (p, unit, d) in dislodged {
            let candidates: Vec<Location> = match unit.unit_type {
                // Neutral units don't retreat.
                _ if map.is_neutral(unit.power) => Vec::new(),
                UnitType::Army => map.army_neighbours(p).iter().map(|&q| Location::new(q)).collect(),
                UnitType::Fleet => map.fleet_neighbours(unit.location).to_vec(),
            };
            let options = candidates
                .into_iter()
                .filter(|l| {
                    !board.contains_key(&l.province)
                        && !res.contested.contains(&l.province)
                        && (l.province != d.attacker_from || d.by_convoy)
                })
                .collect();
            self.dislodged.insert(p, Retreating { unit, options });
        }
        self.units = board;
        results
    }

    fn process_retreats(&mut self) -> Vec<OrderResult> {
        let map = Arc::clone(&self.map);
        let n = Notation { map: &map };
        let mut targets: HashMap<ProvinceId, usize> = HashMap::new();
        for order in self.orders.retreats.values() {
            if let RetreatOrder::Retreat(to) = order {
                *targets.entry(to.province).or_default() += 1;
            }
        }
        let mut results = Vec::new();
        for (p, r) in std::mem::take(&mut self.dislodged) {
            let given = self.orders.retreats.get(&p).copied();
            let order = given.unwrap_or(RetreatOrder::Disband);
            let result = match order {
                _ if given.is_none() => "NMR, disbanded",
                RetreatOrder::Retreat(to) if targets[&to.province] == 1 => {
                    self.units.insert(to.province, Unit { location: to, ..r.unit });
                    "ok"
                }
                RetreatOrder::Retreat(_) => "bounced, disbanded",
                RetreatOrder::Disband => "disbanded",
            };
            results.push(OrderResult {
                power: r.unit.power,
                order: n.retreat(r.unit.unit_type, r.unit.location, &order),
                result: result.into(),
            });
        }
        results
    }

    fn process_adjustments(&mut self) -> Vec<OrderResult> {
        let map = Arc::clone(&self.map);
        let n = Notation { map: &map };
        let mut results = Vec::new();
        for power in map.powers() {
            let due = self.adjustment(power);
            let orders = self.orders.adjustments.get(&power).cloned().unwrap_or_default();
            let unit_at =
                |units: &BTreeMap<ProvinceId, Unit>, p: ProvinceId| units.get(&p).map(|u| (u.unit_type, u.location));
            let mut disbanded = 0;
            for order in &orders {
                let text = n.adjustment(order, |p| unit_at(&self.units, p));
                let result = match *order {
                    AdjustmentOrder::Build(unit_type, location) => {
                        self.units.insert(
                            location.province,
                            Unit {
                                power,
                                unit_type,
                                location,
                            },
                        );
                        "built"
                    }
                    AdjustmentOrder::Disband(p) => {
                        self.units.remove(&p);
                        disbanded += 1;
                        "disbanded"
                    }
                    AdjustmentOrder::Waive => "ok",
                };
                results.push(OrderResult {
                    power,
                    order: text,
                    result: result.into(),
                });
            }
            if due < 0 {
                for p in self.civil_disorder(power, (-due - disbanded).max(0) as usize) {
                    let text = n.adjustment(&AdjustmentOrder::Disband(p), |p| unit_at(&self.units, p));
                    self.units.remove(&p);
                    results.push(OrderResult {
                        power,
                        order: text,
                        result: "disbanded (civil disorder)".into(),
                    });
                }
            }
        }
        self.immobile.retain(|p| self.units.contains_key(p));
        results
    }

    /// Picks the units to disband when a power did not order enough
    /// disbands: those farthest from its owned home centers (where powers
    /// build anywhere: from any center it owns), fleets before armies, then
    /// alphabetically by province.
    ///
    /// Distance counts moves: for armies through any province (as if
    /// convoyed), for fleets along the coasts and seas.
    fn civil_disorder(&self, power: Power, count: usize) -> Vec<ProvinceId> {
        let map = self.map();
        let owned = |p: &ProvinceId| self.centers.get(p) == Some(&power);
        let mut homes: Vec<ProvinceId> = if map.build_anywhere() {
            map.supply_centers().filter(owned).collect()
        } else {
            map.home_centers(power).filter(owned).collect()
        };
        if homes.is_empty() {
            homes = map.home_centers(power).collect();
        }
        let distance = |unit: &Unit| -> u32 {
            match unit.unit_type {
                UnitType::Fleet => bfs(
                    unit.location,
                    |l| map.fleet_neighbours(l).to_vec(),
                    |l| homes.contains(&l.province),
                )
                .or_else(|| bfs(unit.location.province, |p| map.neighbours(p), |p| homes.contains(p))),
                UnitType::Army => bfs(unit.location.province, |p| map.neighbours(p), |p| homes.contains(p)),
            }
            .unwrap_or(u32::MAX)
        };
        let mut units: Vec<(&ProvinceId, &Unit)> = self.units.iter().filter(|(_, u)| u.power == power).collect();
        units.sort_by_key(|(p, u)| {
            (
                std::cmp::Reverse(distance(u)),
                u.unit_type == UnitType::Army,
                map.province(**p).name.as_str(),
            )
        });
        units.into_iter().take(count).map(|(p, _)| *p).collect()
    }

    // ----- Phase sequence ------------------------------------------------

    fn advance(&mut self) {
        let Phase { year, season, kind } = self.phase;
        self.phase = match (season, kind) {
            (Season::Spring, PhaseKind::Movement) | (Season::Fall, PhaseKind::Movement) => Phase {
                year,
                season,
                kind: PhaseKind::Retreat,
            },
            (Season::Spring, PhaseKind::Retreat) => Phase {
                year,
                season: Season::Fall,
                kind: PhaseKind::Movement,
            },
            (Season::Fall, PhaseKind::Retreat) => Phase {
                year,
                season: Season::Winter,
                kind: PhaseKind::Adjustment,
            },
            _ => Phase {
                year: year + 1,
                season: Season::Spring,
                kind: PhaseKind::Movement,
            },
        };
        match self.phase.kind {
            PhaseKind::Retreat => self.disband_units_without_retreats(),
            PhaseKind::Adjustment => self.update_centers(),
            PhaseKind::Movement => {}
        }
        // Skip phases nobody has anything to do in.
        if self.winner.is_none()
            && self.phase.kind != PhaseKind::Movement
            && !self.map.powers().any(|p| self.has_orders_to_give(p))
        {
            self.advance();
        }
    }

    /// Dislodged units with nowhere to go are removed straight away.
    fn disband_units_without_retreats(&mut self) {
        let map = Arc::clone(&self.map);
        let n = Notation { map: &map };
        let stuck: Vec<ProvinceId> = self
            .dislodged
            .iter()
            .filter(|(_, r)| r.options.is_empty())
            .map(|(p, _)| *p)
            .collect();
        let report = self.history.last_mut().expect("retreats follow a movement phase");
        for p in stuck {
            let r = self.dislodged.remove(&p).expect("listed above");
            let result = if map.is_neutral(r.unit.power) {
                "disbanded (neutral units don't retreat)"
            } else {
                "disbanded (no retreat possible)"
            };
            report.results.push(OrderResult {
                power: r.unit.power,
                order: n.retreat(r.unit.unit_type, r.unit.location, &RetreatOrder::Disband),
                result: result.into(),
            });
        }
    }

    /// After the fall turn, every supply center is owned by whoever occupies
    /// it (neutral units take nothing). A power wins with enough centers,
    /// if it also owns those the variant requires.
    fn update_centers(&mut self) {
        for (&p, unit) in &self.units {
            if self.map.province(p).supply_center && !self.map.is_neutral(unit.power) {
                self.centers.insert(p, unit.power);
            }
        }
        self.winner = self.map.playable_powers().find(|&p| {
            self.center_count(p) >= self.map.victory_centers()
                && self
                    .map
                    .victory_requires()
                    .iter()
                    .all(|c| self.centers.get(c) == Some(&p))
        });
    }

    // ----- Display -------------------------------------------------------

    /// A plain-text overview of the position.
    pub fn describe(&self) -> String {
        let map = self.map();
        let n = self.notation();
        let mut out = format!("{}\n", self.phase);
        if let Some(w) = self.winner {
            out += &format!("{} has won!\n", self.power_name(w));
        }
        for power in map.powers() {
            let units: Vec<String> = self
                .units
                .values()
                .filter(|u| u.power == power)
                .map(|u| n.unit(u.unit_type, u.location))
                .collect();
            let centers: Vec<&str> = self
                .centers
                .iter()
                .filter(|&(_, &p)| p == power)
                .map(|(&c, _)| map.abbr(c))
                .collect();
            out += &format!(
                "{:8} {:2} centers ({})\n         units: {}\n",
                self.power_name(power),
                centers.len(),
                centers.join(" "),
                units.join(", ")
            );
            match self.phase.kind {
                PhaseKind::Retreat => {
                    for r in self.dislodged.values().filter(|r| r.unit.power == power) {
                        let options: Vec<String> = r.options.iter().map(|&l| map.display(l)).collect();
                        out += &format!(
                            "         dislodged: {} (may retreat to: {})\n",
                            n.unit(r.unit.unit_type, r.unit.location),
                            if options.is_empty() {
                                "nowhere".into()
                            } else {
                                options.join(", ")
                            }
                        );
                    }
                }
                PhaseKind::Adjustment => match self.adjustment(power) {
                    0 => {}
                    d if d > 0 => {
                        let sites: Vec<&str> = self.build_sites(power).into_iter().map(|p| map.abbr(p)).collect();
                        out += &format!("         may build {d} (in: {})\n", sites.join(" "));
                    }
                    d => out += &format!("         must disband {}\n", -d),
                },
                PhaseKind::Movement => {}
            }
        }
        out
    }
}

/// The province a build or disband is in.
fn adjustment_province(order: &AdjustmentOrder) -> Option<ProvinceId> {
    match *order {
        AdjustmentOrder::Build(_, l) => Some(l.province),
        AdjustmentOrder::Disband(p) => Some(p),
        AdjustmentOrder::Waive => None,
    }
}

/// Checks the unit type a player gave against the actual unit. A wrong coast
/// is ignored: there is only one unit in a province, so it is clear which
/// one is meant.
fn check_unit_ref(map: &Map, unit: &Unit, r: &UnitRef) -> Result<(), String> {
    let place = &map.province(unit.location.province).name;
    if let Some(t) = r.unit_type
        && t != unit.unit_type
    {
        let (is, not) = match unit.unit_type {
            UnitType::Army => ("an army", "a fleet"),
            UnitType::Fleet => ("a fleet", "an army"),
        };
        return Err(format!("the unit in {place} is {is}, not {not}"));
    }
    Ok(())
}

/// Checks a move order and fills in the coast for fleets where it is clear.
/// Armies may only order a move by sea if there are fleets that could
/// convoy them.
pub(crate) fn move_order(
    map: &Map,
    unit: &Unit,
    to: Location,
    via_convoy: bool,
    fleet_at: impl FnMut(ProvinceId) -> bool,
) -> Result<Order, String> {
    let from = unit.location;
    let from_name = map.display(from);
    let to_name = &map.province(to.province).name;
    if to.province == from.province {
        return Err("a unit cannot move to where it already is".into());
    }
    match unit.unit_type {
        UnitType::Army => {
            if map.is_sea(to.province) {
                return Err("armies cannot move to sea".into());
            }
            let to = Location::new(to.province);
            let adjacent = map.army_adjacent(from.province, to.province);
            if !adjacent && !map.convoy_route_exists(from.province, to.province) {
                return Err(format!("{from_name} is not next to {to_name}"));
            }
            if (via_convoy || !adjacent) && !map.convoy_route(from.province, to.province, fleet_at) {
                return Err(format!(
                    "there are no fleets that could convoy {from_name} to {to_name}"
                ));
            }
            Ok(Order::Move { to, via_convoy })
        }
        UnitType::Fleet => {
            if via_convoy {
                return Err("only armies can be convoyed".into());
            }
            let targets = map.fleet_targets(from, to.province);
            let target = match (to.coast, targets.as_slice()) {
                (Some(_), t) if t.contains(&to) => to,
                (Some(_), _) => return Err(format!("F {from_name} cannot reach {}", map.display(to))),
                (None, []) => return Err(format!("F {from_name} cannot reach {to_name}")),
                (None, [only]) => *only,
                (None, _) => return Err(format!("say which coast of {to_name} to move to")),
            };
            Ok(Order::Move {
                to: target,
                via_convoy: false,
            })
        }
    }
}

/// Could this unit possibly move to `to`, by land, along the coast or by
/// convoy?
pub(crate) fn can_ever_move(map: &Map, unit: &Unit, to: ProvinceId) -> bool {
    match unit.unit_type {
        UnitType::Army => {
            map.army_adjacent(unit.location.province, to) || map.convoy_route_exists(unit.location.province, to)
        }
        UnitType::Fleet => !map.fleet_targets(unit.location, to).is_empty(),
    }
}

/// Breadth-first search; returns the number of steps to the nearest node
/// satisfying `goal`.
fn bfs<N, I>(start: N, next: impl Fn(N) -> I, goal: impl Fn(&N) -> bool) -> Option<u32>
where
    N: Copy + Eq + std::hash::Hash,
    I: IntoIterator<Item = N>,
{
    let mut seen = std::collections::HashSet::from([start]);
    let mut queue = VecDeque::from([(start, 0)]);
    while let Some((node, d)) = queue.pop_front() {
        if goal(&node) {
            return Some(d);
        }
        for n in next(node) {
            if seen.insert(n) {
                queue.push_back((n, d + 1));
            }
        }
    }
    None
}
