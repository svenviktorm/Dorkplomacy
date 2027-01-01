//! Turns the text a player submits into [`ParsedOrder`]s.
//!
//! The syntax lives in `orders.par` and is compiled by Parol at build time
//! into `generated_parser.rs` / `grammar_trait.rs`. This module splits the
//! input into single orders, runs the generated parser on each, and resolves
//! the province names in the resulting syntax tree against the [`Map`].

#[allow(dead_code)]
mod generated_parser;
mod grammar;
#[allow(dead_code)]
mod grammar_trait;

use crate::map::{Coast, Location, Map, Power, UnitType};
use crate::order::{ParsedOrder, UnitRef};

use grammar::OrdersGrammar;
use grammar_trait as ast;

/// One order taken from the submitted text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedLine {
    /// 1-based line number in the submitted text.
    pub line: usize,
    /// The text of this order as submitted.
    pub text: String,
    /// The power named by the closest preceding label ("England:"), if any.
    pub power: Option<Power>,
    pub order: ParsedOrder,
}

/// An order that was not accepted, either because it could not be parsed or
/// because it is not possible on the current board.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
#[error("line {line}: \"{text}\": {message}")]
pub struct OrderError {
    pub line: usize,
    pub text: String,
    pub message: String,
}

/// Parses a block of orders: one per line, or several on a line separated
/// by `;`. Comments start with `#` or `//`.
///
/// A line consisting of a power name and a colon ("England:") labels the
/// orders after it; a label may also prefix an order on the same line.
///
/// Every order is parsed independently, so the result has one entry per
/// order, in input order, each either parsed or with the reason it was not.
pub fn parse_orders(map: &Map, input: &str) -> Vec<Result<ParsedLine, OrderError>> {
    let mut results = Vec::new();
    let mut power = None;
    for (i, line) in input.lines().enumerate() {
        let line_no = i + 1;
        let line = strip_comment(line);
        for text in line.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let error = |message: String| OrderError {
                line: line_no,
                text: text.to_string(),
                message,
            };
            match parse_one(map, text) {
                Ok((label, order)) => {
                    if let Some(label) = label {
                        power = Some(label);
                    }
                    if let Some(order) = order {
                        results.push(Ok(ParsedLine {
                            line: line_no,
                            text: text.to_string(),
                            power,
                            order,
                        }));
                    }
                }
                Err(message) => results.push(Err(error(message))),
            }
        }
    }
    results
}

fn strip_comment(line: &str) -> &str {
    let end = [line.find('#'), line.find("//")].into_iter().flatten().min();
    &line[..end.unwrap_or(line.len())]
}

/// Parses a single order (with optional power label).
fn parse_one(map: &Map, text: &str) -> Result<(Option<Power>, Option<ParsedOrder>), String> {
    let mut grammar = OrdersGrammar::default();
    generated_parser::parse(text, "orders", &mut grammar).map_err(|e| syntax_error(text, e))?;
    let line = grammar.line.ok_or("could not understand this order")?;

    let power = match &line.order_line_opt {
        Some(label) => {
            let name = label.power_label.word.word.text();
            Some(
                map.find_power(name)
                    .ok_or_else(|| format!("unknown power \"{name}\""))?,
            )
        }
        None => None,
    };
    let order = match &line.order_line_opt0 {
        Some(o) => Some(convert_order(map, &o.order)?),
        None => None,
    };
    Ok((power, order))
}

/// Parol's errors are detailed but aimed at grammar authors; players get a
/// short hint at where reading the order went wrong.
fn syntax_error(text: &str, err: parol_runtime::ParolError) -> String {
    use parol_runtime::{ParolError, ParserError, SyntaxError};

    let unexpected = |errors: &[SyntaxError]| {
        errors.first().and_then(|e| e.unexpected_tokens.first()).map(|t| {
            let start = t.token.start as usize;
            let end = (t.token.end as usize).min(text.len());
            text.get(start..end).unwrap_or_default().to_string()
        })
    };
    let at = match &err {
        ParolError::ParserError(ParserError::SyntaxErrors { entries }) => unexpected(entries),
        _ => None,
    };
    match at {
        Some(tok) if tok.is_empty() || tok == "$" => "order is incomplete".into(),
        Some(tok) => format!("did not expect \"{tok}\" here"),
        None => "could not understand this order".into(),
    }
}

