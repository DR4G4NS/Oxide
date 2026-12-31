//! Network fields which survive replacing a map with an MSAV.
//! The immutable built-in stream is shared by every map import.
use super::*;
use std::{borrow::Cow, sync::OnceLock};

#[derive(Clone)]
pub(super) struct Sections {
    header: Vec<u8>,
    player: Vec<u8>,
    before_map: Vec<u8>,
    mapping: Vec<u8>,
    entities: Vec<u8>,
}

impl Sections {
    fn parse(compressed: &[u8]) -> std::io::Result<Self> {
        let world = decompress_limited(compressed, "world stream")?;
        let (meta, after_meta) = locate_network_metadata_range(&world)?;
        let (content, after_content) = locate_network_content_range(&world)?;
        let (map, after_map) = locate_network_map_range(&world)?;
        let tail = locate_trailing_sections(&world, after_map)?;
        Ok(Self {
            header: world[..meta].to_vec(),
            player: world[after_meta..content].to_vec(),
            before_map: world[after_content..map].to_vec(),
            mapping: world[after_map..tail.plans.start].to_vec(),
            entities: world[tail.plans.end..tail.markers_start].to_vec(),
        })
    }

    pub(super) fn assemble(&self, metadata: &[u8], save: &ExtractedMsav) -> Vec<u8> {
        [
            &self.header,
            metadata,
            &self.player,
            &save.content,
            &self.before_map,
            &save.map,
            &self.mapping,
            &save.team_blocks,
            &self.entities,
            &save.markers,
            &save.custom,
        ]
        .concat()
    }
}

pub(super) fn sections(compressed: &[u8]) -> std::io::Result<Cow<'static, Sections>> {
    static EMBEDDED: OnceLock<Sections> = OnceLock::new();
    if compressed != embedded_template() {
        return Sections::parse(compressed).map(Cow::Owned);
    }
    if let Some(base) = EMBEDDED.get() {
        return Ok(Cow::Borrowed(base));
    }
    // Parse before publication so validation errors propagate normally.
    // Keep only the fields copied into every output, never the original map.
    let base = Sections::parse(compressed)?;
    Ok(Cow::Borrowed(EMBEDDED.get_or_init(|| base)))
}
