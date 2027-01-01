//! The game board: powers, provinces, coasts and adjacencies.
//!
//! A [`Map`] is loaded from a variant file (see [`crate::variant`]); the
//! standard map ships with the engine from `variants/standard/variant.json`.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};

use crate::variant::{VariantError, VariantFile};

/// A power, by its position in the variant's list of powers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Power(pub u8);

/// The powers of the standard map.
pub mod standard {
    use super::Power;

    pub const AUSTRIA: Power = Power(0);
    pub const ENGLAND: Power = Power(1);
    pub const FRANCE: Power = Power(2);
    pub const GERMANY: Power = Power(3);
    pub const ITALY: Power = Power(4);
    pub const RUSSIA: Power = Power(5);
    pub const TURKEY: Power = Power(6);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerInfo {
    /// The key used in the variant file, e.g. "FRA".
    pub key: String,
    /// The name players see, e.g. "France".
    pub name: String,
    pub color: Option<String>,
    /// Units nobody plays: they always hold, are disbanded when dislodged
    /// and never own supply centers, adjust or win.
    pub neutral: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UnitType {
    Army,
    Fleet,
}

impl UnitType {
    pub fn letter(self) -> char {
        match self {
            UnitType::Army => 'A',
            UnitType::Fleet => 'F',
        }
    }

    /// "A", "F", "army", "Fleet", ...
    pub fn from_name(s: &str) -> Option<UnitType> {
        match s.to_lowercase().as_str() {
            "a" | "army" => Some(UnitType::Army),
            "f" | "fleet" => Some(UnitType::Fleet),
            _ => None,
        }
    }
}

impl fmt::Display for UnitType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.letter())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Coast {
    North,
    South,
    East,
    West,
}

impl Coast {
    pub fn abbr(self) -> &'static str {
        match self {
            Coast::North => "nc",
            Coast::South => "sc",
            Coast::East => "ec",
            Coast::West => "wc",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Coast::North => "north coast",
            Coast::South => "south coast",
            Coast::East => "east coast",
            Coast::West => "west coast",
        }
    }

