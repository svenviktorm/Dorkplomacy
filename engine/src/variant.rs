//! Variant files: the JSON format that defines a map, and loading it into a
//! [`Map`].
//!
//! ```json
//! {
//!   "variant_name": "Standard",
//!   "victory_centers": 18,                       // optional: default is more than half
//!   "powers": {
//!     "FRA": {
//!       "name": "France",                        // optional: default is the key
//!       "color": "#99c1f1",                      // optional
//!       "home_supply_centers": ["BRE", "MAR", "PAR"],
//!       "starting_units": ["F BRE", "A MAR", "A PAR"]
//!     }
//!   },
//!   "territories": {
//!     "GAS": {
//!       "type": "coast",                         // "land", "coast" or "sea"
//!       "supply_center": false,
//!       "owner": null,                           // starting owner, for supply centers
//!       "name": "Gascony",                       // optional
//!       "aliases": ["gascogne"],                 // optional, other names players may type
//!       "adjacent": { "BRE": "both", "BUR": "army", "MAO": "fleet", "SPA": "army", "SPA/nc": "both" }
//!     },
//!     "SPA/nc": { "type": "coast", "parent": "SPA", "adjacent": { "GAS": "both", "MAO": "fleet", "POR": "both" } }
//!   }
//! }
//! ```
//!
//! A province with split coasts has one territory for the province itself,
//! listing its borders for armies, and one per coast (`"SPA/nc"`, with
//! `"parent": "SPA"`) listing the borders fleets on that coast can use.
//! Every border must be listed from both sides with the same kind. Fields
//! starting with `_` (such as `_pos`) are kept but not used by the engine.
//!
//! Optional rules, all off unless given:
//! - `"start_year": 1454`: the year of the first spring (default 1901);
//! - `"build_anywhere": true`: powers build on any supply center they own;
//! - `"victory_requires": ["ROM"]`: centers the winner must own too;
//! - `"neutral": true` on a power: units nobody plays, which always hold,
//!   are disbanded when dislodged and never own centers (it needs no home
//!   centers);
//! - `"owner"` on land that isn't a supply center: who holds it at the
//!   start (the map stripes it in the power's colour until a unit has been
//!   there);
//! - `"influence": "VEN"` on a territory: it lies in that power's sphere,
//!   so the map stripes it in the power's colour until someone takes it;
//! - `"immobile": true` on a territory: the unit starting there can't
//!   move (it may hold, support and convoy) until it is dislodged.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::map::{Coast, Location, Map, Power, PowerInfo, Province, ProvinceId, Terrain, UnitType, normalize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VariantFile {
    #[serde(default = "untitled")]
    pub variant_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub victory_centers: Option<usize>,
    /// Supply centers the winner must own as well.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub victory_requires: Vec<String>,
    /// The year of the first spring (default 1901).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_year: Option<u16>,
    /// Powers may build on any supply center they own.
    #[serde(default, skip_serializing_if = "is_false")]
    pub build_anywhere: bool,
    pub powers: BTreeMap<String, PowerDef>,
    pub territories: BTreeMap<String, TerritoryDef>,
}

