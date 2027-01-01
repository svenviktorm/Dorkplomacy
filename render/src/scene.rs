//! What to draw: units, orders and how the orders went.

use dorkplomacy_engine::game::GameError;
use dorkplomacy_engine::game::PhaseKind;
use dorkplomacy_engine::map::{Location, ProvinceId};
use dorkplomacy_engine::order::ParsedOrder;
use dorkplomacy_engine::{Game, OrderError, PhaseReport, Power, UnitType, parse_orders};

/// How an order turned out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Not adjudicated yet.
    Pending,
    Succeeded,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneUnit {
    pub power: Power,
    pub unit_type: UnitType,
    pub location: Location,
    /// Dislodged earlier and waiting to retreat; drawn beside the unit that
    /// took its place.
    pub retreating: bool,
    /// Dislodged by the orders drawn (marked with a red ring).
    pub dislodged: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneOrder {
    pub power: Option<Power>,
    pub order: ParsedOrder,
    pub status: Status,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub units: Vec<SceneUnit>,
    pub orders: Vec<SceneOrder>,
    /// Where each retreating unit that has no order yet could go.
    pub retreat_options: Vec<(Location, Vec<Location>)>,
    /// Who owns each supply center (unowned ones are left out).
    pub centers: Vec<(ProvinceId, Power)>,
    /// Who last occupied each land province; provinces are coloured by it.
    pub control: Vec<(ProvinceId, Power)>,
}

impl Scene {
    /// The units on the board, without orders.
    pub fn position(game: &Game) -> Scene {
        let mut units: Vec<SceneUnit> = game
            .units
            .values()
            .map(|u| SceneUnit {
                power: u.power,
                unit_type: u.unit_type,
                location: u.location,
                retreating: false,
                dislodged: false,
            })
            .collect();
        units.extend(game.dislodged.values().map(|r| SceneUnit {
            power: r.unit.power,
            unit_type: r.unit.unit_type,
            location: r.unit.location,
            retreating: true,
            dislodged: false,
        }));
        let retreat_options = if game.phase.kind == PhaseKind::Retreat {
            game.dislodged
                .values()
                .map(|r| (r.unit.location, r.options.clone()))
                .collect()
        } else {
            Vec::new()
        };
        Scene {
            units,
            orders: Vec::new(),
            retreat_options,
            centers: game.centers.iter().map(|(&p, &power)| (p, power)).collect(),
            control: game.control.iter().map(|(&p, &power)| (p, power)).collect(),
        }
    }

    /// The position with the orders `powers` have submitted so far.
    pub fn pending(game: &Game, powers: impl IntoIterator<Item = Power>) -> Scene {
        let mut scene = Scene::position(game);
        for power in powers {
            let text = game.orders_of(power).join("\n");
            for parsed in parse_orders(game.map(), &text).into_iter().flatten() {
                scene.orders.push(SceneOrder {
                    power: Some(power),
                    order: parsed.order,
                    status: Status::Pending,
                });
            }
        }
        let ordered: Vec<ProvinceId> = scene.orders.iter().filter_map(|o| ordered_unit(&o.order)).collect();
        scene.retreat_options.retain(|(l, _)| !ordered.contains(&l.province));
        scene
    }

    /// The position with orders read from `text` instead of the ones
    /// submitted. Orders are checked as if a game master entered them
    /// ("France:" labels, or the power of the unit); the ones that are not
    /// possible are returned as errors and left out.
    pub fn with_orders(game: &Game, text: &str) -> (Scene, Vec<OrderError>) {
        let game = with_only(game, text);
        let scene = Scene::pending(&game.0, game.0.map().powers());
        (scene, game.1)
    }

    /// Adjudicates the orders in `text` (as [`Scene::with_orders`]) and draws
    /// the result: failed orders in red.
    pub fn adjudicated(game: &Game, text: &str) -> Result<(Scene, Vec<OrderError>, PhaseReport), GameError> {
        let (before, errors) = with_only(game, text);
        let mut after = before.clone();
        let report = after.process()?.clone();
        Ok((Scene::report(&before, &report), errors, report))
    }

    /// A phase that has been processed: `before` is the game just before
    /// adjudication, `report` the results. Each result's order is read back
    /// from its standard notation.
    pub fn report(before: &Game, report: &PhaseReport) -> Scene {
        let mut scene = Scene::position(before);
        scene.retreat_options.clear();
        for r in &report.results {
            let Some(Ok(parsed)) = parse_orders(before.map(), &r.order).into_iter().next() else {
                continue;
            };
            if r.result.contains("dislodged")
                && let Some(at) = ordered_unit(&parsed.order)
                && let Some(u) = scene
                    .units
                    .iter_mut()
                    .find(|u| u.location.province == at && !u.retreating)
            {
                u.dislodged = true;
            }
            scene.orders.push(SceneOrder {
                power: Some(r.power),
                order: parsed.order,
                status: status_of(&r.result),
            });
        }
        scene
    }
}

/// A copy of `game` whose orders are only those in `text`.
fn with_only(game: &Game, text: &str) -> (Game, Vec<OrderError>) {
    let mut game = game.clone();
    for power in game.map().powers() {
        game.submit(power, "");
    }
    let submission = game.submit_as_master(text);
    (game, submission.errors)
}

/// The province of the unit an order is for.
fn ordered_unit(order: &ParsedOrder) -> Option<ProvinceId> {
    match order {
        ParsedOrder::Hold { unit }
        | ParsedOrder::Move { unit, .. }
        | ParsedOrder::Support { unit, .. }
        | ParsedOrder::Convoy { unit, .. }
        | ParsedOrder::Retreat { unit, .. }
        | ParsedOrder::Disband { unit } => Some(unit.location.province),
        ParsedOrder::Build { location, .. } => Some(location.province),
        ParsedOrder::Waive => None,
    }
}

/// Reads the engine's result strings: "moves", "bounced", "ok, dislodged",
/// "bounced, disbanded", "disbanded (civil disorder)", ...
fn status_of(result: &str) -> Status {
    match result.split(',').next().unwrap_or_default().trim() {
        "bounced" | "cut" | "void" | "no convoy" => Status::Failed,
        _ => Status::Succeeded,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_strings() {
        assert_eq!(status_of("moves"), Status::Succeeded);
        assert_eq!(status_of("ok, dislodged"), Status::Succeeded);
        assert_eq!(status_of("bounced, dislodged"), Status::Failed);
        assert_eq!(status_of("bounced, disbanded"), Status::Failed);
        assert_eq!(status_of("no convoy"), Status::Failed);
        assert_eq!(status_of("disbanded (civil disorder)"), Status::Succeeded);
    }
}
