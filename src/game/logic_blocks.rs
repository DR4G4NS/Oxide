//! Headless logic I/O dimensions and budgets from the initialized server.
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LogicStats {
    pub ipt: i16,
    pub maximum: i16,
    pub scale: usize,
    pub range: f32,
    pub memory: usize,
    pub side: usize,
    pub colors: i32,
    pub bits: usize,
    pub text: usize,
    pub newlines: usize,
    pub frame: usize,
}

impl LogicStats {
    pub fn canvas_bytes(self) -> usize {
        (self.side * self.side * self.bits).div_ceil(8)
    }
}

pub(crate) fn logic_stats(block: i16) -> LogicStats {
    static STATS: OnceLock<Vec<LogicStats>> = OnceLock::new();
    let rows = STATS.get_or_init(|| {
        let mut result = Vec::new();
        for line in include_str!("logic_stats.tsv").lines() {
            let mut fields = line.split('\t');
            let id: usize = fields.next().unwrap().parse().unwrap();
            let name = fields.next().unwrap();
            assert_eq!(
                crate::game::block_names::block_name_from_id(id as i16),
                Some(name)
            );
            let mut row = LogicStats::default();
            match fields.next().unwrap() {
                "processor" => {
                    row.ipt = fields.next().unwrap().parse().unwrap();
                    row.maximum = fields.next().unwrap().parse().unwrap();
                    row.scale = fields.next().unwrap().parse().unwrap();
                    row.range = fields.next().unwrap().parse().unwrap();
                }
                "memory" => row.memory = fields.next().unwrap().parse().unwrap(),
                "canvas" => {
                    row.side = fields.next().unwrap().parse().unwrap();
                    row.colors = fields.next().unwrap().parse().unwrap();
                    row.bits = fields.next().unwrap().parse().unwrap();
                }
                "message" => {
                    row.text = fields.next().unwrap().parse().unwrap();
                    row.newlines = fields.next().unwrap().parse().unwrap();
                }
                "display" => {
                    row.side = fields.next().unwrap().parse().unwrap();
                    row.frame = fields.next().unwrap().parse().unwrap();
                }
                "switch" => (),
                _ => unreachable!("unexpected logic block"),
            }
            assert!(fields.next().is_none());
            if result.len() <= id {
                result.resize(id + 1, LogicStats::default());
            }
            result[id] = row;
        }
        result
    });
    rows.get(block as usize).copied().unwrap_or_default()
}
