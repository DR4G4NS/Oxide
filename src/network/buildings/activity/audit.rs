//! Keep the dispatch inventory tied to real update selection. A block
//! with an inherited empty update may still consume power or carry items.
use super::Turn;
use crate::{
    game::{
        block_names::block_name_from_id,
        content::{block_stats, BLOCK_COUNT},
    },
    network::{
        buildings::{construction::is_construct_block, processor},
        codec::Writes,
    },
};

fn role(block: i16) -> u8 {
    if !block_stats(block).update {
        return 0;
    }
    if is_construct_block(block) {
        return 2;
    }
    if processor::budget(block) > 0 {
        return 3;
    }
    if crate::game::content::is_core(block) {
        return 4;
    }
    match Turn::for_block(block) {
        Some(Turn::Consumption) if block == 420 => 5,
        None | Some(Turn::Consumption) => 1,
        Some(_) => 6,
    }
}

#[test]
fn block_turns_cover_active_content_and_identify_passive_callbacks() {
    let mut counts = [0; 7];
    let mut bytes = Vec::new();
    let mut gated = 0;
    for block in 0..BLOCK_COUNT as i16 {
        let kind = role(block);
        let disabled = block_stats(block).no_update_disabled;
        bytes.write_utf(block_name_from_id(block).unwrap()).unwrap();
        bytes.write_b(kind).unwrap();
        bytes.write_bool(disabled).unwrap();
        counts[usize::from(kind)] += 1;
        gated += i32::from(disabled);
    }
    assert_eq!(counts, [218, 12, 16, 4, 6, 1, 190]);
    assert_eq!(gated, 37);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("block-turns.bin"), bytes).unwrap();
    }
}
