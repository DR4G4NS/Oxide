//! Input stacks, rates per effective tick and directional liquid outputs.
//! Both target builds export the same initialized consumer definitions.
use std::sync::LazyLock;

#[derive(Debug)]
pub struct Recipe {
    pub items: Vec<(i16, i32)>,
    pub liquids: Vec<(i16, f32)>,
    pub optional: Vec<(i16, f32)>,
    pub products: Vec<(i16, i32)>,
    pub fluids: Vec<(i16, f32, i8)>,
    pub dump_extra: bool,
    pub ignore_full: bool,
    pub warmup: f32,
    pub dump_time: f32,
    pub separation: f32,
    pub heat: f32,
    pub overheat: f32,
    pub maximum: f32,
    pub split: bool,
}

fn stacks<T: std::str::FromStr>(column: &str) -> Vec<(i16, T)>
where
    T::Err: std::fmt::Debug,
{
    column
        .split(',')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let (id, amount) = s.split_once(':').unwrap();
            (id.parse().unwrap(), amount.parse().unwrap())
        })
        .collect()
}

pub fn recipe(block: i16) -> Option<&'static Recipe> {
    static RECIPES: LazyLock<Vec<Option<Recipe>>> = LazyLock::new(|| {
        let mut recipes: Vec<_> = (0..447).map(|_| None).collect();
        for row in include_str!("production_stats.tsv")
            .lines()
            .filter(|s| !s.starts_with('#') && !s.is_empty())
        {
            let [id, _, items, liquids, optional, products, fluids, extra, ignore, warmup,dump_time,separation,heat,overheat,maximum,split]: [&str;16] = row.split('\t').collect::<Vec<_>>().try_into().unwrap();
            let id = id.parse::<usize>().unwrap();
            assert!(recipes[id].is_none());
            recipes[id] = Some(Recipe {
                items: stacks(items),
                liquids: stacks(liquids),
                optional: stacks(optional),
                products: stacks(products),
                fluids: fluids
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(|s| {
                        let mut it = s.split(':');
                        let id = it.next().unwrap().parse().unwrap();
                        let rate = it.next().unwrap().parse().unwrap();
                        let direction = it.next().unwrap().parse().unwrap();
                        assert!(it.next().is_none());
                        (id, rate, direction)
                    })
                    .collect(),
                dump_extra: extra.parse().unwrap(),
                ignore_full: ignore.parse().unwrap(),
                warmup: warmup.parse().unwrap(),
                dump_time: dump_time.parse().unwrap(),
                separation: separation.parse().unwrap(),
                heat: heat.parse().unwrap(),
                overheat: overheat.parse().unwrap(),
                maximum: maximum.parse().unwrap(),
                split: split.parse().unwrap(),
            });
        }
        recipes
    });
    RECIPES.get(block as usize)?.as_ref()
}

#[derive(Clone, Copy, Debug)]
pub struct Fuel {
    pub efficiency: f32,
    pub duration: f32,
    pub warmup: f32,
    pub explode_on_full: bool,
}

/// Item-specific filter, or the generator defaults at item -1.
pub fn fuel(block: i16, item: i16) -> Option<Fuel> {
    static DATA: LazyLock<std::collections::BTreeMap<(i16, i16), Fuel>> = LazyLock::new(|| {
        include_str!("fuel.tsv")
            .lines()
            .filter(|row| !row.is_empty() && !row.starts_with('#'))
            .map(|row| {
                let [b, i, eff, duration, warm, explosion]: [&str; 6] =
                    row.split('\t').collect::<Vec<_>>().try_into().unwrap();
                (
                    (b.parse().unwrap(), i.parse().unwrap()),
                    Fuel {
                        efficiency: eff.parse().unwrap(),
                        duration: duration.parse().unwrap(),
                        warmup: warm.parse().unwrap(),
                        explode_on_full: explosion.parse().unwrap(),
                    },
                )
            })
            .collect()
    });
    DATA.get(&(block, item)).copied()
}
