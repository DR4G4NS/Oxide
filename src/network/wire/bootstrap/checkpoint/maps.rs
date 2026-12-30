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

fn archive_base(path: &Path, bytes: &[u8], pending: &mut campaign::PendingArchives) -> Result<u64> {
    let id = rand::random();
    pending.write_new(local_path(path, id), bytes)?;
    Ok(id)
}

/// A slot can outlive a file passed once at startup. Keep its original
/// bytes available even when the operator edits or removes that file.
pub(crate) fn retain_explicit_file(world: &DynamicWorld, bytes: &[u8]) -> Result<()> {
    let mut base = world.game_state.extras.map_base.lock();
    let Some(MapBase::Msav { archive, .. }) = *base else {
        // A managed sector has its own generation in campaign-sectors.
        return Ok(());
    };
    let save = world.save_path();
    if let Some(id) = archive {
        if fs::read(local_path(save, id)).is_ok_and(|stored| stored == bytes) {
            return Ok(());
        }
    }
    let mut pending = campaign::PendingArchives::default();
    let id = archive_base(save, bytes, &mut pending)?;
    *base = Some(MapBase::of(Some(bytes), Some(id)));
    pending.commit();
    Ok(())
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
                Some(archive_base(world.save_path(), bytes, pending)?)
            };
            MapBase::of(Some(bytes), archive)
        }
    };
    *state.extras.map_base.lock() = Some(base);
    Ok(())
}

pub(super) struct SlotMap {
    pub name: String,
    pub template: Vec<u8>,
    pub size: (i32, i32),
    pub source: Option<Vec<u8>>,
}

impl SlotMap {
    fn native(name: String, bytes: Vec<u8>) -> Result<Self> {
        let meta = crate::engine::SaveIO::read_meta(bytes.as_slice())?;
        Ok(Self {
            name,
            template: world_stream::replace_map_from_msav(
                world_stream::embedded_template(),
                &bytes,
            )?,
            size: (i32::from(meta.width), i32::from(meta.height)),
            source: Some(bytes),
        })
    }
}

/// Resolve the immutable source first. Coordinates in a different slot
/// can legitimately lie outside the current map, or vice versa.
pub(super) fn slot_map(
    old: &DynamicWorld,
    path: &Path,
    saved: &crate::network::world::PersistedWorldCompat,
) -> Result<SlotMap> {
    use crate::network::{
        protocol::{MAP_HEIGHT, MAP_WIDTH},
        world::PersistedWorldCompat,
    };
    let active = old.game_state.map_name.read().clone();
    if let PersistedWorldCompat::Current(saved) = saved {
        let name = &saved.map_name;
        if let Some((id, archive)) = campaign::restart_path(path, &saved.campaign, name)? {
            return SlotMap::native(id, fs::read(archive)?);
        }
        if let Some(start) = saved.map_start {
            if name.is_empty() {
                return Err(mismatch());
            }
            // An explicit --map-file need not be installed in the catalog.
            // An immutable archive must still exist for the next cold boot.
            let same_file = active == *name
                && matches!(start.base, MapBase::Msav { archive: None, .. })
                && *old.game_state.extras.map_base.lock() == Some(start.base);
            if !same_file {
                return match selected(&old.game_state, path, name, start.base)? {
                    Some(bytes) => SlotMap::native(name.clone(), bytes),
                    None => Ok(SlotMap {
                        name: name.clone(),
                        template: world_stream::embedded_map_template()?,
                        size: (MAP_WIDTH, MAP_HEIGHT),
                        source: None,
                    }),
                };
            }
        } else if !name.is_empty() && *name != active {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "save slot belongs to a different map",
            ));
        }
    }
    Ok(SlotMap {
        name: active,
        template: (*old.network_template).clone(),
        size: (old.width, old.height),
        source: None,
    })
}
