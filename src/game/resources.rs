//! Item and liquid registry shared by processors, objectives and campaign
//! progress. The technology trees cover only a subset of these resources.

const ITEMS: [&str; 22] = [
    "copper",
    "lead",
    "metaglass",
    "graphite",
    "sand",
    "coal",
    "titanium",
    "thorium",
    "scrap",
    "silicon",
    "plastanium",
    "phase-fabric",
    "surge-alloy",
    "spore-pod",
    "blast-compound",
    "pyratite",
    "beryllium",
    "tungsten",
    "oxide",
    "carbide",
    "fissile-matter",
    "dormant-cyst",
];
const LIQUIDS: [&str; 11] = [
    "water",
    "slag",
    "oil",
    "cryofluid",
    "neoplasm",
    "arkycite",
    "gallium",
    "ozone",
    "hydrogen",
    "nitrogen",
    "cyanogen",
];

pub fn item_name_from_id(id: i16) -> Option<&'static str> {
    ITEMS.get(usize::try_from(id).ok()?).copied()
}

pub fn liquid_name_from_id(id: i16) -> Option<&'static str> {
    LIQUIDS.get(usize::try_from(id).ok()?).copied()
}

pub fn try_item_id_from_name(name: &str) -> Option<i16> {
    ITEMS.iter().position(|&n| n == name).map(|i| i as i16)
}

/// Preserve the processor API's fallback to copper for unknown names.
pub fn item_id_from_name(name: &str) -> i16 {
    try_item_id_from_name(name).unwrap_or(0)
}

pub fn liquid_id_from_name(name: &str) -> Option<i16> {
    LIQUIDS.iter().position(|&n| n == name).map(|i| i as i16)
}

#[test]
fn item_and_liquid_ids_round_trip_including_resources_without_research_nodes() {
    use crate::game::campaign::{initially_unlocked, tree};
    for (kind, names) in [(0, ITEMS.as_slice()), (4, LIQUIDS.as_slice())] {
        for (i, &name) in names.iter().enumerate() {
            let id = i as i16;
            if kind == 0 {
                assert_eq!(item_name_from_id(id), Some(name));
                assert_eq!(try_item_id_from_name(name), Some(id));
            } else {
                assert_eq!(liquid_name_from_id(id), Some(name));
                assert_eq!(liquid_id_from_name(name), Some(id));
            }
            assert!(initially_unlocked(name).is_some());
            if let Some(node) = tree::by_id(kind, id) {
                assert_eq!(node.name, name);
            } else {
                assert!(matches!(
                    name,
                    "gallium" | "fissile-matter" | "dormant-cyst"
                ));
            }
        }
    }
    assert_eq!(item_id_from_name("none"), 0);
    assert_eq!(try_item_id_from_name("none"), None);
    assert_eq!(liquid_id_from_name("none"), None);
    assert_eq!(item_name_from_id(-1), None);
    assert_eq!(liquid_name_from_id(11), None);
}
