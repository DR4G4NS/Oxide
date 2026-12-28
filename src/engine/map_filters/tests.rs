use super::*;
use crate::engine::world_stream;
use flate2::{write::GzEncoder, Compression};
use std::io::Write;

fn empty(width: u16, height: u16) -> NetworkMap {
    let area = usize::from(width) * usize::from(height);
    NetworkMap {
        width,
        height,
        blocks: vec![0; area],
        block_centers: vec![true; area],
        floors: vec![33; area],
        overlays: vec![0; area],
        tile_data: vec![0; area],
        tile_extras: vec![],
        buildings: vec![],
    }
}

#[test]
fn filter_defaults_distinguish_legacy_missing_and_explicitly_empty_lists() {
    let build = |n| vec![(String::from("build"), format!("{n}"))];
    assert_eq!(recipe::filters(&[]).len(), 35);
    assert_eq!(recipe::filters(&build(82)).len(), 0);
    assert_eq!(recipe::filters(&build(83)).len(), 35);
    for raw in ["[]", "{}"] {
        assert!(recipe::filters(&[("genfilters".into(), raw.into())]).is_empty());
    }
    let mut map = empty(2, 3);
    map.overlays.fill(1);
    let details = apply(
        &mut map,
        &[("genfilters".into(), "[{class:enemySpawn,amount:2}]".into())],
        [1, 2],
        57,
    );
    assert_eq!(map.enemy_spawns().len(), 2);
    assert_eq!(details.filters, 1);
}

#[test]
fn fresh_maps_apply_filters_in_registration_order_and_keep_packed_tile_data() {
    let mut demo = empty(17, 11);
    demo.tile_extras.push((0, [1, 2, 3, 4, 5, 6]));
    demo.tile_data[0] = 18;
    let run=apply(&mut demo,&[("genfilters".into(),"[{class:scatter,chance:1,floor:snow},{class:scatter,flooronto:snow,chance:1,block:boulder},{class:mirror,angle:90}]".into())],[1,2],22);
    assert_eq!(run.filters, 3);
    assert!(demo.blocks.iter().all(|&b| b == 111));
    assert_eq!(demo.tile_data[10 * 17], 18);
    assert_eq!(demo.tile_extras.len(), 2);
    let Some(path) = std::env::var_os("OXIDE_FILTER_FIXTURES") else {
        return;
    };
    let root = std::path::PathBuf::from(path);
    let paths = std::fs::read_to_string(root.join("catalog.txt")).unwrap();
    let mut cases = Vec::new();
    for (i, name) in paths.lines().enumerate() {
        cases.push((i, name, ""));
    }
    assert_eq!(cases.len(), 114);
    cases.extend([
        (38,"buffered","[{class:terrain,threshold:0.67,circleScl:0.8},{class:ore,threshold:0.52},{class:distort},{class:median,percentile:0.65},{class:oreMedian},{class:blend}]"),
        (10,"post","[{class:scatter,block:boulder,chance:0.35},{class:spawnPath,radius:4},{class:enemySpawn}]"),
        (13,"mirror","[{class:mirror,axisX:0.36,axisY:0.61,angle:30},{class:mirror,angle:90,rotate:true}]"),
        (8,"rivers","[{class:riverNoise,scl:29.89,octaves:4},{class:noise,tilt:0.7},{class:clear,target:stone-wall}]"),
    ]);
    let mut recipes = String::new();
    for (n, (index, name, custom)) in cases.into_iter().enumerate() {
        let seed = 13_579_243 + 197 * n as i64;
        let raw = std::fs::read(root.join(format!("{index}.msav"))).unwrap();
        let stream =
            world_stream::replace_map_from_msav(world_stream::embedded_template(), &raw).unwrap();
        let mut meta = world_stream::inspect_metadata(&stream).unwrap();
        if !custom.is_empty() {
            meta.tags.retain(|(k, _)| k != "genfilters");
            meta.tags.push(("genfilters".into(), custom.to_owned()));
        }
        let mut map = world_stream::inspect_map(&stream).unwrap();
        let rules: serde_json::Value =
            serde_json::from_str(&crate::engine::arc_json::arc_json_to_strict(&meta.rules))
                .unwrap();
        let team =
            |key: &str, fallback: u8| rules[key].as_u64().map(|i| i as u8).unwrap_or(fallback);
        let generated = apply(
            &mut map,
            &meta.tags,
            [team("defaultTeam", 1), team("waveTeam", 2)],
            seed,
        );
        let sector = include_str!("../../game/sectors.tsv")
            .lines()
            .skip(1)
            .filter_map(|line| crate::game::campaign::preset(line.split_once('\t')?.0))
            .find(|p| format!("maps/{}.msav", p.map_path()) == name);
        if let Some(part) = sector {
            let rules = crate::network::units::parse_wave_rules(&meta.rules);
            let climate = rules.preset_weather(&map, seed);
            let json = serde_json::json!({"weather":climate.iter().map(|w|w.json()).collect::<Vec<_>>(),"sector":part.sector});
            std::fs::write(root.join(format!("{index}.climate")), json.to_string()).unwrap();
        }
        recipes.push_str(&format!(
            "{index}\t{name}\t{seed}\t{}\t{}\t{}\t{custom}\n",
            generated.filters, generated.random.0 as i64, generated.random.1 as i64
        ));
        let mut data = Vec::with_capacity(map.blocks.len() * 13);
        let mut extras = map.tile_extras.into_iter().peekable();
        for i in 0..map.blocks.len() {
            data.extend(map.floors[i].to_be_bytes());
            data.extend(map.overlays[i].to_be_bytes());
            data.extend(map.blocks[i].to_be_bytes());
            data.push(map.tile_data[i]);
            data.extend(
                extras
                    .next_if(|&(j, _)| j == i)
                    .map_or([0; 6], |(_, bytes)| bytes),
            );
        }
        let mut file = GzEncoder::new(
            std::fs::File::create(root.join(format!("{n}.terrain.gz"))).unwrap(),
            Compression::fast(),
        );
        file.write_all(&data).unwrap();
        file.finish().unwrap();
    }
    std::fs::write(root.join("filters.tsv"), recipes).unwrap();
}