    /// Parses "nc", "north", "north coast", "N.C." and the like.
    pub fn from_name(s: &str) -> Option<Coast> {
        let s: String = s
            .chars()
            .filter(|c| c.is_alphabetic())
            .collect::<String>()
            .to_lowercase();
        let s = s.strip_suffix("coast").unwrap_or(&s);
        match s {
            "nc" | "n" | "north" => Some(Coast::North),
            "sc" | "s" | "south" => Some(Coast::South),
            "ec" | "e" | "east" => Some(Coast::East),
            "wc" | "w" | "west" => Some(Coast::West),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terrain {
    /// Land with no coast: armies only.
    Inland,
    /// Land with a coast: armies and fleets.
    Coastal,
    /// Water: fleets only.
    Sea,
}

/// Index of a province in its [`Map`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProvinceId(pub u16);

/// A place a unit can stand on: a province plus, for provinces with split
/// coasts (Spain, St Petersburg, Bulgaria), which coast a fleet is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Location {
    pub province: ProvinceId,
    pub coast: Option<Coast>,
}

impl Location {
    pub fn new(province: ProvinceId) -> Self {
        Location { province, coast: None }
    }

    pub fn with_coast(province: ProvinceId, coast: Coast) -> Self {
        Location {
            province,
            coast: Some(coast),
        }
    }
}

impl From<ProvinceId> for Location {
    fn from(province: ProvinceId) -> Self {
        Location::new(province)
    }
}

#[derive(Clone, Debug)]
pub struct Province {
    /// The abbreviation as shown to players, e.g. "Par" or "StP".
    pub abbr: String,
    pub name: String,
    pub terrain: Terrain,
    pub supply_center: bool,
    /// The power this is a home supply center of, if any.
    pub home: Option<Power>,
    /// Non-empty only for provinces with split coasts.
    pub coasts: Vec<Coast>,
    /// The unit that starts here can't move until it is dislodged.
    pub immobile: bool,
    /// The power whose sphere this province lies in without owning it
    /// (maps stripe it in that power's colour until someone takes it).
    pub influence: Option<Power>,
}

#[derive(Debug)]
pub struct Map {
    pub(crate) name: String,
    pub(crate) powers: Vec<PowerInfo>,
    pub(crate) provinces: Vec<Province>,
    pub(crate) army_adj: Vec<Vec<ProvinceId>>,
    pub(crate) fleet_adj: HashMap<Location, Vec<Location>>,
    pub(crate) names: HashMap<String, ProvinceId>,
    pub(crate) starting_units: Vec<(Power, UnitType, Location)>,
    pub(crate) initial_centers: BTreeMap<ProvinceId, Power>,
    /// Land that isn't a supply center but belongs to a power at the start.
    /// Maps stripe it in that power's colour until a unit has been there.
    pub(crate) initial_control: BTreeMap<ProvinceId, Power>,
    pub(crate) victory_centers: usize,
    pub(crate) victory_requires: Vec<ProvinceId>,
    pub(crate) start_year: u16,
    pub(crate) build_anywhere: bool,
    /// The file this map was loaded from, so saved games can carry it.
    pub(crate) definition: VariantFile,
}

/// Lower-cases and drops everything but letters and digits, so
/// "St. Petersburg", "st petersburg" and "StPetersburg" all compare equal.
pub(crate) fn normalize(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

impl Map {
    /// The standard Diplomacy board.
    pub fn standard() -> Arc<Map> {
        static MAP: OnceLock<Arc<Map>> = OnceLock::new();
        MAP.get_or_init(|| {
            let map = Map::from_json(include_str!("../../variants/standard/variant.json"));
            Arc::new(map.unwrap_or_else(|e| panic!("the built-in standard map is broken: {e}")))
        })
        .clone()
    }

    /// Loads a map from a variant file (see [`crate::variant`] for the
    /// format). All problems found in the file are reported together.
    pub fn from_json(text: &str) -> Result<Map, VariantError> {
        let definition: VariantFile = serde_json::from_str(text).map_err(|e| VariantError {
            problems: vec![e.to_string()],
        })?;
        Map::from_definition(definition)
    }

    pub fn from_definition(definition: VariantFile) -> Result<Map, VariantError> {
        crate::variant::load(definition)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn definition(&self) -> &VariantFile {
        &self.definition
    }

    // ----- Powers ----------------------------------------------------------

    pub fn powers(&self) -> impl Iterator<Item = Power> + use<> {
        (0..self.powers.len()).map(|i| Power(i as u8))
    }

    pub fn power(&self, power: Power) -> &PowerInfo {
        &self.powers[power.0 as usize]
    }

    pub fn power_name(&self, power: Power) -> &str {
        &self.power(power).name
    }

    /// Is this a power nobody plays (see [`PowerInfo::neutral`])?
    pub fn is_neutral(&self, power: Power) -> bool {
        self.power(power).neutral
    }

    /// The powers players can take: all but the neutral ones.
    pub fn playable_powers(&self) -> impl Iterator<Item = Power> + '_ {
        self.powers().filter(|&p| !self.is_neutral(p))
    }

    /// Finds a power by key or name in any case ("FRA", "France",
    /// "france"), or by an unambiguous start of its name ("Fra", "Eng").
    pub fn find_power(&self, s: &str) -> Option<Power> {
        let s = normalize(s);
        if s.is_empty() {
            return None;
        }
        let exact = self
            .powers()
            .find(|&p| normalize(&self.power(p).key) == s || normalize(&self.power(p).name) == s);
        if exact.is_some() {
            return exact;
        }
        let mut prefix = self.powers().filter(|&p| {
            let (key, name) = (normalize(&self.power(p).key), normalize(&self.power(p).name));
            name.starts_with(&s) && s.len() >= 3 || s.starts_with(&key) || s.starts_with(&name)
        });
        match (prefix.next(), prefix.next()) {
            (Some(p), None) => Some(p),
            _ => None,
        }
    }

    // ----- Provinces -------------------------------------------------------

    pub fn province(&self, id: ProvinceId) -> &Province {
        &self.provinces[id.0 as usize]
    }

    pub fn province_ids(&self) -> impl Iterator<Item = ProvinceId> + use<> {
        (0..self.provinces.len()).map(|i| ProvinceId(i as u16))
    }

    pub fn supply_centers(&self) -> impl Iterator<Item = ProvinceId> + '_ {
        self.province_ids().filter(|&p| self.province(p).supply_center)
    }

    pub fn home_centers(&self, power: Power) -> impl Iterator<Item = ProvinceId> + '_ {
        self.province_ids()
            .filter(move |&p| self.province(p).home == Some(power))
    }

    pub fn starting_units(&self) -> &[(Power, UnitType, Location)] {
        &self.starting_units
    }

    /// Who owns which supply centers when the game starts.
    pub fn initial_centers(&self) -> &BTreeMap<ProvinceId, Power> {
        &self.initial_centers
    }

    /// Land outside the supply centers that powers own at the start, for
    /// colouring the map.
    pub fn initial_control(&self) -> &BTreeMap<ProvinceId, Power> {
        &self.initial_control
    }

    /// Supply centers needed to win.
    pub fn victory_centers(&self) -> usize {
        self.victory_centers
    }

    /// Supply centers the winner must own as well (Rinascimento: Rome).
    pub fn victory_requires(&self) -> &[ProvinceId] {
        &self.victory_requires
    }

    /// The year of the first spring.
    pub fn start_year(&self) -> u16 {
        self.start_year
    }

    /// May powers build on any supply center they own, not just their home
    /// centers?
    pub fn build_anywhere(&self) -> bool {
        self.build_anywhere
    }

    /// Finds a province by abbreviation or (alternative) full name.
    pub fn lookup(&self, name: &str) -> Option<ProvinceId> {
        self.names.get(&normalize(name)).copied()
    }

    /// Looks up a location written as "spa/nc", "Lon" etc.
    pub fn location(&self, s: &str) -> Option<Location> {
        match s.split_once('/') {
            Some((p, c)) => Some(Location::with_coast(self.lookup(p)?, Coast::from_name(c)?)),
            None => Some(Location::new(self.lookup(s)?)),
        }
    }

    pub fn abbr(&self, id: ProvinceId) -> &str {
        &self.province(id).abbr
    }

    /// "Spa/nc", "Lon", ... as players usually write it.
    pub fn display(&self, loc: Location) -> String {
        match loc.coast {
            Some(c) => format!("{}/{}", self.abbr(loc.province), c.abbr()),
            None => self.abbr(loc.province).to_string(),
        }
    }

    pub fn is_sea(&self, id: ProvinceId) -> bool {
        self.province(id).terrain == Terrain::Sea
    }

    pub fn has_split_coasts(&self, id: ProvinceId) -> bool {
        !self.province(id).coasts.is_empty()
    }

    /// Can a unit of this type stand in this location at all?
    pub fn is_valid_location(&self, unit: UnitType, loc: Location) -> bool {
        let p = self.province(loc.province);
        match unit {
            UnitType::Army => p.terrain != Terrain::Sea && loc.coast.is_none(),
            UnitType::Fleet => {
                p.terrain != Terrain::Inland
                    && (p.coasts.is_empty() && loc.coast.is_none() || loc.coast.is_some_and(|c| p.coasts.contains(&c)))
            }
        }
    }

    // ----- Adjacency -------------------------------------------------------

    pub fn army_neighbours(&self, id: ProvinceId) -> &[ProvinceId] {
        &self.army_adj[id.0 as usize]
    }

    pub fn fleet_neighbours(&self, loc: Location) -> &[Location] {
        self.fleet_adj.get(&loc).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Every province next to `id`, by land or by sea.
    pub fn neighbours(&self, id: ProvinceId) -> Vec<ProvinceId> {
        let mut all: Vec<ProvinceId> = self.army_neighbours(id).to_vec();
        all.extend(
            self.fleet_locations(id)
                .flat_map(|l| self.fleet_neighbours(l).iter().map(|n| n.province)),
        );
        all.sort();
        all.dedup();
        all
    }

    pub fn army_adjacent(&self, from: ProvinceId, to: ProvinceId) -> bool {
        self.army_neighbours(from).contains(&to)
    }

    pub fn fleet_adjacent(&self, from: Location, to: Location) -> bool {
        self.fleet_neighbours(from).contains(&to)
    }

    /// The locations in province `to` a fleet at `from` can move to
    /// (more than one only if `to` has split coasts reachable from both).
    pub fn fleet_targets(&self, from: Location, to: ProvinceId) -> Vec<Location> {
        self.fleet_neighbours(from)
            .iter()
            .copied()
            .filter(|l| l.province == to)
            .collect()
    }

    /// Could a unit at `from` move to some part of province `to` without a
    /// convoy? This is the test for whether a unit may support into `to`.
    pub fn can_reach(&self, unit: UnitType, from: Location, to: ProvinceId) -> bool {
        match unit {
            UnitType::Army => self.army_adjacent(from.province, to),
            UnitType::Fleet => !self.fleet_targets(from, to).is_empty(),
        }
    }

    /// Is there any chain of sea provinces an army could be convoyed along
    /// from `from` to `to`, ignoring where fleets actually are?
    pub fn convoy_route_exists(&self, from: ProvinceId, to: ProvinceId) -> bool {
        self.convoy_route(from, to, |_| true)
    }

    /// Is there a chain of sea provinces, each accepted by `usable`, linking
    /// the coastal provinces `from` and `to`?
    pub fn convoy_route(&self, from: ProvinceId, to: ProvinceId, mut usable: impl FnMut(ProvinceId) -> bool) -> bool {
        if from == to
            || self.province(from).terrain != Terrain::Coastal
            || self.province(to).terrain != Terrain::Coastal
        {
            return false;
        }
        let mut seen = vec![false; self.provinces.len()];
        let mut stack = Vec::new();
        for sea in self.sea_neighbours(from) {
            if !seen[sea.0 as usize] {
                seen[sea.0 as usize] = true;
                if usable(sea) {
                    stack.push(sea);
                }
            }
        }
        while let Some(sea) = stack.pop() {
            if self.touches(sea, to) {
                return true;
            }
            for next in self.sea_neighbours(sea) {
                if !seen[next.0 as usize] {
                    seen[next.0 as usize] = true;
                    if usable(next) {
                        stack.push(next);
                    }
                }
            }
        }
        false
    }

    /// Seas a fleet in or next to `id` could sail to.
    fn sea_neighbours(&self, id: ProvinceId) -> impl Iterator<Item = ProvinceId> + '_ {
        self.fleet_locations(id)
            .flat_map(|l| self.fleet_neighbours(l).iter().map(|n| n.province))
            .filter(|&p| self.is_sea(p))
    }

    /// True when the sea province `sea` borders any coast of `land`.
    fn touches(&self, sea: ProvinceId, land: ProvinceId) -> bool {
        self.fleet_locations(land)
            .any(|l| self.fleet_neighbours(l).iter().any(|n| n.province == sea))
    }

    /// Every location a fleet could occupy in a province.
    pub(crate) fn fleet_locations(&self, id: ProvinceId) -> impl Iterator<Item = Location> + '_ {
        let p = self.province(id);
        let plain = (p.coasts.is_empty() && p.terrain != Terrain::Inland).then(|| Location::new(id));
        plain
            .into_iter()
            .chain(p.coasts.iter().map(move |&c| Location::with_coast(id, c)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_map_shape() {
        let map = Map::standard();
        assert_eq!(map.province_ids().count(), 75);
        assert_eq!(map.supply_centers().count(), 34);
        assert_eq!(map.victory_centers(), 18);
        assert_eq!(map.starting_units().len(), 22);
        for power in map.powers() {
            let expected = if power == standard::RUSSIA { 4 } else { 3 };
            assert_eq!(map.home_centers(power).count(), expected, "{}", map.power_name(power));
        }
        let seas = map.province_ids().filter(|&p| map.is_sea(p)).count();
        assert_eq!(seas, 19);
    }

    #[test]
    fn standard_power_constants() {
        let map = Map::standard();
        let names: Vec<&str> = map.powers().map(|p| map.power_name(p)).collect();
        assert_eq!(
            names,
            ["Austria", "England", "France", "Germany", "Italy", "Russia", "Turkey"]
        );
        assert_eq!(map.power_name(standard::FRANCE), "France");
        assert_eq!(map.find_power("fra"), Some(standard::FRANCE));
        assert_eq!(map.find_power("England"), Some(standard::ENGLAND));
        assert_eq!(map.find_power("ENG"), Some(standard::ENGLAND));
        assert_eq!(map.find_power("Narnia"), None);
    }

    #[test]
    fn name_lookup() {
        let map = Map::standard();
        let stp = map.lookup("stp").unwrap();
        assert_eq!(map.abbr(stp), "StP");
        assert_eq!(map.abbr(map.lookup("paris").unwrap()), "Par");
        assert_eq!(map.lookup("St. Petersburg"), Some(stp));
        assert_eq!(map.lookup("Saint Petersburg"), Some(stp));
        assert_eq!(map.lookup("MID-ATLANTIC OCEAN"), map.lookup("mao"));
        assert_eq!(map.lookup("MID"), map.lookup("mao"));
        assert_eq!(
            map.province(map.lookup("spa").unwrap()).coasts,
            vec![Coast::North, Coast::South]
        );
        assert_eq!(
            map.province(map.lookup("bul").unwrap()).coasts,
            vec![Coast::South, Coast::East]
        );
    }

    #[test]
    fn convoy_routes() {
        let map = Map::standard();
        let p = |s| map.lookup(s).unwrap();
        assert!(map.convoy_route_exists(p("lon"), p("bel")));
        assert!(map.convoy_route_exists(p("lon"), p("tun")));
        assert!(map.convoy_route_exists(p("stp"), p("lvn")));
        assert!(!map.convoy_route_exists(p("par"), p("lon")));
        assert!(!map.convoy_route_exists(p("lon"), p("lon")));
    }
}
