//! Home Village battle simulator. Stats come only from the game2sim export of the client's tables; behaviour the
//! tables do not state lives in [`rules`] so calibration against the real client can pin it down.

pub mod abi;
pub mod ability;
pub mod armory;
pub mod army;
pub mod battle;
pub mod data;
pub mod env;
pub mod eval;
pub mod ffi;
pub mod geom;
pub mod layout;
pub mod path;
pub mod plan;
pub mod rng;
pub mod rules;
pub mod spec;
