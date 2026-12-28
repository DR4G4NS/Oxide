//! Translate a raw team table into the queues visible to builders. Raw
//! extraction and splicing keep the source header and bytes together.
use super::entity_content::EntityContent;
use crate::engine::typeio::{read_saved_object, TeamBlocks, TeamPlans};
use std::{
    collections::HashSet,
    io::{Cursor, Error, ErrorKind, Result},
};

pub(super) fn restore(bytes: &[u8], ids: &EntityContent, legacy: bool) -> Result<TeamBlocks> {
    let (raw, consumed) = TeamBlocks::decode(bytes)?;
    if consumed != bytes.len() {
        return Err(Error::new(ErrorKind::InvalidData, "trailing team plans"));
    }
    let mut result = TeamBlocks::default();
    let mut seen = HashSet::new();
    for group in raw.teams {
        let team = i32::from(group.team as u8);
        let slot = result.teams.iter().position(|entry| entry.team == team);
        let plans = if let Some(index) = slot {
            &mut result.teams[index].plans
        } else {
            result.teams.push(TeamPlans {
                team,
                plans: vec![],
            });
            &mut result.teams.last_mut().unwrap().plans
        };
        // Save3 appends the raw queue. From Save4 on, each record resets
        // this team and the first occurrence at a position wins.
        if !legacy {
            plans.clear();
            seen.clear();
        }
        for mut plan in group.plans {
            if !legacy && !seen.insert((plan.x, plan.y)) {
                continue;
            }
            plan.block = ids
                .content(1, plan.block)
                .ok_or_else(|| Error::new(ErrorKind::InvalidData, "invalid team plan block"))?;
            if matches!(plan.config.first(), Some(4 | 5 | 9 | 10 | 15 | 22 | 23)) {
                plan.config = read_saved_object(&mut Cursor::new(plan.config), ids)?;
            }
            plans.push(plan);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
