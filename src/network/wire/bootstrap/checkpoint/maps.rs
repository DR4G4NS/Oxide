//! Save files store deltas. Identify their base before decoding a single
//! coordinate, without trusting a filesystem path supplied by JSON.
use super::{
    super::{campaign, HostMapSource},
    DynamicWorld, GameState, LoadedWorld,
};
use crate::{
    engine::{map_catalog::MapCatalog, world_stream},
    state::{
        campaign::Campaign,
        game_state::{GameMode, MapBase, MapStart},
    },
};
use std::{
    fs,
    io::{BufReader, Error, ErrorKind, Result},
    path::{Path, PathBuf},
};

#[derive(serde::Deserialize, Default)]
#[serde(default)]
pub(in crate::network::wire::bootstrap) struct Header {
    pub map_name: String,
    pub campaign: Campaign,
    map_start: Option<MapStart>,
}

pub(in crate::network::wire::bootstrap) fn header(save: &Path) -> Result<Option<Header>> {
    if !save.is_file() {
        return Ok(None);
    }
    // Legacy arrays and malformed files go to the existing load_tiles
    // reader, which owns format diagnostics.
    Ok(serde_json::from_reader(BufReader::new(fs::File::open(save)?)).ok())
}

fn local_path(save: &Path, generation: u64) -> PathBuf {
    save.with_file_name("match-bases")
        .join(format!("{generation:016x}.msav"))
}

fn mismatch() -> Error {
    Error::new(ErrorKind::InvalidData, "checkpoint requires the original map bytes; supply the matching --map-file or restore its local archive")
}

fn verify(base: MapBase, source: Option<&[u8]>) -> Result<()> {
    let generation = match base {
        MapBase::Msav { archive, .. } => archive,
        MapBase::Embedded => None,
    };
    if MapBase::of(source, generation) != base {
        return Err(mismatch());
    }
    Ok(())
}

fn selected(state: &GameState, save: &Path, name: &str, base: MapBase) -> Result<Option<Vec<u8>>> {
    let bytes = match base {
        MapBase::Embedded => return Ok(None),
        MapBase::Msav {
            archive: Some(id), ..
        } => fs::read(local_path(save, id))?,
        MapBase::Msav { archive: None, .. } => {
            let catalog = MapCatalog::installed(state.campaign_archive.as_ref());
            catalog.load(name).ok().flatten().ok_or_else(mismatch)?
        }
    };
    verify(base, Some(&bytes))?;
    Ok(Some(bytes))
}

pub(crate) fn initial_map(
    state: &GameState,
    save: &Path,
    explicit: Option<&Path>,
) -> Result<Option<(String, Vec<u8>)>> {
    if let Some(path) = explicit {
        let configured = state.map_name.read().clone();
        let name = if configured != "maze" {
            configured
        } else if let Some(record) = header(save)?.filter(|h| h.map_start.is_some()) {
            // The checkpoint may have been moved alongside a renamed original.
            // Startup verifies the fingerprint even for an explicit file.
            record.map_name
        } else {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("custom")
                .to_owned()
        };
        return Ok(Some((name, fs::read(path)?)));
    }
    let Some(header) = header(save)? else {
        return Ok(None);
    };
    let name = header.map_name;
    if let Some((id, path)) = campaign::restart_path(save, &header.campaign, &name)? {
        return Ok(Some((id, fs::read(path)?)));
    }
    let Some(start) = header.map_start else {
        return Ok(None);
    };
    if start.base == MapBase::Embedded {
        return Ok(None);
    }
    let bytes = selected(state, save, &name, start.base)?;
    Ok(bytes.map(|source| (name, source)))
}

pub(super) fn on_startup(
    state: &GameState,
    loaded: &LoadedWorld,
    source: Option<&[u8]>,
) -> Result<GameMode> {
    if loaded.campaign.active.is_none() {
        let base = if let Some(start) = loaded.map_start {
            verify(start.base, source)?;
            *state.mode.write() = start.mode;
            start.base
        } else {
            MapBase::of(source, None)
        };
        *state.extras.map_base.lock() = Some(base);
    }
    Ok(*state.mode.read())
}

pub(in crate::network::wire::bootstrap) fn bind_round(
    world: &DynamicWorld,
    source: &HostMapSource,
    native: bool,
    pending: &mut campaign::PendingArchives,
) -> Result<()> {
    let state = &world.game_state;
    let base = match source {
        HostMapSource::EmbeddedTemplate => MapBase::Embedded,
        HostMapSource::Msav(bytes) => {
            // Native slots are mutable and autosaves rotate. Also retain
            // direct hot-host files that have no exact installed key.
            let registered = !native
                && MapCatalog::installed(state.campaign_archive.as_ref())
                    .load(&state.map_name.read())
                    .ok()
                    .flatten()
                    .as_ref()
                    == Some(bytes);
            let archive = if registered {
                None
            } else {
                let id = rand::random::<u64>();
                pending.write_new(local_path(world.save_path(), id), bytes)?;
                Some(id)
            };
            MapBase::of(Some(bytes), archive)
        }
    };
    *state.extras.map_base.lock() = Some(base);
    Ok(())
}

pub(super) fn slot_template(
    old: &DynamicWorld,
    path: &Path,
    name: &str,
    start: Option<MapStart>,
) -> Result<Vec<u8>> {
    let Some(start) = start else {
        return Ok((*old.network_template).clone());
    };
    if *old.game_state.extras.map_base.lock() == Some(start.base) {
        return Ok((*old.network_template).clone());
    }
    match selected(&old.game_state, path, name, start.base)? {
        None => world_stream::embedded_map_template(),
        Some(source) => {
            world_stream::replace_map_from_msav(world_stream::embedded_template(), &source)
        }
    }
}
