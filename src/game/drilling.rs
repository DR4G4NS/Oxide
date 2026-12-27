//! Initialized drill delays, beam geometry and wall crusher boosters.
//! Each per-item entry is the resulting delay with hardness and overrides.
use std::sync::LazyLock;

#[derive(Debug)]
pub struct Drill {
    pub beam_tier: u8,
    pub range: u8,
    pub base: f32,
    pub boost: f32,
    pub output: i16,
    pub booster: i16,
    pub item_speed: f32,
    pub item_time: f32,
    delays: Vec<f32>,
}
impl Drill {
    pub fn delay(&self, ore: i16) -> f32 {
        self.delays.get(ore as usize).copied().unwrap_or(self.base)
    }
}

pub fn drill(id: i16) -> Option<&'static Drill> {
    static TABLE: LazyLock<Vec<Option<Drill>>> = LazyLock::new(|| {
        let mut result: Vec<_> = (0..447).map(|_| None).collect();
        for row in include_str!("drilling.tsv")
            .lines()
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
        {
            let mut fields = row.split('\t');
            let mut next = || fields.next().expect("missing drill coefficient");
            let id: usize = next().parse().unwrap();
            let _ = next();
            let d = Drill {
                beam_tier: next().parse().unwrap(),
                range: next().parse().unwrap(),
                base: next().parse().unwrap(),
                boost: next().parse().unwrap(),
                output: next().parse().unwrap(),
                booster: next().parse().unwrap(),
                item_speed: next().parse().unwrap(),
                item_time: next().parse().unwrap(),
                delays: match next() {
                    "-" => vec![],
                    list => list.split(',').map(|s| s.parse().unwrap()).collect(),
                },
            };
            assert!(fields.next().is_none() && d.base > 0. && d.delays.iter().all(|v| *v > 0.));
            assert!(result[id].replace(d).is_none());
        }
        result
    });
    TABLE.get(id as usize)?.as_ref()
}
