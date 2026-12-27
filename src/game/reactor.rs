//! Thermal coefficients and consequences of reactor destruction. The two
//! supported builds export identical initialized values per block.
use std::sync::LazyLock;

#[derive(Debug)]
pub struct Reactor {
    pub duration: f32,
    pub warmup: f32,
    pub cooling: f32,
    pub heating: f32,
    pub heat_output: f32,
    pub heat_speed: f32,
    pub heat_cost: f32,
    pub ambient_time: f32,
    pub heat_required: f32,
    pub instability: f32,
    pub min_warmup: f32,
    pub radius: i32,
    pub damage: f32,
    pub ignition: f32,
    pub ignition_scale: bool,
    pub propagation: f32,
    pub break_props: bool,
    pub balls: i32,
    pub puddle: i16,
    pub puddles: i32,
    pub puddle_range: f32,
    pub puddle_amount: f32,
}

pub fn reactor(block: i16) -> Option<&'static Reactor> {
    static DATA: LazyLock<Vec<Option<Reactor>>> = LazyLock::new(|| {
        let mut rows: Vec<_> = (0..447).map(|_| None).collect();
        for row in include_str!("reactor.tsv")
            .lines()
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
        {
            let mut fields = row.split('\t');
            let mut next = || fields.next().expect("incomplete reactor row");
            let id: usize = next().parse().unwrap();
            let _name = next();
            rows[id] = Some(Reactor {
                duration: next().parse().unwrap(),
                warmup: next().parse().unwrap(),
                cooling: next().parse().unwrap(),
                heating: next().parse().unwrap(),
                heat_output: next().parse().unwrap(),
                heat_speed: next().parse().unwrap(),
                heat_cost: next().parse().unwrap(),
                ambient_time: next().parse().unwrap(),
                heat_required: next().parse().unwrap(),
                instability: next().parse().unwrap(),
                min_warmup: next().parse().unwrap(),
                radius: next().parse().unwrap(),
                damage: next().parse().unwrap(),
                ignition: next().parse().unwrap(),
                ignition_scale: next().parse().unwrap(),
                propagation: next().parse().unwrap(),
                break_props: next().parse().unwrap(),
                balls: next().parse().unwrap(),
                puddle: next().parse().unwrap(),
                puddles: next().parse().unwrap(),
                puddle_range: next().parse().unwrap(),
                puddle_amount: next().parse().unwrap(),
            });
            assert!(fields.next().is_none());
        }
        rows
    });
    DATA.get(block as usize)?.as_ref()
}
