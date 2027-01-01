//! Orders, both as the player wrote them ([`ParsedOrder`]) and after they
//! were checked against the board ([`Order`], [`RetreatOrder`],
//! [`AdjustmentOrder`]).

use crate::map::{Location, Map, ProvinceId, UnitType};

/// A unit as named in an order: where it is and, if the player said so,
/// what kind of unit it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitRef {
    pub unit_type: Option<UnitType>,
    pub location: Location,
}

/// An order with its province names resolved, not yet checked against the
/// position on the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParsedOrder {
    Hold {
        unit: UnitRef,
    },
    /// In a retreat phase a move is read as a retreat.
    Move {
        unit: UnitRef,
        to: Location,
        via_convoy: bool,
    },
    /// `to` is `None` for support to hold.
    Support {
        unit: UnitRef,
        supported: UnitRef,
        to: Option<Location>,
    },
    Convoy {
        unit: UnitRef,
        convoyed: UnitRef,
        to: Location,
    },
    Retreat {
        unit: UnitRef,
        to: Location,
    },
    Disband {
        unit: UnitRef,
    },
    Build {
        unit_type: UnitType,
        location: Location,
    },
    Waive,
}

/// A movement-phase order for the unit in some province. Orders of this type
/// are always legal for that unit; whether they succeed is up to the
/// adjudicator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Hold,
    Move { to: Location, via_convoy: bool },
    SupportHold { target: ProvinceId },
    SupportMove { from: ProvinceId, to: ProvinceId },
    Convoy { from: ProvinceId, to: ProvinceId },
}

impl Order {
    pub fn destination(&self) -> Option<ProvinceId> {
        match *self {
            Order::Move { to, .. } => Some(to.province),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetreatOrder {
    Retreat(Location),
    Disband,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdjustmentOrder {
    Build(UnitType, Location),
    Disband(ProvinceId),
    Waive,
}

/// Formats orders the way players write them: "A Par - Bur",
/// "F Nth C A Lon - Bel", "Build F StP/nc", ...
pub struct Notation<'m> {
    pub map: &'m Map,
}

impl Notation<'_> {
    pub fn unit(&self, unit_type: UnitType, at: Location) -> String {
        format!("{} {}", unit_type, self.map.display(at))
    }

    fn province(&self, p: ProvinceId) -> String {
        self.map.display(Location::new(p))
    }

    /// `unit_at` gives the type of the unit standing in a province, for the
    /// units mentioned in supports and convoys.
    pub fn order(
        &self,
        unit_type: UnitType,
        at: Location,
        order: &Order,
        unit_at: impl Fn(ProvinceId) -> Option<UnitType>,
    ) -> String {
        let me = self.unit(unit_type, at);
        let other = |p: ProvinceId| match unit_at(p) {
            Some(t) => format!("{} {}", t, self.province(p)),
            None => self.province(p),
        };
        match *order {
            Order::Hold => format!("{me} H"),
            Order::Move { to, via_convoy } => {
                let via = if via_convoy { " via convoy" } else { "" };
                format!("{me} - {}{via}", self.map.display(to))
            }
            Order::SupportHold { target } => format!("{me} S {}", other(target)),
            Order::SupportMove { from, to } => {
                format!("{me} S {} - {}", other(from), self.province(to))
            }
            Order::Convoy { from, to } => {
                format!("{me} C {} - {}", other(from), self.province(to))
            }
        }
    }

    pub fn retreat(&self, unit_type: UnitType, at: Location, order: &RetreatOrder) -> String {
        let me = self.unit(unit_type, at);
        match *order {
            RetreatOrder::Retreat(to) => format!("{me} R {}", self.map.display(to)),
            RetreatOrder::Disband => format!("{me} D"),
        }
    }

    pub fn adjustment(
        &self,
        order: &AdjustmentOrder,
        unit_at: impl Fn(ProvinceId) -> Option<(UnitType, Location)>,
    ) -> String {
        match *order {
            AdjustmentOrder::Build(t, at) => format!("Build {}", self.unit(t, at)),
            AdjustmentOrder::Disband(p) => match unit_at(p) {
                Some((t, at)) => format!("Disband {}", self.unit(t, at)),
                None => format!("Disband {}", self.province(p)),
            },
            AdjustmentOrder::Waive => "Waive".into(),
        }
    }
}
