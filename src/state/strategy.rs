//! Transient state of each team's squad controller. Explicit movement orders
//! are stored on the ordinary command path and survive independently of it.
use dashmap::DashMap;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default)]
pub(crate) struct Strategy {
    pub commanders: DashMap<u8, Commander>,
    pub bases: parking_lot::Mutex<HashMap<u8, Base>>,
    pub units: DashMap<i32, Orders>,
}

#[derive(Debug, Default)]
pub(crate) struct Base {
    pub last_spawn: f32,
    pub refresh: f32,
    pub step: f32,
    pub started: bool,
    pub recovered_plans: bool,
    pub scanning: bool,
    pub cursor: Option<(i32, i32)>,
    pub steps: i32,
    pub corridor: HashSet<i32>,
    pub path_progress: HashSet<i32>,
}

#[derive(Debug, Default)]
pub(crate) struct Commander {
    pub last_update: f32,
    pub last_spawn: f32,
    pub damaged: HashMap<i32, i16>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Defense {
    Position(f32, f32),
    Target(u8, i32),
}

#[derive(Debug, Default)]
pub(crate) struct Orders {
    pub defense: Option<Defense>,
    pub unreachable: HashSet<i32>,
}
