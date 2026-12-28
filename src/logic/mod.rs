//! Processors store compressed source. Compilation preserves instruction
//! indices so jumps, waits and invalid statements share the same program
//! counter. Runtime values distinguish numbers, content, references into
//! the live world and the processor's reusable query results.
//!
//! World processors can inspect and edit authoritative state. Permission
//! checks run before resolving a target or mutating the world.

mod builder;
mod bullet;
mod compiler;
mod container;
mod control;
mod executor;
mod layers;
mod locate;
mod lookup;
mod markers;
mod messages;
mod ops;
mod player_properties;
mod properties;
mod query;
mod radar;
mod sensing;
mod view;

pub(crate) use compiler::compile_for;
#[cfg(test)]
pub(crate) use compiler::compile_processor;

// Re-export the whole `logic` API under `crate::logic::*` exactly as it was
// when `logic` was a single file. Several items are only referenced from
// `#[cfg(test)]` or internally, so silence the unused-import lint on the wall.
#[allow(unused_imports)]
pub use compiler::{compile, compile_report, Assembler, Expr, MessageType, Program, RuntimeGlobal};
#[allow(unused_imports)]
pub use container::{
    parse_logic_container, LogicContainer, LOGIC_MAX_COMPRESSED, LOGIC_MAX_LINKS,
    LOGIC_MAX_NAME_LENGTH, LOGIC_MAX_UNCOMPRESSED,
};
#[allow(unused_imports)]
pub use executor::{
    format_number, lvar_bool, lvar_invalid, lvar_team, lvar_unit_type, lvar_unit_type_object,
    run_instruction, ApplyStatusSpec, DrawSpec, DrawType, ExecutorState, Instr, LObject, LVar,
    LogicRule, RadarSort, RadarSpec, RadarTarget, SetPropKey, SetPropSpec, SetRuleSpec, SpawnSpec,
    UcOp, UlocGroup, UlocKind, UlocSpec,
};
#[allow(unused_imports)]
pub use ops::{
    item_id_from_name, item_name_from_id, liquid_name_from_id, try_item_id_from_name,
    unit_name_from_id, Cond, LAccess, LookupKind, Op,
};
pub(crate) use ops::{liquid_id_from_name, simplex_raw2d_seeded};
#[allow(unused_imports)]
pub use view::{SensorValue, WorldView};

#[cfg(test)]
mod tests;
