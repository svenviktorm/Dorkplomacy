//! How a [`Game`] is saved: as JSON that carries its own variant definition
//! and writes units, centers and orders as players would ("A Par",
//! "F Nth C A Lon - Bel"), so save files are readable and keep working even
//! if the variant file they came from changes later.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::game::{Game, OrderResult, PendingOrders, Phase, PhaseReport, Retreating, Unit};
use crate::map::{Location, Map, Power, UnitType};
use crate::variant::VariantFile;

#[derive(Serialize, Deserialize)]
pub(crate) struct GameFile {
    variant: VariantFile,
    phase: Phase,
    /// Power key to its units, e.g. "FRA": ["A Par", "F Spa/nc"].
    units: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    dislodged: Vec<DislodgedFile>,
    /// Power key to the supply centers it owns.
    centers: BTreeMap<String, Vec<String>>,
    /// Power key to the land provinces it last occupied (older saves don't
    /// have this; it is then worked out from centers and units).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    control: BTreeMap<String, Vec<String>>,
    /// Where units that can't move stand; only in variants that have them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    immobile: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    winner: Option<String>,
    /// Orders submitted for the current phase, by power key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    orders: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    history: Vec<ReportFile>,
}

#[derive(Serialize, Deserialize)]
struct DislodgedFile {
    power: String,
    unit: String,
    retreats: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct ReportFile {
    phase: Phase,
    results: Vec<ResultFile>,
}

#[derive(Serialize, Deserialize)]
struct ResultFile {
    power: String,
    order: String,
    result: String,
}

impl From<Game> for GameFile {
    fn from(game: Game) -> Self {
        let map = &game.map;
        let key = |p: Power| map.power(p).key.clone();
        let unit = |u: &Unit| format!("{} {}", u.unit_type, map.display(u.location));

        let mut units: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for u in game.units.values() {
            units.entry(key(u.power)).or_default().push(unit(u));
        }
        let mut centers: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (&c, &p) in &game.centers {
            centers.entry(key(p)).or_default().push(map.abbr(c).to_string());
        }
        let mut control: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (&p, &power) in &game.control {
            control.entry(key(power)).or_default().push(map.abbr(p).to_string());
        }
        let orders = map
            .powers()
            .map(|p| (key(p), game.orders_of(p)))
            .filter(|(_, o)| !o.is_empty())
            .collect();
        GameFile {
            variant: map.definition().clone(),
            phase: game.phase,
            units,
            dislodged: game
                .dislodged
                .values()
                .map(|r| DislodgedFile {
                    power: key(r.unit.power),
                    unit: unit(&r.unit),
                    retreats: r.options.iter().map(|&l| map.display(l)).collect(),
                })
                .collect(),
            centers,
            control,
            immobile: map
                .province_ids()
                .any(|p| map.province(p).immobile)
                .then(|| game.immobile.iter().map(|&p| map.abbr(p).to_string()).collect()),
            winner: game.winner.map(key),
            orders,
            history: game
                .history
                .iter()
                .map(|r| ReportFile {
                    phase: r.phase,
                    results: r
                        .results
                        .iter()
                        .map(|o| ResultFile {
                            power: key(o.power),
                            order: o.order.clone(),
                            result: o.result.clone(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

impl TryFrom<GameFile> for Game {
    type Error = String;

    fn try_from(file: GameFile) -> Result<Self, String> {
        let map = Arc::new(Map::from_definition(file.variant).map_err(|e| e.to_string())?);
        let power = |key: &str| map.find_power(key).ok_or_else(|| format!("unknown power {key}"));
        let location = |s: &str| map.location(s).ok_or_else(|| format!("unknown location {s}"));
        let unit = |power: Power, s: &str| -> Result<Unit, String> {
            let (t, at) = s.split_once(' ').ok_or_else(|| format!("can't read unit {s}"))?;
            let unit_type = UnitType::from_name(t).ok_or_else(|| format!("can't read unit {s}"))?;
            Ok(Unit {
                power,
                unit_type,
                location: location(at)?,
            })
        };

        let mut units = BTreeMap::new();
        for (k, list) in &file.units {
            let p = power(k)?;
            for u in list {
                let u = unit(p, u)?;
                units.insert(u.location.province, u);
            }
        }
        let mut centers = BTreeMap::new();
        for (k, list) in &file.centers {
            let p = power(k)?;
            for c in list {
                centers.insert(location(c)?.province, p);
            }
        }
        let mut game = Game::with_position(Arc::clone(&map), file.phase, units, centers);
        // Before the first phase is processed, control follows from the
        // centers and units alone (older saves also listed land owned at the
        // start, which maps now stripe until a unit has been there).
        if !file.control.is_empty() && !file.history.is_empty() {
            game.control.clear();
            for (k, list) in &file.control {
                let p = power(k)?;
                for c in list {
                    game.control.insert(location(c)?.province, p);
                }
            }
        }
        if let Some(list) = &file.immobile {
            game.immobile = list
                .iter()
                .map(|p| location(p).map(|l| l.province))
                .collect::<Result<_, _>>()?;
        }
        for d in &file.dislodged {
            let u = unit(power(&d.power)?, &d.unit)?;
            let options = d
                .retreats
                .iter()
                .map(|r| location(r))
                .collect::<Result<Vec<Location>, _>>()?;
            game.dislodged
                .insert(u.location.province, Retreating { unit: u, options });
        }
        game.winner = file.winner.as_deref().map(power).transpose()?;
        for r in &file.history {
            let results = r
                .results
                .iter()
                .map(|o| {
                    Ok(OrderResult {
                        power: power(&o.power)?,
                        order: o.order.clone(),
                        result: o.result.clone(),
                    })
                })
                .collect::<Result<_, String>>()?;
            game.history.push(PhaseReport {
                phase: r.phase,
                results,
            });
        }
        game.orders = PendingOrders::default();
        for (k, orders) in &file.orders {
            let submission = game.submit(power(k)?, &orders.join("\n"));
            if let Some(e) = submission.errors.first() {
                return Err(format!(
                    "saved order \"{}\" for {k} is no longer valid: {}",
                    e.text, e.message
                ));
            }
        }
        Ok(game)
    }
}
