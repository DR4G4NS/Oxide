use super::*;
use crate::{
    engine::{
        msav_roundtrip as save,
        world_stream::{self, markers},
    },
    network::{
        buildings::construction::network_template_with_plans,
        codec::Writes,
        outbound::NOOP,
        wire::persistence::{load_tiles, persist_tiles},
        world::DynamicWorld,
    },
};
use std::sync::Arc;

const LOCALES: &str =
    r#"{"en":{"beacon":"Launch zone Ω","fallback":"Verified"},"es":{"beacon":"Zona"}} "#;

fn execute(world: &DynamicWorld, source: &str, privileged: bool) -> ExecutorState {
    let (program, diagnostics) = compile_report(source);
    assert!(diagnostics.is_empty(), "{diagnostics:?} {source}");
    let program = program.unwrap();
    let budget = program.instructions.len();
    let mut state = ExecutorState::new(program, vec![]);
    state.privileged = privileged;
    let view = WorldView {
        world,
        processor_pos: 0,
        out: &NOOP,
    };
    state.run_tick(Some(&view), budget);
    state
}

fn sample(world: &DynamicWorld, program: &str, out: &mut Vec<u8>) {
    let state = execute(world, program, true);
    out.write_utf(program).unwrap();
    out.write_utf(&state.text_buffer).unwrap();
    let bytes = world.strategy.markers.read().as_ref().unwrap().encode();
    out.write_i(bytes.len() as i32).unwrap();
    out.extend_from_slice(&bytes);
    assert_eq!(markers::Map::decode(&bytes).unwrap().encode(), bytes);
}

fn program(kind: &str, id: i32, phase: i32) -> String {
    let name = if phase % 2 == 0 { "@copper" } else { "@dagger" };
    let on = phase % 2;
    let alt = phase / 2 % 2;
    let index = phase % 4;
    format!(
        "set n {id}
makemarker {kind} n 3.75 -5.125 true
makemarker point n 100 200 false
setmarker world n {on}
setmarker minimap n {alt}
setmarker light n {on}
setmarker autoscale n {alt}
setmarker drawLayer n 137.25
setmarker pos n -9.5 11.75
setmarker endPos n 3.25 18.625
setmarker radius n 8.5
setmarker stroke n 2.625
setmarker outline n {alt}
setmarker rotation n 41.25
setmarker shape n 11 {on} {alt}
setmarker arc n -7.5 177.5
setmarker fontSize n 4.5
setmarker textHeight n 5
setmarker textAlign n 2
setmarker lineAlign n 8
setmarker labelFlags n {on} {alt}
setmarker textureSize n 3.75 4.25
setmarker posi n {index} 1.5 null
setmarker uvi n {index} 0.35 0.5
packcolor col 0.125 0.375 0.75 0.875
packcolor other 0.75 0.25 1 0.5
setmarker color n col
setmarker colori n {index} other
localeprint \"beacon\"
print \" - \"
print n
setmarker flushText n false
print \"white\"
setmarker texture n {alt} {name}
localeprint \"fallback\"
localeprint 3"
    )
}

