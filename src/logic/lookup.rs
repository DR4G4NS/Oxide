//! The stable indices exposed by MLog predate several additions to the
//! content registry. Neither unit IDs nor block IDs are valid substitutes.
use super::{LObject, LookupKind};
use std::sync::OnceLock;

#[derive(Default)]
struct LogicIds {
    content: Vec<i16>,
    reverse: Vec<i16>,
}

impl LookupKind {
    fn ids(self) -> &'static LogicIds {
        static TABLES: OnceLock<[LogicIds; 5]> = OnceLock::new();
        &TABLES.get_or_init(|| {
            let mut tables: [LogicIds; 5] = Default::default();
            for row in include_str!("../game/logic_ids.tsv").lines().skip(1) {
                let mut fields = row.split('\t');
                let kind = LookupKind::parse(fields.next().unwrap()).unwrap();
                let logic: i16 = fields.next().unwrap().parse().unwrap();
                let content: i16 = fields.next().unwrap().parse().unwrap();
                let table = &mut tables[kind as usize];
                assert_eq!(logic as usize, table.content.len());
                table.content.push(content);
                if content >= 0 {
                    let index = content as usize;
                    if index >= table.reverse.len() {
                        // Java uses a zero-initialized array for content
                        // excluded from the public lookup table.
                        table.reverse.resize(index + 1, 0);
                    }
                    table.reverse[index] = logic;
                }
            }
            tables
        })[self as usize]
    }

    pub(super) fn count(self) -> usize {
        if self == Self::Team {
            256
        } else {
            self.ids().content.len()
        }
    }

    pub(super) fn logic_id(self, id: i16) -> i16 {
        if self == Self::Team {
            return id;
        }
        self.ids().reverse.get(id as usize).copied().unwrap_or(0)
    }

    pub(super) fn lookup(self, index: i32) -> LObject {
        if self == Self::Team {
            return u8::try_from(index).map_or(LObject::Null, LObject::Team);
        }
        let Some(&content) = self
            .ids()
            .content
            .get(index as usize)
            .filter(|&&id| id >= 0)
        else {
            return LObject::Null;
        };
        match self {
            Self::Block => LObject::Block(content),
            Self::Unit => LObject::UnitType(content),
            Self::Item => LObject::Item(content),
            Self::Liquid => LObject::Liquid(content),
            Self::Team => unreachable!(),
        }
    }
}
