//! Traversal order of a team's spatial index. Capped abilities take a
//! bounded sample before ranking it, so a global sort changes the result.
use crate::network::world::DynamicWorld;

#[derive(Clone, Copy)]
pub(crate) struct Entry<T> {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub value: T,
}

#[derive(Clone, Copy)]
struct Region {
    left: f32,
    bottom: f32,
    width: f32,
    height: f32,
}

impl Region {
    fn quadrant<T>(&self, t: &Entry<T>) -> Option<usize> {
        let side = |coord: f32, mid: f32| {
            let low = coord - t.size * 0.5;
            if low > mid {
                Some(1)
            } else if low + t.size < mid {
                Some(0)
            } else {
                None
            }
        };
        let column = side(t.x, self.left + self.width * 0.5)?;
        let row = side(t.y, self.bottom + self.height * 0.5)?;
        Some((1 - row) * 2 + column)
    }

    fn child(self, i: usize) -> Self {
        let width = self.width * 0.5;
        let height = self.height * 0.5;
        Self {
            width,
            height,
            left: self.left + if i % 2 == 1 { width } else { 0. },
            bottom: self.bottom + if i < 2 { height } else { 0. },
        }
    }
}

/// Recover the output of an incrementally populated tree in a single
/// partition pass per level. The first five occupants of a split node
/// are redistributed by swap removal. Later arrivals retain input order.
fn visit<T: Copy>(region: Region, mut occupants: Vec<Entry<T>>, result: &mut Vec<Entry<T>>) {
    const CAPACITY: usize = 5;
    if occupants.len() > CAPACITY && region.width > 10. && region.height > 10. {
        let mut branches: [Vec<Entry<T>>; 4] = Default::default();
        let tail = occupants.split_off(CAPACITY);
        let mut i = 0;
        while i < occupants.len() {
            if let Some(j) = region.quadrant(&occupants[i]) {
                branches[j].push(occupants.swap_remove(i));
            } else {
                i += 1;
            }
        }
        for entry in tail {
            if let Some(j) = region.quadrant(&entry) {
                branches[j].push(entry);
            } else {
                occupants.push(entry);
            }
        }
        for (i, branch) in branches.into_iter().enumerate() {
            if !branch.is_empty() {
                visit(region.child(i), branch, result);
            }
        }
    }
    result.append(&mut occupants);
}

pub(crate) fn order<T: Copy>(world: &DynamicWorld, mut units: Vec<Entry<T>>) -> Vec<Entry<T>> {
    const MARGIN: f32 = 250.;
    let bounds = Region {
        left: -MARGIN,
        bottom: -MARGIN,
        width: world.width as f32 * 8. + MARGIN * 2.,
        height: world.height as f32 * 8. + MARGIN * 2.,
    };
    units.retain(|u| {
        let x = u.x - u.size * 0.5;
        let y = u.y - u.size * 0.5;
        x < bounds.left + bounds.width
            && x + u.size > bounds.left
            && y < bounds.bottom + bounds.height
            && y + u.size > bounds.bottom
    });
    let mut result = Vec::with_capacity(units.len());
    visit(bounds, units, &mut result);
    result
}