fn convert_order(map: &Map, order: &ast::Order) -> Result<ParsedOrder, String> {
    Ok(match order {
        ast::Order::UnitOrder(o) => {
            let o = &o.unit_order;
            let unit = unit_ref(map, &o.unit_spec)?;
            let Some(action) = &o.unit_order_opt else {
                return Ok(ParsedOrder::Hold { unit });
            };
            match &*action.action {
                ast::Action::Hold(_) => ParsedOrder::Hold { unit },
                ast::Action::Move(m) => ParsedOrder::Move {
                    unit,
                    to: location(map, &m.r#move.location)?,
                    via_convoy: m.r#move.move_opt.is_some(),
                },
                ast::Action::Support(s) => {
                    let s = &s.support;
                    let supported = unit_ref(map, &s.unit_spec)?;
                    let to = match s.support_opt.as_ref().map(|o| &*o.supported_action) {
                        Some(ast::SupportedAction::ArrowLocation(m)) => Some(location(map, &m.location)?),
                        Some(ast::SupportedAction::HoldKw(_)) | None => None,
                    };
                    ParsedOrder::Support { unit, supported, to }
                }
                ast::Action::Convoy(c) => {
                    let c = &c.convoy;
                    ParsedOrder::Convoy {
                        unit,
                        convoyed: unit_ref(map, &c.unit_spec)?,
                        to: location(map, &c.location)?,
                    }
                }
                ast::Action::Retreat(r) => ParsedOrder::Retreat {
                    unit,
                    to: location(map, &r.retreat.location)?,
                },
                ast::Action::DisbandAction(_) => ParsedOrder::Disband { unit },
                ast::Action::BuildAction(_) => ParsedOrder::Build {
                    unit_type: unit.unit_type.ok_or("say which unit to build, e.g. \"Build A Par\"")?,
                    location: unit.location,
                },
            }
        }
        ast::Order::BuildOrder(b) => {
            let b = &b.build_order;
            ParsedOrder::Build {
                unit_type: unit_type(&b.unit_type),
                location: location(map, &b.location)?,
            }
        }
        ast::Order::DisbandOrder(d) => ParsedOrder::Disband {
            unit: unit_ref(map, &d.disband_order.unit_spec)?,
        },
        ast::Order::WaiveOrder(_) => ParsedOrder::Waive,
    })
}

fn unit_type(t: &ast::UnitType) -> UnitType {
    match t {
        ast::UnitType::ArmyKw(_) => UnitType::Army,
        ast::UnitType::FleetKw(_) => UnitType::Fleet,
    }
}

fn unit_ref(map: &Map, spec: &ast::UnitSpec) -> Result<UnitRef, String> {
    Ok(UnitRef {
        unit_type: spec.unit_spec_opt.as_ref().map(|o| unit_type(&o.unit_type)),
        location: location(map, &spec.location)?,
    })
}

fn location(map: &Map, loc: &ast::Location) -> Result<Location, String> {
    let words: Vec<&str> = std::iter::once(loc.word.word.text())
        .chain(loc.location_list.iter().map(|w| w.word.word.text()))
        .collect();
    let coast = match loc.location_opt.as_ref().map(|o| &*o.coast) {
        None => None,
        Some(ast::Coast::SlashWord(c)) => Some(vec![c.word.word.text()]),
        Some(ast::Coast::LParenWordCoastListRParen(c)) => Some(
            std::iter::once(c.word.word.text())
                .chain(c.coast_list.iter().map(|w| w.word.word.text()))
                .collect(),
        ),
    };
    resolve_location(map, &words, coast.as_deref())
}

/// Resolves a province name, possibly ending in a coast ("Spa nc",
/// "Spain north coast"), plus an explicitly marked coast ("/nc", "(nc)").
fn resolve_location(map: &Map, words: &[&str], coast: Option<&[&str]>) -> Result<Location, String> {
    let parse_coast = |words: &[&str]| {
        let text = words.join(" ");
        Coast::from_name(&text).ok_or_else(|| format!("unknown coast \"{text}\""))
    };
    let with_coast = |province, coast: Option<Coast>| {
        let Some(coast) = coast else {
            return Ok(Location::new(province));
        };
        if map.province(province).coasts.contains(&coast) {
            Ok(Location::with_coast(province, coast))
        } else {
            Err(format!("{} has no {}", map.province(province).name, coast.name()))
        }
    };
    let explicit = coast.map(parse_coast).transpose()?;

    if let Some(p) = map.lookup(&words.join(" ")) {
        return with_coast(p, explicit);
    }
    if explicit.is_none() {
        for k in 1..=2.min(words.len() - 1) {
            let (name, suffix) = words.split_at(words.len() - k);
            if let (Some(p), Ok(c)) = (map.lookup(&name.join(" ")), parse_coast(suffix)) {
                return with_coast(p, Some(c));
            }
        }
    }
    Err(format!("unknown province \"{}\"", words.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::standard;

    fn parse(text: &str) -> Vec<Result<ParsedLine, OrderError>> {
        parse_orders(&Map::standard(), text)
    }

    fn one(text: &str) -> ParsedOrder {
        let mut lines = parse(text);
        assert_eq!(lines.len(), 1, "{lines:?}");
        lines.pop().unwrap().unwrap_or_else(|e| panic!("{e}")).order
    }

    fn loc(s: &str) -> Location {
        Map::standard().location(s).unwrap()
    }

    fn unit(t: Option<UnitType>, s: &str) -> UnitRef {
        UnitRef {
            unit_type: t,
            location: loc(s),
        }
    }

    const A: Option<UnitType> = Some(UnitType::Army);
    const F: Option<UnitType> = Some(UnitType::Fleet);

    #[test]
    fn moves() {
        let expected = ParsedOrder::Move {
            unit: unit(A, "par"),
            to: loc("bur"),
            via_convoy: false,
        };
        for text in [
            "A Par - Bur",
            "a par-bur",
            "Army Paris -> Burgundy",
            "A Par moves to Bur",
            "A PAR TO BUR",
        ] {
            assert_eq!(one(text), expected, "{text}");
        }
        assert_eq!(
            one("Par - Bur"),
            ParsedOrder::Move {
                unit: unit(None, "par"),
                to: loc("bur"),
                via_convoy: false
            }
        );
        assert_eq!(
            one("A Lon - Tun via convoy"),
            ParsedOrder::Move {
                unit: unit(A, "lon"),
                to: loc("tun"),
                via_convoy: true
            }
        );
    }

    #[test]
    fn coasts() {
        let expected = ParsedOrder::Move {
            unit: unit(F, "mao"),
            to: loc("spa/nc"),
            via_convoy: false,
        };
        for text in [
            "F Mao - Spa/nc",
            "F MAO - Spa(nc)",
            "F Mid-Atlantic Ocean - Spain (north coast)",
            "F mid atlantic - spa nc",
            "Fleet Mid - Spain North Coast",
        ] {
            assert_eq!(one(text), expected, "{text}");
        }
        assert_eq!(
            one("F StP/sc - Bot"),
            ParsedOrder::Move {
                unit: unit(F, "stp/sc"),
                to: loc("bot"),
                via_convoy: false
            }
        );
        assert!(parse("F Lon/nc - Nth")[0].is_err());
    }

    #[test]
    fn supports_and_convoys() {
        assert_eq!(
            one("A Mun S A Par - Bur"),
            ParsedOrder::Support {
                unit: unit(A, "mun"),
                supported: unit(A, "par"),
                to: Some(loc("bur"))
            }
        );
        let hold = ParsedOrder::Support {
            unit: unit(F, "nth"),
            supported: unit(F, "lon"),
            to: None,
        };
        assert_eq!(one("F Nth S F Lon"), hold);
        assert_eq!(one("F North Sea supports F London holds"), hold);
        assert_eq!(
            one("F Nth C A Lon - Bel"),
            ParsedOrder::Convoy {
                unit: unit(F, "nth"),
                convoyed: unit(A, "lon"),
                to: loc("bel")
            }
        );
        assert_eq!(
            one("F English Channel convoys Army London to Belgium"),
            ParsedOrder::Convoy {
                unit: unit(F, "eng"),
                convoyed: unit(A, "lon"),
                to: loc("bel")
            }
        );
    }

    #[test]
    fn keywords_do_not_swallow_provinces() {
        // "Hol" starts like "hold", "Arm" like "army", "Den" like "d", ...
        assert_eq!(
            one("A Arm - Ank"),
            ParsedOrder::Move {
                unit: unit(A, "arm"),
                to: loc("ank"),
                via_convoy: false
            }
        );
        assert_eq!(one("F Hol H"), ParsedOrder::Hold { unit: unit(F, "hol") });
        assert_eq!(one("A Den D"), ParsedOrder::Disband { unit: unit(A, "den") });
        assert_eq!(
            one("A Bud S A Ser"),
            ParsedOrder::Support {
                unit: unit(A, "bud"),
                supported: unit(A, "ser"),
                to: None
            }
        );
        assert_eq!(
            one("F Con - Bul/ec"),
            ParsedOrder::Move {
                unit: unit(F, "con"),
                to: loc("bul/ec"),
                via_convoy: false
            }
        );
    }

    #[test]
    fn retreats_and_adjustments() {
        assert_eq!(
            one("A Mun R Boh"),
            ParsedOrder::Retreat {
                unit: unit(A, "mun"),
                to: loc("boh")
            }
        );
        assert_eq!(
            one("A Mun retreats to Boh"),
            ParsedOrder::Retreat {
                unit: unit(A, "mun"),
                to: loc("boh")
            }
        );
        assert_eq!(
            one("Build F StP/nc"),
            ParsedOrder::Build {
                unit_type: UnitType::Fleet,
                location: loc("stp/nc")
            }
        );
        assert_eq!(
            one("A Par B"),
            ParsedOrder::Build {
                unit_type: UnitType::Army,
                location: loc("par")
            }
        );
        assert_eq!(one("Remove A Mun"), ParsedOrder::Disband { unit: unit(A, "mun") });
        assert_eq!(one("waive"), ParsedOrder::Waive);
    }

    #[test]
    fn labels_lines_and_errors() {
        let lines = parse(
            "England:\n  F Lon - Nth  # opening\n\nFrance: A Par - Bur; A Mar H\nA Par - Xyz\nF Nth C\nItaly: A Ven H",
        );
        let summary: Vec<_> = lines
            .iter()
            .map(|r| match r {
                Ok(l) => (l.line, l.power, None),
                Err(e) => (e.line, None, Some(e.message.clone())),
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (2, Some(standard::ENGLAND), None),
                (4, Some(standard::FRANCE), None),
                (4, Some(standard::FRANCE), None),
                (5, None, Some("unknown province \"Xyz\"".into())),
                (6, None, Some("order is incomplete".into())),
                (7, Some(standard::ITALY), None),
            ]
        );
        let err = parse("A Par - - Bur").pop().unwrap().unwrap_err();
        assert_eq!(err.message, "did not expect \"-\" here");
    }
}