fn untitled() -> String {
    "Untitled variant".into()
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PowerDef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub home_supply_centers: Vec<String>,
    /// Units as "A PAR", "F STP/sc". Required, as the home centers alone
    /// don't say which are armies and which fleets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starting_units: Option<Vec<String>>,
    /// Units nobody plays (see the module documentation).
    #[serde(default, skip_serializing_if = "is_false")]
    pub neutral: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TerritoryType {
    Land,
    Coast,
    Sea,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EdgeType {
    Army,
    Fleet,
    Both,
}

impl EdgeType {
    fn army(self) -> bool {
        self != EdgeType::Fleet
    }

    fn fleet(self) -> bool {
        self != EdgeType::Army
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerritoryDef {
    #[serde(rename = "type")]
    pub kind: TerritoryType,
    #[serde(default)]
    pub supply_center: bool,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    pub adjacent: BTreeMap<String, EdgeType>,
    /// The unit starting here can't move until it is dislodged.
    #[serde(default, skip_serializing_if = "is_false")]
    pub immobile: bool,
    /// The power whose sphere this lies in, without owning it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub influence: Option<String>,
    /// Where the territory is drawn, for map tools and the website.
    #[serde(rename = "_pos", default, skip_serializing_if = "Option::is_none")]
    pub pos: Option<Position>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

/// Everything wrong with a variant file.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid variant:\n  {}", .problems.join("\n  "))]
pub struct VariantError {
    pub problems: Vec<String>,
}

/// Words the order parser reads as keywords, so they can't be (part of) a
/// province name. Keep in step with `orders.par`.
const KEYWORDS: &[&str] = &[
    "a", "army", "f", "fleet", "h", "hold", "holds", "s", "support", "supports", "c", "convoy", "convoys", "r",
    "retreat", "retreats", "d", "disband", "disbands", "remove", "removes", "b", "build", "builds", "waive", "waives",
    "vc", "to", "m",
];

/// How a variant key is shown to players: "PAR" and "par" become "Par",
/// mixed case such as "StP" is kept.
fn display_abbr(key: &str) -> String {
    let upper = key.chars().all(|c| !c.is_lowercase());
    let lower = key.chars().all(|c| !c.is_uppercase());
    if upper || lower {
        let mut chars = key.chars();
        chars
            .next()
            .into_iter()
            .flat_map(char::to_uppercase)
            .chain(chars.flat_map(char::to_lowercase))
            .collect()
    } else {
        key.to_string()
    }
}

pub(crate) fn load(def: VariantFile) -> Result<Map, VariantError> {
    let mut problems = Vec::new();

    // Powers, in the order of their keys.
    if def.powers.is_empty() {
        problems.push("there are no powers".to_string());
    }
    if def.powers.len() > u8::MAX as usize {
        problems.push("there are too many powers".to_string());
    }
    let powers: Vec<PowerInfo> = def
        .powers
        .iter()
        .map(|(key, p)| PowerInfo {
            key: key.clone(),
            name: p.name.clone().unwrap_or_else(|| key.clone()),
            color: p.color.clone(),
            neutral: p.neutral,
        })
        .collect();
    if !def.powers.is_empty() && def.powers.values().all(|p| p.neutral) {
        problems.push("every power is neutral, so nobody can play".to_string());
    }
    let power_by_key: HashMap<String, Power> = powers
        .iter()
        .enumerate()
        .map(|(i, p)| (normalize(&p.key), Power(i as u8)))
        .collect();
    let mut power_names = BTreeSet::new();
    for p in &powers {
        if !power_names.insert(normalize(&p.name)) {
            problems.push(format!("two powers are called {}", p.name));
        }
    }

    // Provinces are the territories without a parent; the others are coasts.
    let mut keys: Vec<&String> = def
        .territories
        .iter()
        .filter(|(_, t)| t.parent.is_none())
        .map(|(k, _)| k)
        .collect();
    keys.sort_by_key(|k| k.to_lowercase());
    if keys.len() > u16::MAX as usize {
        problems.push("there are too many territories".to_string());
    }
    let id_of: HashMap<String, ProvinceId> = keys
        .iter()
        .enumerate()
        .map(|(i, k)| (k.to_lowercase(), ProvinceId(i as u16)))
        .collect();

    // Every territory key, to the location it stands for.
    let mut locations: HashMap<String, Location> =
        id_of.iter().map(|(k, &id)| (k.clone(), Location::new(id))).collect();
    let mut coasts: Vec<Vec<Coast>> = vec![Vec::new(); keys.len()];
    for (key, t) in def.territories.iter().filter(|(_, t)| t.parent.is_some()) {
        let parent = t.parent.as_deref().unwrap_or_default();
        let Some((prefix, suffix)) = key.split_once('/') else {
            problems.push(format!("{key}: a coast must be named like \"{parent}/nc\""));
            continue;
        };
        if !prefix.eq_ignore_ascii_case(parent) {
            problems.push(format!("{key}: name does not match its parent {parent}"));
            continue;
        }
        let Some(&id) = id_of.get(&parent.to_lowercase()) else {
            problems.push(format!(
                "{key}: parent {parent} is not a territory (or is itself a coast)"
            ));
            continue;
        };
        let Some(coast) = Coast::from_name(suffix) else {
            problems.push(format!("{key}: unknown coast \"{suffix}\" (use nc, sc, ec or wc)"));
            continue;
        };
        if t.kind != TerritoryType::Coast {
            problems.push(format!("{key}: a coast must have type \"coast\""));
        }
        let parent_def = &def.territories[keys[id.0 as usize]];
        if parent_def.kind == TerritoryType::Sea {
            problems.push(format!("{key}: a sea can't have coasts"));
        }
        if t.supply_center != parent_def.supply_center {
            problems.push(format!("{key}: supply_center differs from its parent {parent}"));
        }
        coasts[id.0 as usize].push(coast);
        locations.insert(key.to_lowercase(), Location::with_coast(id, coast));
    }

    // Province details and the names players can use for them.
    let mut provinces = Vec::with_capacity(keys.len());
    let mut names: HashMap<String, ProvinceId> = HashMap::new();
    for (i, key) in keys.iter().enumerate() {
        let t = &def.territories[*key];
        let id = ProvinceId(i as u16);
        let mut province_coasts = std::mem::take(&mut coasts[i]);
        province_coasts.sort();
        let terrain = match t.kind {
            _ if !province_coasts.is_empty() => Terrain::Coastal,
            TerritoryType::Land => Terrain::Inland,
            TerritoryType::Coast => Terrain::Coastal,
            TerritoryType::Sea => Terrain::Sea,
        };
        let abbr = display_abbr(key);
        if !abbr.chars().next().is_some_and(char::is_alphabetic) || !abbr.chars().all(char::is_alphanumeric) {
            problems.push(format!(
                "{key}: a territory key must be letters (and digits), starting with a letter"
            ));
        }
        let name = t.name.clone().unwrap_or_else(|| abbr.clone());
        for n in std::iter::once(key.as_str())
            .chain(t.name.as_deref())
            .chain(t.aliases.iter().map(String::as_str))
        {
            if let Some(word) = n
                .split_whitespace()
                .find(|w| KEYWORDS.contains(&w.to_lowercase().as_str()))
            {
                problems.push(format!(
                    "{key}: \"{n}\" can't be typed in orders, \"{word}\" is an order keyword"
                ));
            }
            match names.insert(normalize(n), id) {
                Some(other) if other != id => problems.push(format!(
                    "{key}: the name \"{n}\" is also used by {}",
                    keys[other.0 as usize]
                )),
                _ => {}
            }
        }
        provinces.push(Province {
            abbr,
            name,
            terrain,
            supply_center: t.supply_center,
            home: None,
            coasts: province_coasts,
            immobile: t.immobile,
            influence: None,
        });
    }

    // Borders.
    let mut army_adj = vec![BTreeSet::new(); keys.len()];
    let mut fleet_adj: HashMap<Location, BTreeSet<Location>> = HashMap::new();
    let mut reported = BTreeSet::new();
    for (key, t) in &def.territories {
        let Some(&from) = locations.get(&key.to_lowercase()) else {
            continue;
        };
        for (other, &edge) in &t.adjacent {
            let Some(&to) = locations.get(&other.to_lowercase()) else {
                problems.push(format!("{key}: unknown neighbour {other}"));
                continue;
            };
            if to.province == from.province {
                problems.push(format!("{key}: borders itself ({other})"));
                continue;
            }
            // Both sides must agree; report each disagreement once.
            let other_def = def
                .territories
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(other))
                .map(|(_, t)| t);
            let back = other_def.and_then(|o| {
                o.adjacent
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(key))
                    .map(|(_, &e)| e)
            });
            if back != Some(edge) {
                let pair = {
                    let (a, b) = (key.to_lowercase(), other.to_lowercase());
                    if a < b { (a, b) } else { (b, a) }
                };
                if reported.insert(pair) {
                    problems.push(match back {
                        None => format!(
                            "{key} lists {other} as \"{}\", but {other} does not list {key}",
                            edge_name(edge)
                        ),
                        Some(b) => format!(
                            "{key} lists {other} as \"{}\", but {other} lists {key} as \"{}\"",
                            edge_name(edge),
                            edge_name(b)
                        ),
                    });
                }
                continue;
            }
            if edge.army() {
                if provinces[from.province.0 as usize].terrain == Terrain::Sea
                    || provinces[to.province.0 as usize].terrain == Terrain::Sea
                {
                    problems.push(format!("{key} - {other}: armies can't go to sea, use \"fleet\""));
                } else {
                    army_adj[from.province.0 as usize].insert(to.province);
                }
            }
            if edge.fleet() {
                for (loc, k) in [(from, key), (to, other)] {
                    if !fleet_ok(&provinces, loc) {
                        let p = &provinces[loc.province.0 as usize];
                        problems.push(if p.coasts.is_empty() {
                            format!("{key} - {other}: fleets can't enter {k}, it is land")
                        } else {
                            format!("{key} - {other}: fleets can't enter {k} itself, list one of its coasts instead")
                        });
                    }
                }
                fleet_adj.entry(from).or_default().insert(to);
            }
        }
    }
    for (i, p) in provinces.iter().enumerate() {
        let id = ProvinceId(i as u16);
        let fleet_moves = fleet_adj.iter().any(|(l, n)| l.province == id && !n.is_empty());
        if army_adj[i].is_empty() && !fleet_moves {
            problems.push(format!("{}: has no neighbours", keys[i]));
        }
        if p.terrain == Terrain::Coastal && p.coasts.is_empty() && !fleet_moves {
            problems.push(format!("{}: is a coast but no fleet can reach it", keys[i]));
        }
    }

    // Home centers, starting units and who owns what.
    let resolve = |s: &str| locations.get(&s.trim().to_lowercase()).copied();
    let mut starting_units = Vec::new();
    let mut initial_centers = BTreeMap::new();
    let mut occupied = BTreeSet::new();
    for (i, (pkey, p)) in def.powers.iter().enumerate() {
        let power = Power(i as u8);
        if p.neutral && !p.home_supply_centers.is_empty() {
            problems.push(format!("{pkey}: a neutral power can't have home supply centers"));
        }
        for home in &p.home_supply_centers {
            let Some(loc) = resolve(home) else {
                problems.push(format!("{pkey}: unknown home supply center {home}"));
                continue;
            };
            let province = &mut provinces[loc.province.0 as usize];
            if !province.supply_center {
                problems.push(format!("{pkey}: home center {home} is not a supply center"));
            }
            if province.home.is_some_and(|h| h != power) {
                problems.push(format!("{pkey}: {home} is already the home center of another power"));
            }
            province.home = Some(power);
            initial_centers.insert(loc.province, power);
        }
        let Some(units) = &p.starting_units else {
            problems.push(format!(
                "{pkey}: starting_units is missing, e.g. \"starting_units\": [\"A {}\", ...]",
                p.home_supply_centers.first().map_or("PAR", String::as_str)
            ));
            continue;
        };
        for unit in units {
            let parsed = unit
                .trim()
                .split_once(char::is_whitespace)
                .and_then(|(t, at)| Some((UnitType::from_name(t)?, resolve(at)?)));
            let Some((unit_type, mut at)) = parsed else {
                problems.push(format!(
                    "{pkey}: can't read starting unit \"{unit}\", write it like \"A PAR\" or \"F STP/sc\""
                ));
                continue;
            };
            let province = &provinces[at.province.0 as usize];
            if unit_type == UnitType::Army {
                at.coast = None;
            }
            let fits = match unit_type {
                UnitType::Army => province.terrain != Terrain::Sea,
                UnitType::Fleet => fleet_ok(&provinces, at),
            };
            if !fits {
                problems.push(format!("{pkey}: starting unit \"{unit}\" can't stand there"));
            } else if !occupied.insert(at.province) {
                problems.push(format!(
                    "{pkey}: starting unit \"{unit}\" shares its province with another unit"
                ));
            } else {
                starting_units.push((power, unit_type, at));
            }
        }
    }
    let mut initial_control = BTreeMap::new();
    for (key, t) in def.territories.iter().filter(|(_, t)| t.parent.is_none()) {
        let province = locations[&key.to_lowercase()].province;
        let find = |field: &str, name: &str, problems: &mut Vec<String>| match power_by_key.get(&normalize(name)) {
            Some(&power) if powers[power.0 as usize].neutral => {
                problems.push(format!("{key}: {field} {name} is a neutral power"));
                None
            }
            Some(&power) => Some(power),
            None => {
                problems.push(format!("{key}: unknown {field} {name}"));
                None
            }
        };
        if let Some(owner) = &t.owner
            && let Some(power) = find("owner", owner, &mut problems)
        {
            if t.supply_center {
                initial_centers.insert(province, power);
            } else if t.kind == TerritoryType::Sea {
                problems.push(format!("{key}: a sea can't have an owner"));
            } else {
                initial_control.insert(province, power);
            }
        }
        if let Some(sphere) = &t.influence {
            provinces[province.0 as usize].influence = find("influence", sphere, &mut problems);
        }
    }

    let center_count = provinces.iter().filter(|p| p.supply_center).count();
    let victory_centers = def.victory_centers.unwrap_or(center_count / 2 + 1);
    if victory_centers > center_count {
        problems.push(format!(
            "victory_centers is {victory_centers}, but there are only {center_count} supply centers"
        ));
    }
    let mut victory_requires = Vec::new();
    for c in &def.victory_requires {
        match resolve(c) {
            Some(loc) if provinces[loc.province.0 as usize].supply_center => victory_requires.push(loc.province),
            Some(_) => problems.push(format!("victory_requires: {c} is not a supply center")),
            None => problems.push(format!("victory_requires: unknown territory {c}")),
        }
    }
    let start_year = def.start_year.unwrap_or(1901);
    if start_year == 0 {
        problems.push("start_year can't be 0".to_string());
    }

    if !problems.is_empty() {
        return Err(VariantError { problems });
    }
    Ok(Map {
        name: def.variant_name.clone(),
        powers,
        provinces,
        army_adj: army_adj.into_iter().map(|s| s.into_iter().collect()).collect(),
        fleet_adj: fleet_adj
            .into_iter()
            .map(|(l, s)| (l, s.into_iter().collect()))
            .collect(),
        names,
        starting_units,
        initial_centers,
        initial_control,
        victory_centers,
        victory_requires,
        start_year,
        build_anywhere: def.build_anywhere,
        definition: def,
    })
}

/// Can a fleet stand here? Not inland, and on a coast if there are several.
fn fleet_ok(provinces: &[Province], loc: Location) -> bool {
    let p = &provinces[loc.province.0 as usize];
    p.terrain != Terrain::Inland && (loc.coast.is_some() || p.coasts.is_empty())
}

fn edge_name(e: EdgeType) -> &'static str {
    match e {
        EdgeType::Army => "army",
        EdgeType::Fleet => "fleet",
        EdgeType::Both => "both",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny two-player map: two inland home centers, a coastal neutral
    /// center with two coasts, and a sea.
    ///
    /// ```text
    ///   NOR(th) ----- SOU(th)
    ///      \           /
    ///       MID(dle, nc/sc)
    ///            |
    ///          LAKE
    /// ```
    pub(crate) const TINY: &str = r#"{
      "variant_name": "Tiny",
      "powers": {
        "N": { "name": "Northland", "home_supply_centers": ["NOR"], "starting_units": ["A NOR"] },
        "S": { "name": "Southland", "home_supply_centers": ["SOU"], "starting_units": ["F SOU"] }
      },
      "territories": {
        "NOR": { "type": "land", "supply_center": true, "owner": "N", "adjacent": { "SOU": "army", "MID": "army" } },
        "SOU": { "type": "coast", "supply_center": true, "owner": "S",
                 "adjacent": { "NOR": "army", "MID": "army", "MID/sc": "fleet", "LAKE": "fleet" } },
        "MID": { "type": "land", "supply_center": true, "name": "Middle", "adjacent": { "NOR": "army", "SOU": "army" } },
        "MID/nc": { "type": "coast", "supply_center": true, "parent": "MID", "adjacent": { "LAKE": "fleet" } },
        "MID/sc": { "type": "coast", "supply_center": true, "parent": "MID", "adjacent": { "SOU": "fleet", "LAKE": "fleet" } },
        "LAKE": { "type": "sea", "adjacent": { "MID/nc": "fleet", "MID/sc": "fleet", "SOU": "fleet" } }
      }
    }"#;

    fn problems(text: &str) -> Vec<String> {
        Map::from_json(text).expect_err("should not load").problems
    }

    #[test]
    fn tiny_map_loads() {
        let map = Map::from_json(TINY).unwrap();
        assert_eq!(map.name(), "Tiny");
        assert_eq!(map.powers().count(), 2);
        assert_eq!(map.victory_centers(), 2);
        let mid = map.lookup("middle").unwrap();
        assert_eq!(map.abbr(mid), "Mid");
        assert_eq!(map.province(mid).terrain, Terrain::Coastal);
        assert_eq!(map.province(mid).coasts, vec![Coast::North, Coast::South]);
        let sou = map.location("SOU").unwrap();
        assert_eq!(map.fleet_targets(sou, mid), vec![map.location("mid/sc").unwrap()]);
        assert!(map.army_adjacent(map.lookup("nor").unwrap(), mid));
        assert_eq!(map.initial_centers().len(), 2);
    }

    #[test]
    fn reports_every_problem() {
        let text = TINY
            .replace(r#""MID": "army" } },"#, r#""MID": "fleet", "XYZ": "army" } },"#)
            .replace(r#", "starting_units": ["F SOU"]"#, "")
            .replace(
                r#""LAKE": { "type": "sea", "adjacent": {"#,
                r#""LAKE": { "type": "sea", "adjacent": { "MID": "fleet","#,
            );
        assert_eq!(
            problems(&text),
            vec![
                "LAKE lists MID as \"fleet\", but MID does not list LAKE",
                "MID lists NOR as \"army\", but NOR lists MID as \"fleet\"",
                "NOR: unknown neighbour XYZ",
                "S: starting_units is missing, e.g. \"starting_units\": [\"A SOU\", ...]",
            ]
        );
    }

    #[test]
    fn rejects_fleet_borders_on_land() {
        let text = TINY
            .replace(r#""MID": "army", "MID/sc""#, r#""MID": "both", "MID/sc""#)
            .replace(
                r#"{ "NOR": "army", "SOU": "army" }"#,
                r#"{ "NOR": "army", "SOU": "both" }"#,
            );
        assert_eq!(
            problems(&text),
            vec![
                "MID - SOU: fleets can't enter MID itself, list one of its coasts instead",
                "SOU - MID: fleets can't enter MID itself, list one of its coasts instead",
            ]
        );
    }

    #[test]
    fn rejects_names_that_are_keywords() {
        let text = TINY.replace(r#""name": "Middle""#, r#""name": "Middle", "aliases": ["To"]"#);
        assert_eq!(
            problems(&text),
            vec!["MID: \"To\" can't be typed in orders, \"To\" is an order keyword"]
        );
    }

    #[test]
    fn tiny_game_is_won_by_the_first_to_two_centers() {
        use crate::game::{Game, PhaseKind};
        use std::sync::Arc;

        let mut g = Game::new(Arc::new(Map::from_json(TINY).unwrap()));
        let n = g.map().find_power("Northland").unwrap();
        let s = g.map().find_power("s").unwrap();
        assert!(g.submit(n, "A Nor - Middle").errors.is_empty());
        g.submit(s, "F Sou - Lake");
        g.process().unwrap();
        // Fall: the fleet can't dislodge the army on its own.
        let sub = g.submit(s, "F Lake - Mid");
        assert_eq!(sub.errors[0].message, "say which coast of Middle to move to");
        g.submit(s, "F Lake - Mid/nc");
        g.process().unwrap();
        assert_eq!(g.phase.kind, PhaseKind::Adjustment);
        assert_eq!(g.winner, Some(n));
        assert!(g.describe().contains("Northland has won!"));
        assert!(g.process().is_err());
    }

    #[test]
    fn standard_file_round_trips() {
        let map = Map::standard();
        let text = serde_json::to_string(map.definition()).unwrap();
        let again = Map::from_json(&text).unwrap();
        assert_eq!(again.definition(), map.definition());
    }
}
