//! Enemy groups for generated Serpulo maps. The stream restarts at the
//! sector number after terrain and base generation. Even a single eligible
//! unit family consumes an index draw, unlike Seq.random.
use super::MapSpawnGroup;
use crate::{engine::arc_rand::ArcRand, game::status::STATUS_BOSS};

struct Progression {
    random: ArcRand,
    families: Vec<[i16; 5]>,
    difficulty: f32,
    shields: f32,
    bands: Vec<MapSpawnGroup>,
}

fn group(unit_type: i16, begin: i32) -> MapSpawnGroup {
    MapSpawnGroup {
        unit_type,
        begin,
        end: i32::MAX,
        spacing: 1,
        max: 40,
        scaling: i32::MAX as f32,
        unit_amount: 1,
        shields: 0.,
        shield_scaling: 0.,
        spawn: -1,
        effect: -1,
        items: vec![],
        payloads: vec![],
        team: None,
    }
}

impl Progression {
    fn next_int(&mut self, low: i32, high: i32) -> i32 {
        low + self.random.below((high - low + 1) as u32) as i32
    }
    fn family(&mut self) -> [i16; 5] {
        self.families[self.random.below(self.families.len() as u32) as usize]
    }
    fn add_line(&mut self, start: i32) {
        let mut family = self.family();
        let mut rank = 0;
        let mut wave = start;
        while wave < 150 {
            let span = self.next_int(8, 16) + (5. - 5. * self.difficulty) as i32 + 4 * rank;
            let next = wave + span;
            let strength = 1 + rank as u32;
            let mut main = group(family[rank as usize], wave);
            main.unit_amount = if wave == start { 1 } else { 6 / strength };
            main.spacing = if start == 0 {
                1
            } else {
                self.next_int(1, 2) as u32
            };
            if next < 150 {
                main.end = next;
            }
            main.max = 13;
            let r = self.random.next_float();
            main.scaling = if self.difficulty < 0.4 {
                2.5 + 2.5 * r
            } else {
                1. + 3. * r
            } * strength as f32;
            main.shield_scaling = self.shields;
            main.shields = ((wave - 30) as f32 * self.shields).max(0.);

            let mut tail = group(main.unit_type, next - 1);
            tail.end = next + self.next_int(6, 10);
            tail.max = 6;
            tail.unit_amount = 3 / strength;
            tail.scaling = 2. + 2. * self.random.next_float();
            tail.spacing = self.next_int(2, 4) as u32;
            tail.shields = main.shields * 0.5;
            tail.shield_scaling = self.shields;
            self.bands.extend([main, tail]);
            wave = next + 1;
            if rank == 3 {
                // The cap keeps a fifth tier out of the regular bands,
                // but reaching that cap still draws a promotion chance.
                self.random.next_double();
            } else {
                rank += 1;
            }
            if self.random.next_double() < 0.3 {
                family = self.family();
            }
        }
    }
    fn add_bosses(&mut self, pace: f32) {
        let first = (self.next_int(50, 70) as f32 * pace) as i32;
        let interval = (self.next_int(25, 40) as f32 * pace) as i32;
        let rank = if f64::from(self.difficulty) < 0.6 {
            3
        } else {
            4
        };
        let mut last = 0;
        for index in 0..4 {
            if index == 2 {
                last = self.next_int(120, 150);
            }
            let kind = self.family()[rank];
            let start = match index {
                0 => first,
                1 => first + interval * self.next_int(3, 5),
                2 => last,
                _ => last + 15,
            };
            let mut b = group(kind, start);
            b.effect = STATUS_BOSS;
            b.scaling = interval as f32;
            b.spacing = interval as u32;
            b.shield_scaling = self.shields;
            if index < 2 {
                b.max = 16;
            } else {
                b.spacing /= 2;
                b.shields = 500.;
                b.shield_scaling *= 4.;
            }
            self.bands.push(b);
        }
    }

