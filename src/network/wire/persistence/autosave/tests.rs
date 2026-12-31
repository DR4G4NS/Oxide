use super::*;
use crate::{
    network::{
        codec::Writes,
        wire::{bootstrap::prepare_round, persistence::PersistJob},
    },
    state::{
        administration::{hosting::Activity, Administration},
        game_state::{GameMode, GameState},
    },
};
use std::time::Duration;

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("oxide-hosting-{:016x}", rand::random::<u64>()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn hosting_defaults_roundtrip_and_keep_the_older_json_schedule() {
    let tmp = Folder::new();
    let path = tmp.0.join("admin.json");
    fs::write(&path, r#"{"hosting":{"motd":"Hello"}}"#).unwrap();
    let admin = Administration::with_file(path.clone());
    assert_eq!(admin.policy(), Policy::default());
    admin.set_autosave_interval_secs(57);
    for (key, value) in [
        ("autoPause", "on"),
        ("autosave", "true"),
        ("autosaveAmount", "3"),
        ("autosaveSpacing", "11"),
    ] {
        admin.set_hosting(key, value).unwrap();
    }
    for (key, bad) in [
        ("autosaveAmount", "0"),
        ("autosaveSpacing", "-1"),
        ("autosaveSpacing", "35791395"),
        ("autosaveAmount", "broken"),
    ] {
        assert!(admin.set_hosting(key, bad).is_err());
    }
    let admin = Administration::with_file(path);
    assert_eq!(admin.hosting().motd, "Hello");
    assert_eq!(admin.autosave_interval_secs(), 57);
    assert_eq!(
        admin.policy(),
        Policy {
            auto_pause: true,
            autosave: true,
            autosave_spacing: 11,
            autosave_amount: 3,
        }
    );
    for key in ["autoPause", "autosave", "autosaveAmount", "autosaveSpacing"] {
        admin.set_hosting(key, "default").unwrap();
    }
    assert_eq!(admin.policy(), Policy::default());
}

fn archive(keep: usize) -> Archive {
    Archive {
        bytes: vec![3, 7, 9],
        keep,
        _slot: Arc::new(()),
    }
}

#[test]
fn native_rotation_keeps_the_last_good_copy_after_io_and_generation_failures() {
    let tmp = Folder::new();
    let base = tmp.0.join("level.json");
    let dir = directory(&base);
    fs::create_dir(&dir).unwrap();
    let other = dir.join("auto_custom.msav");
    fs::write(&other, [9]).unwrap();
    let old = filename("Ma/zé ..", UNIX_EPOCH);
    let new = filename("Ma/zé ..", UNIX_EPOCH + Duration::from_secs(1));
    assert_eq!(old, "auto_Ma_zé____01-01-1970_00-00-00.msav");
    assert!(owned(&old));
    fs::write(dir.join(&old), [11]).unwrap();
    assert!(named(&base, &format!("../{old}")).is_err());
    assert_eq!(select(&base).unwrap(), Some(old.clone()));
    let state = GameState::new();
    let permit = SavePermit::new(&state);
    *permit.epoch.lock() = None;
    let target = dir.join(&new);
    assert_eq!(
        archive(1).write(&target, Some(&permit)).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    assert!(!target.exists());
    fs::create_dir(&target).unwrap();
    assert!(archive(1).write(&target, None).is_err());
    assert_eq!(fs::read(dir.join(&old)).unwrap(), [11]);
    assert_eq!(list(&base).unwrap(), [format!("auto/{old}")]);
    fs::remove_dir(&target).unwrap();
    archive(1).write(&target, None).unwrap();
    assert_eq!(list(&base).unwrap(), [format!("auto/{new}")]);
    assert_eq!(fs::read(other).unwrap(), [9]);
    assert_eq!(fs::read(&target).unwrap(), [3, 7, 9]);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
}

fn rotation(data: &mut Vec<u8>) {
    for tied in [false, true] {
        let tmp = Folder::new();
        let base = tmp.0.join("level.json");
        let dir = directory(&base);
        fs::create_dir(&dir).unwrap();
        for id in [10, 11, 12, 13] {
            let path = dir.join(filename(&id.to_string(), UNIX_EPOCH));
            let file = fs::File::create_new(&path).unwrap();
            let offset = if id == 12 { 0 } else { id } * if tied { 1 } else { 500000 };
            file.set_modified(UNIX_EPOCH + Duration::from_millis(1_795_000_000_000 + offset))
                .unwrap();
        }
        let picked = select(&base).unwrap().unwrap();
        let index = entries(&dir)
            .unwrap()
            .iter()
            .position(|item| item.name == picked)
            .unwrap();
        if tied {
            assert_eq!(index, 3);
        } else {
            assert!(picked.starts_with("auto_12_"));
        }
        data.write_bool(tied).unwrap();
        data.write_b(if tied { index as u8 } else { 12 }).unwrap();
        let target = dir.join(filename("next", UNIX_EPOCH));
        archive(3).write(&target, None).unwrap();
        let kept = list(&base).unwrap();
        assert_eq!(kept.len(), 3);
        if !tied {
            for id in ["11", "13"] {
                assert!(kept
                    .iter()
                    .any(|file| file.starts_with(&format!("auto/auto_{id}_"))));
            }
        }
    }
}

fn timeline(data: &mut Vec<u8>) {
    let mut activity = Activity::default();
    let mut paused = false;
    let mut saves = Vec::new();
    // Timestamps, spacing, saving, autoPause, empty and manual action.
    let events = [
        (0., 2, true, true, true, -1),
        (120., 2, true, true, true, -1),
        (120., 2, true, true, false, -1),
        (120., 2, true, true, false, -1),
        (239.99, 2, true, true, false, -1),
        (240., 2, true, true, false, 1),
        (240., 2, true, false, false, -1),
        (240., 2, true, true, false, 0),
        (300., 2, true, true, true, -1),
        (300., 2, true, false, true, -1),
        (300., 1, true, false, true, -1),
        (900., 1, false, false, false, -1),
        (900., 1, true, false, false, -1),
        (10., 1, true, false, false, -1),
        (10., 0, true, true, true, -1),
        (10., 0, true, true, false, 1),
        (10., 0, true, true, false, -1),
        (10., 0, true, false, false, 0),
    ];
    data.write_b(events.len() as u8).unwrap();
    for (index, (now, spacing, autosave, auto_pause, empty, manual)) in
        events.into_iter().enumerate()
    {
        if manual >= 0 {
            activity.empty_pause = false;
            paused = manual != 0;
        }
        let policy = Policy {
            auto_pause,
            autosave,
            autosave_spacing: spacing,
            ..Policy::default()
        };
        let save = activity.update(policy, now, empty, &mut paused);
        if save {
            saves.push(index);
        }
        data.write_f(now).unwrap();
        data.write_i(spacing).unwrap();
        for flag in [autosave, auto_pause, empty] {
            data.write_bool(flag).unwrap();
        }
        data.write_b(manual as u8).unwrap();
        for flag in [paused, activity.empty_pause, save] {
            data.write_bool(flag).unwrap();
        }
    }
    assert_eq!(saves, [0, 3, 7, 10, 12, 13, 14, 17]);
}

#[test]
fn server_autosaves_follow_arc_time_manual_pause_ownership_and_file_selection() {
    let mut data = vec![];
    timeline(&mut data);
    rotation(&mut data);
    let seconds = [
        0,
        59,
        86400,
        951782400,
        1709164800,
        4107542400,
        13574563200,
        253402300799,
    ];
    data.write_b(seconds.len() as u8).unwrap();
    for t in seconds {
        data.write_l(t as i64).unwrap();
        data.write_utf(&stamp(UNIX_EPOCH + Duration::from_secs(t)))
            .unwrap();
    }
    let folder = Folder::new();
    let base = folder.0.join("live.json");
    let state = GameState::new();
    state.start_hosting("maze".to_owned(), GameMode::Survival);
    let world = prepare_round(
        &state,
        crate::engine::world_stream::embedded_map_template().unwrap(),
        "maze".to_owned(),
        base.clone(),
        None,
    )
    .unwrap();
    world.game_state.wave.store(47, Ordering::Relaxed);
    let worker = PersistenceWorker::spawn();
    let policy = Policy {
        auto_pause: true,
        autosave: true,
        ..Policy::default()
    };
    worker.update_hosting(&world, policy).unwrap();
    assert!(world.game_state.is_paused.load(Ordering::Relaxed));
    world.game_state.wave.store(48, Ordering::Relaxed);
    worker.update_hosting(&world, Policy::default()).unwrap();
    assert!(world.game_state.is_active());
    let (reply, done) = tokio::sync::oneshot::channel();
    worker.finish(PersistJob::capture(&world, base.clone()), reply);
    done.blocking_recv().unwrap().unwrap();
    let selected = select(&base).unwrap().unwrap();
    let bytes = fs::read(named(&base, &selected).unwrap()).unwrap();
    let restored = crate::engine::msav_roundtrip::load_msav_world(&bytes, "reload").unwrap();
    assert_eq!(restored.game_state.wave.load(Ordering::Relaxed), 47);
    if let Some(path) = std::env::var_os("OXIDE_HOSTING_FIXTURES") {
        let path = PathBuf::from(path);
        fs::write(path.join("hosting.bin"), data).unwrap();
        fs::write(path.join("autosaved.msav"), bytes).unwrap();
    }
}
