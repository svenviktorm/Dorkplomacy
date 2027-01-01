//! Diplomacy game engine: reads orders written as text, checks them against
//! the board, and adjudicates each phase. Maps (variants) are loaded from
//! JSON, see [`variant`].
//!
//! ```
//! use dorkplomacy_engine::Game;
//! use dorkplomacy_engine::map::standard::{FRANCE, GERMANY};
//!
//! let mut game = Game::standard();
//! let submission = game.submit(FRANCE, "A Par - Bur\nA Mar S A Par - Bur\nF Bre - Mao");
//! assert!(submission.errors.is_empty());
//! game.submit(GERMANY, "A Mun - Bur");
//! let report = game.process().unwrap();
//! assert!(report.results.iter().any(|r| r.order == "A Par - Bur" && r.result == "moves"));
//! ```

pub mod adjudicate;
pub mod game;
pub mod map;
pub mod options;
pub mod order;
pub mod parser;
mod save;
pub mod variant;

pub use game::{Game, Phase, PhaseKind, PhaseReport, Season, Submission, Unit};
pub use map::{Map, Power, UnitType};
pub use options::PhaseOptions;
pub use parser::{OrderError, parse_orders};
pub use variant::{VariantError, VariantFile};