    fn build(mut self, attack: bool) -> Vec<MapSpawnGroup> {
        let pace = 1. - 0.5 * self.difficulty;
        self.add_line(0);
        let mut cursor = self.next_int(5, 10);
        while cursor <= 150 {
            self.add_line(cursor);
            cursor += (self.next_int(15, 30) as f32 * pace) as i32;
        }
        self.add_bosses(pace);
        if attack && self.difficulty >= 0.5 {
            let extras = self.next_int(1, 3 + (self.difficulty * 2.) as i32);
            for _ in 0..extras {
                let mut healer = group(22, self.next_int(3, 20));
                healer.end = healer.begin;
                healer.max = 16;
                self.bands.push(healer);
            }
        }
        let offset = ((14. * self.difficulty - 5.) as i32).max(0);
        for group in &mut self.bands {
            group.begin -= offset;
            group.end -= offset;
        }
        self.bands
    }
}

pub(crate) fn sector_groups(
    sector: u16,
    difficulty: f32,
    attack: bool,
    air: bool,
    naval: bool,
) -> Vec<MapSpawnGroup> {
    let mut random = ArcRand::new(sector.into());
    let mut families = Vec::new();
    if !air {
        if naval {
            families.extend([[25, 26, 27, 28, 29], [30, 31, 32, 33, 34]]);
        } else {
            families.extend([[0, 1, 2, 3, 4], [5, 6, 7, 8, 9], [10, 11, 12, 13, 14]]);
        }
    }
    families.push([
        15,
        16,
        17,
        if random.next_double() < 0.5 { 23 } else { 18 },
        if random.next_double() < 0.1 { 23 } else { 19 },
    ]);
    Progression {
        random,
        families,
        difficulty,
        shields: 20. + 30. * difficulty,
        bands: Vec::new(),
    }
    .build(attack)
}

pub(crate) fn sector_spawns(
    sector: u16,
    difficulty: f32,
    attack: bool,
    air: bool,
    naval: bool,
) -> serde_json::Value {
    serde_json::Value::Array(
        sector_groups(sector, difficulty, attack, air, naval)
            .iter()
            .map(MapSpawnGroup::json)
            .collect(),
    )
}

#[cfg(test)]
#[test]
fn sector_wave_bands_keep_negative_starts_bosses_and_air_only_draws() {
    use super::{map_spawn_group_amount, parse_wave_rules_report};
    use std::io::{BufWriter, Write};
    let air = sector_groups(1, 1., true, true, true);
    assert!(air.iter().all(|b| matches!(b.unit_type, 15..=19 | 22 | 23)));
    assert_eq!(air.iter().filter(|b| b.effect == STATUS_BOSS).count(), 4);
    assert!(air.iter().any(|b| b.begin < 0));
    assert!(air.iter().any(|b| b.unit_type == 22 && b.begin == b.end));
    let Some(path) = std::env::var_os("OXIDE_SECTOR_WAVES") else {
        return;
    };
    let mut file = BufWriter::new(
        std::fs::File::create(std::path::Path::new(&path).join("bands.bin")).unwrap(),
    );
    for id in 0..272 {
        let Some(area) = crate::engine::serpulo::region(id) else {
            continue;
        };
        for flags in 0u8..=5 {
            let attack = flags & 2 != 0 || flags & 4 != 0;
            let air = flags & 4 != 0;
            let naval = flags & 1 != 0;
            let groups = sector_spawns(id, area.threat, attack, air, naval);
            let json = serde_json::json!({"spawns":groups}).to_string();
            let (rules, warnings) = parse_wave_rules_report(&json);
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_eq!(
                rules.spawn_groups,
                sector_groups(id, area.threat, attack, air, naval)
            );
            file.write_all(&(json.len() as u32).to_be_bytes()).unwrap();
            file.write_all(json.as_bytes()).unwrap();
            for wave in [0, 1, 2, 6, 9, 18, 30, 60, 99, 127, 150, 151, 178, 240, 499] {
                let mut count = 0;
                let mut shields = 0.;
                for group in &rules.spawn_groups {
                    let amount = map_spawn_group_amount(wave, group);
                    count += amount;
                    shields += amount as f32
                        * (group.shields
                            + group.shield_scaling * (wave as i32 - group.begin) as f32)
                            .max(0.);
                }
                file.write_all(&count.to_be_bytes()).unwrap();
                file.write_all(&shields.to_be_bytes()).unwrap();
            }
        }
    }
    file.flush().unwrap();
}
