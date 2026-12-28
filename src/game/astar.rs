//! Shared grid search for map generation and sector simulation.
/// Arc's priority queue leaves equal parents in place and chooses the
/// left child on ties. An insertion counter or grid index would change
/// the route through an otherwise open room.
#[derive(Default)]
struct Frontier(Vec<(usize, f32)>);

impl Frontier {
    fn offer(&mut self, index: usize, score: f32) {
        let a = &mut self.0;
        let mut i = a.len();
        a.push((index, score));
        while i != 0 {
            let parent = (i - 1) / 2;
            if a[parent].1 <= score {
                break;
            }
            a.swap(i, parent);
            i = parent;
        }
    }

    fn next_cell(&mut self) -> Option<usize> {
        let a = &mut self.0;
        let result = a.first()?.0;
        a.swap_remove(0);
        let mut i = 0;
        while i < a.len() / 2 {
            let left = i * 2 + 1;
            let right = left + 1;
            let child = if right < a.len() && a[right].1 < a[left].1 {
                right
            } else {
                left
            };
            if a[i].1 <= a[child].1 {
                break;
            }
            a.swap(i, child);
            i = child;
        }
        Some(result)
    }
}

pub(crate) fn neighbors(width: usize, height: usize, cell: usize) -> impl Iterator<Item = usize> {
    let x = cell % width;
    let y = cell / width;
    [
        (x + 1 < width).then_some(cell + 1),
        (y + 1 < height).then_some(cell + width),
        (x > 0).then(|| cell - 1),
        (y > 0).then(|| cell - width),
    ]
    .into_iter()
    .flatten()
}

pub(crate) fn route(
    width: usize,
    height: usize,
    start: usize,
    end: usize,
    step_cost: impl Fn(usize) -> Option<f32>,
) -> Vec<usize> {
    let mut parent = vec![usize::MAX; width * height];
    let mut cost = vec![0.; width * height];
    let mut frontier = Frontier::default();
    parent[start] = start;
    frontier.offer(start, 0.);
    while let Some(i) = frontier.next_cell() {
        if i == end {
            let mut route = Vec::new();
            let mut node = end;
            while node != start {
                route.push(node);
                node = parent[node];
            }
            route.reverse();
            return route;
        }
        for adj in neighbors(width, height, i) {
            if parent[adj] != usize::MAX {
                continue;
            }
            let Some(step) = step_cost(adj) else { continue };
            parent[adj] = i;
            cost[adj] = cost[i] + step;
            let direct = (adj % width).abs_diff(end % width) + (adj / width).abs_diff(end / width);
            frontier.offer(adj, cost[adj] + direct as f32);
        }
    }
    Vec::new()
}