#[test]
fn marker_edits_survive_checkpoint_msav_and_join_with_localized_text() {
    let mut world = logic_test_world("markers");
    world.floors.fill(33);
    world.network_template = Arc::new(markers::localized_template(LOCALES));
    let mut data = vec![];
    let mut count = 0;
    for phase in 0..4 {
        for (n, name) in [
            "shapeText",
            "point",
            "shape",
            "text",
            "line",
            "texture",
            "quad",
            "light",
        ]
        .iter()
        .enumerate()
        {
            let id = phase * 100 + n as i32 - 4;
            sample(&world, &program(name, id, phase), &mut data);
            count += 1;
        }
    }
    for code in [
        "makemarker quad 999 2 11\nsetmarker posi 999 3 null 17",
        "makemarker Shape 999 21 22 false\nsetmarker pos 999 3 8",
        "makemarker Line 999 4 5 true\nsetmarker posi 999 0 6 7\nsetmarker posi 999 1 null 9",
        "setmarker remove 999\nprint \"retain\"\nsetmarker flushText 999 true",
        "makemarker text 999 0 0\nprint \"label\"\nsetmarker flushText 999 false",
        "makemarker texture 9100 -2 4 true\nsetmarker texture 9100 false \"custom-region\"",
        "makemarker ShapeText 9101 1 9 true\nprintchar 65\nprintchar @copper\nsetmarker flushText 9101 false",
        "setmarker remove 9101\nsetmarker remove 9100\nsetmarker remove 999",
    ]{
        sample(&world,code,&mut data);
        count+=1;
    }
    assert_eq!(count, 40);
    let expected = world.strategy.markers.read().as_ref().unwrap().encode();
    assert_eq!(markers::Map::decode(&expected).unwrap().0.len(), 32);
    persist_tiles(
        &world.save_path,
        &world.tiles,
        &world.game_state,
        &world.enemies,
        &world.base_buildings,
        &world.player_profiles,
        &world.building_commands,
        &world.unit_orders,
        &world.team_build_plans.read(),
        &world,
        &world.logic_flags,
        &world.puddles,
        save::rules_json_from_world(&world),
    )
    .unwrap();
    let loaded = load_tiles(&world.save_path, Some((32, 32))).unwrap();
    std::fs::remove_file(&world.save_path).unwrap();
    assert_eq!(expected, loaded.markers.as_ref().unwrap().encode());
    *world.strategy.markers.write() = loaded.markers;
    let msav = save::save_msav_world(&world).unwrap();
    assert_eq!(world_stream::msav_markers(&msav).unwrap(), expected);
    let restored = save::load_msav_world(&msav, "markers-after").unwrap();
    let original = save::save_msav_world(&restored).unwrap();
    assert_eq!(world_stream::msav_markers(&original).unwrap(), expected);
    // Existing marker values come from the loaded binary map, including
    // vertices whose byte representation is not valid UTF-8.
    sample(&restored,"setmarker pos -4 null 21\nlocaleprint \"beacon\"\nsetmarker flushText -4 false\nsetmarker remove 202",&mut data);
    let live = restored.strategy.markers.read().as_ref().unwrap().encode();
    let template = network_template_with_plans(&restored).unwrap();
    let join = world_stream::personalize_current_with_state_mode(
        &template,
        1_000_001,
        "Explorer",
        -1,
        (80., 80.),
        1,
        50.,
        60.,
    )
    .unwrap();
    assert_eq!(world_stream::inspect_markers(&join).unwrap(), live);
    if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        let dir = std::path::PathBuf::from(dir);
        for (name, bytes) in [
            ("markers.bin", data),
            ("markers.msav", msav),
            ("markers.net", join),
        ] {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
    }
}

#[test]
fn invalid_marker_regions_fail_before_application_and_local_scripts_cannot_edit() {
    let mut world = logic_test_world("marker-limits");
    world.network_template = Arc::new(markers::localized_template(LOCALES));
    let state = execute(
        &world,
        "makemarker shape 2 1 1\nsetmarker remove 3\nlocaleprint \"beacon\"",
        false,
    );
    assert!(state.text_buffer.is_empty());
    assert!(world.strategy.markers.read().is_none());
    let state = execute(
        &world,
        "localeprint \"beacon\"\nlocaleprint \"missing\"\nlocaleprint 12",
        true,
    );
    assert_eq!(state.text_buffer, "Launch zone Ω???missing???");
    let message = "á".repeat(402);
    let state = execute(
        &world,
        &format!("print \"{message}\"\nprintchar 90\nlocaleprint \"fallback\""),
        true,
    );
    assert_eq!(state.text_buffer, "á".repeat(400));
    let (p, d) = compile_report("setmarker text m hello");
    assert!(matches!(p.unwrap().instructions[0], Instr::NoOp));
    assert!(!d.is_empty());
    execute(&world, "makemarker shape 8 2 4 true", true);
    let bytes = world.strategy.markers.read().as_ref().unwrap().encode();
    for i in 0..bytes.len() {
        assert!(markers::Map::decode(&bytes[..i]).is_err());
    }
    for bad in [
        b"{}{}".as_slice(),
        b"{i\x01a{}}",
        b"{i\x011{}i\x011{}}",
        b"{i\x011S}",
    ] {
        assert!(markers::Map::decode(bad).is_err());
    }
}
