pub mod block_names;
pub mod bullet_catalog;
pub mod content;
pub mod status;
pub mod unit_types;

/// Arc Position.within compares squared distances and excludes the boundary.
pub(crate) fn within(x: f32, y: f32, tx: f32, ty: f32, range: f32) -> bool {
    let dx = x - tx;
    let dy = y - ty;
    dx * dx + dy * dy < range * range
}
