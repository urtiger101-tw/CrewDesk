//! Binary split layout tree for panes.
#[cfg(test)]
mod invariants_tests;
mod presets;
pub use presets::Preset;

/// Maximum persisted tree depth, including the root leaf.
pub const MAX_DEPTH: usize = 64;
/// Deepest tree a split may create. Each level nests two JSON containers and the decoder stops
/// at 128, so a saved tree reopens only up to about 60 levels, less than `MAX_DEPTH`.
pub const MAX_SPLIT_DEPTH: usize = 48;

pub use crewdesk_proto::layout::Dir;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

impl Rect {
    pub fn contains(&self, x: u16, y: u16) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Leaf(usize),
    Split {
        dir: Dir,
        ratio: f32,
        a: Box<Node>,
        b: Box<Node>,
    },
}

impl Node {
    /// Cells required by leaves when separators are omitted on constrained axes.
    fn minimum_size(&self) -> (u16, u16) {
        match self {
            Self::Leaf(_) => (1, 1),
            Self::Split { dir, a, b, .. } => {
                let (aw, ah) = a.minimum_size();
                let (bw, bh) = b.minimum_size();
                match dir {
                    Dir::H => (aw.saturating_add(bw), ah.max(bh)),
                    Dir::V => (aw.max(bw), ah.saturating_add(bh)),
                }
            }
        }
    }

    /// Exchange occupants of two existing slots without altering split geometry.
    pub fn swapped(&self, first: usize, second: usize) -> Self {
        match self {
            Self::Leaf(id) => Self::Leaf(if *id == first {
                second
            } else if *id == second {
                first
            } else {
                *id
            }),
            Self::Split { dir, ratio, a, b } => Self::Split {
                dir: *dir,
                ratio: *ratio,
                a: Box::new(a.swapped(first, second)),
                b: Box::new(b.swapped(first, second)),
            },
        }
    }

    pub fn layout(&self, r: Rect, out: &mut Vec<(usize, Rect)>) {
        match self {
            Node::Leaf(id) => out.push((*id, r)),
            Node::Split { dir, ratio, a, b } => {
                let (ar, br, _, _, _) = split_rects(*dir, *ratio, a, b, r);
                a.layout(ar, out);
                b.layout(br, out);
            }
        }
    }

    /// Levels of the tree; a single leaf is 1.
    pub fn depth(&self) -> usize {
        match self {
            Node::Leaf(_) => 1,
            Node::Split { a, b, .. } => 1 + a.depth().max(b.depth()),
        }
    }

    pub fn contains(&self, id: usize) -> bool {
        match self {
            Node::Leaf(i) => *i == id,
            Node::Split { a, b, .. } => a.contains(id) || b.contains(id),
        }
    }

    pub fn leaves(&self, out: &mut Vec<usize>) {
        match self {
            Node::Leaf(i) => out.push(*i),
            Node::Split { a, b, .. } => {
                a.leaves(out);
                b.leaves(out);
            }
        }
    }

    /// Split `target`; `ratio` is the share of the first (existing) pane.
    pub fn split_with(&mut self, target: usize, new: usize, dir: Dir, ratio: f32) -> bool {
        match self {
            Node::Leaf(i) if *i == target => {
                *self = Node::Split {
                    dir,
                    ratio,
                    a: Box::new(Node::Leaf(target)),
                    b: Box::new(Node::Leaf(new)),
                };
                true
            }
            Node::Leaf(_) => false,
            Node::Split { a, b, .. } => {
                a.split_with(target, new, dir, ratio) || b.split_with(target, new, dir, ratio)
            }
        }
    }

    /// Remove a leaf. Returns true if removed. The root being the leaf itself is not handled here.
    pub fn remove(&mut self, target: usize) -> bool {
        if let Node::Split { a, b, .. } = self {
            if matches!(**a, Node::Leaf(i) if i == target) {
                let rest = std::mem::replace(&mut **b, Node::Leaf(usize::MAX));
                *self = rest;
                return true;
            }
            if matches!(**b, Node::Leaf(i) if i == target) {
                let rest = std::mem::replace(&mut **a, Node::Leaf(usize::MAX));
                *self = rest;
                return true;
            }
            return a.remove(target) || b.remove(target);
        }
        false
    }

    /// Set the common split of ordered leaves, using an absolute cell coordinate.
    /// A pair identifies the actual ancestor split even in nested layouts; resizing
    /// the nearest split of only one leaf would select the wrong boundary there.
    /// `None` restores exactly 50/50. The geometry shares layout's minimum clamp.
    pub fn set_boundary(
        &mut self,
        first: usize,
        second: usize,
        axis: Dir,
        position: Option<f32>,
        area: Rect,
    ) -> bool {
        if first == second || position.is_some_and(|p| !p.is_finite()) {
            return false;
        }
        let Node::Split { dir, ratio, a, b } = self else {
            return false;
        };
        let (ar, br, avail, lower, upper) = split_rects(*dir, *ratio, a, b, area);
        if a.contains(first) && a.contains(second) {
            return a.set_boundary(first, second, axis, position, ar);
        }
        if b.contains(first) && b.contains(second) {
            return b.set_boundary(first, second, axis, position, br);
        }
        if *dir != axis || !a.contains(first) || !b.contains(second) || avail == 0 {
            return false;
        }
        // IDs from opposite subtrees alone are insufficient: an inner leaf may
        // no longer touch this divider after a layout change. Validate the
        // actual ordered edge and overlap before changing its ancestor ratio.
        let mut leaves = Vec::new();
        a.layout(ar, &mut leaves);
        b.layout(br, &mut leaves);
        let first_rect = leaves.iter().find(|(id, _)| *id == first).map(|(_, r)| *r);
        let second_rect = leaves.iter().find(|(id, _)| *id == second).map(|(_, r)| *r);
        if !first_rect
            .zip(second_rect)
            .is_some_and(|(a, b)| adjacent(a, b, axis))
        {
            return false;
        }
        *ratio = match position {
            None => 0.5,
            Some(p) => {
                let origin = if axis == Dir::H { area.x } else { area.y };
                let total = if axis == Dir::H { area.w } else { area.h };
                let gap = total - avail;
                let first = (p - f32::from(origin) - f32::from(gap) / 2.0)
                    .clamp(f32::from(lower), f32::from(upper));
                (first / f32::from(avail)).clamp(0.05, 0.95)
            }
        };
        true
    }

    /// Move the border of the nearest enclosing split along `dir` by `delta` (fraction; + = right/down).
    pub fn resize(&mut self, target: usize, dir: Dir, delta: f32) -> bool {
        if let Node::Split {
            dir: d,
            ratio,
            a,
            b,
        } = self
        {
            let in_a = a.contains(target);
            let in_b = !in_a && b.contains(target);
            if !in_a && !in_b {
                return false;
            }
            let child = if in_a { a } else { b };
            if child.resize(target, dir, delta) {
                return true;
            }
            if *d == dir {
                *ratio = (*ratio + delta).clamp(0.05, 0.95);
                return true;
            }
        }
        false
    }
}

/// Whether ordered, nonempty leaves share an axis boundary, allowing the one-cell separator.
fn adjacent(a: Rect, b: Rect, dir: Dir) -> bool {
    if a.w == 0 || a.h == 0 || b.w == 0 || b.h == 0 {
        return false;
    }
    let (far, near, ap, an, bp, bn) = match dir {
        Dir::H => (
            u32::from(a.x) + u32::from(a.w),
            u32::from(b.x),
            a.y,
            a.h,
            b.y,
            b.h,
        ),
        Dir::V => (
            u32::from(a.y) + u32::from(a.h),
            u32::from(b.y),
            a.x,
            a.w,
            b.x,
            b.w,
        ),
    };
    far <= near
        && near - far <= 1
        && u32::from(ap).max(u32::from(bp))
            < (u32::from(ap) + u32::from(an)).min(u32::from(bp) + u32::from(bn))
}

/// Child rects, available cells and the first child's minimum/maximum extent.
/// Keep the separator/minimum rules in one place for layout and direct resizing.
fn split_rects(dir: Dir, ratio: f32, a: &Node, b: &Node, r: Rect) -> (Rect, Rect, u16, u16, u16) {
    let total = if dir == Dir::H { r.w } else { r.h };
    if total < 2 {
        return (r, Rect { w: 0, h: 0, ..r }, 0, 0, 0);
    }
    let (aw, ah) = a.minimum_size();
    let (bw, bh) = b.minimum_size();
    let (amin, bmin) = if dir == Dir::H { (aw, bw) } else { (ah, bh) };
    // Omit separators before sacrificing minimum leaf cells on constrained axes.
    let gap = u16::from(total > amin.saturating_add(bmin));
    let avail = total - gap;
    let lower = amin.min(avail - 1).max(1);
    let upper = avail.saturating_sub(bmin).max(lower).min(avail - 1);
    let first = ((f32::from(avail) * ratio).round() as u16).clamp(lower, upper);
    let second = avail - first;
    let (ar, br) = if dir == Dir::H {
        (
            Rect { w: first, ..r },
            Rect {
                x: r.x + first + gap,
                w: second,
                ..r
            },
        )
    } else {
        (
            Rect { h: first, ..r },
            Rect {
                y: r.y + first + gap,
                h: second,
                ..r
            },
        )
    };
    (ar, br, avail, lower, upper)
}

/// Find the neighbouring pane in a direction using geometry.
pub fn neighbor(rects: &[(usize, Rect)], from: usize, mv: Move) -> Option<usize> {
    let cur = rects.iter().find(|(i, _)| *i == from)?.1;
    let overlap = |a0: u16, a1: u16, b0: u16, b1: u16| a1.min(b1) as i32 - a0.max(b0) as i32;
    rects
        .iter()
        .filter(|(i, r)| *i != from && r.w > 0 && r.h > 0)
        .filter_map(|(i, r)| {
            let (dist, ov) = match mv {
                Move::Left if r.x + r.w <= cur.x => (
                    cur.x - (r.x + r.w),
                    overlap(r.y, r.y + r.h, cur.y, cur.y + cur.h),
                ),
                Move::Right if r.x >= cur.x + cur.w => (
                    r.x - (cur.x + cur.w),
                    overlap(r.y, r.y + r.h, cur.y, cur.y + cur.h),
                ),
                Move::Up if r.y + r.h <= cur.y => (
                    cur.y - (r.y + r.h),
                    overlap(r.x, r.x + r.w, cur.x, cur.x + cur.w),
                ),
                Move::Down if r.y >= cur.y + cur.h => (
                    r.y - (cur.y + cur.h),
                    overlap(r.x, r.x + r.w, cur.x, cur.x + cur.w),
                ),
                _ => return None,
            };
            Some((*i, dist as i32, ov))
        })
        .min_by_key(|(_, d, ov)| (*d, if *ov > 0 { 0 } else { 1 }, -ov))
        .map(|(i, _, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;
    const R: Rect = Rect {
        x: 0,
        y: 0,
        w: 81,
        h: 24,
    };

    #[test]
    fn split_and_layout() {
        let mut n = Node::Leaf(1);
        assert!(n.split_with(1, 2, Dir::H, 0.5));
        let mut out = vec![];
        n.layout(R, &mut out);
        assert_eq!(
            out[0],
            (
                1,
                Rect {
                    x: 0,
                    y: 0,
                    w: 40,
                    h: 24
                }
            )
        );
        assert_eq!(
            out[1],
            (
                2,
                Rect {
                    x: 41,
                    y: 0,
                    w: 40,
                    h: 24
                }
            )
        );
        assert!(n.split_with(2, 3, Dir::V, 0.5));
        let mut out = vec![];
        n.layout(R, &mut out);
        assert_eq!(out.len(), 3);
        assert_eq!(out[2].1.y, 13);
        assert_eq!(neighbor(&out, 1, Move::Right), Some(2));
        assert_eq!(neighbor(&out, 2, Move::Down), Some(3));
        assert_eq!(neighbor(&out, 3, Move::Left), Some(1));
        assert_eq!(neighbor(&out, 1, Move::Left), None);
    }

    #[test]
    fn pane_boundary_targets_nested_split_and_resets_only_that_split() {
        let mut n = Node::Leaf(1);
        n.split_with(1, 2, Dir::H, 0.5);
        n.split_with(2, 3, Dir::V, 0.5);
        assert!(n.set_boundary(2, 3, Dir::V, Some(8.5), R));
        let mut out = vec![];
        n.layout(R, &mut out);
        assert_eq!(out[0].1.w, 40);
        assert_eq!(out[1].1.h, 8);
        assert!(n.set_boundary(1, 3, Dir::H, Some(56.5), R));
        out.clear();
        n.layout(R, &mut out);
        assert_eq!(out[0].1.w, 56);
        assert_eq!(out[1].1.h, 8);
        assert!(n.set_boundary(2, 3, Dir::V, None, R));
        let Node::Split { ratio, b, .. } = &n else {
            panic!("root split")
        };
        assert_eq!(*ratio, 0.7);
        assert!(matches!(b.as_ref(), Node::Split { ratio, .. } if *ratio == 0.5));
    }

    #[test]
    fn pane_boundary_rejects_stale_reversed_wrong_axis_and_nonfinite_without_mutation() {
        let mut n = Node::Leaf(1);
        n.split_with(1, 2, Dir::H, 0.5);
        let before = n.clone();
        for (a, b, dir, p) in [
            (1, 99, Dir::H, Some(10.0)),
            (2, 1, Dir::H, None),
            (1, 1, Dir::H, None),
            (1, 2, Dir::V, Some(10.0)),
            (1, 2, Dir::H, Some(f32::NAN)),
            (1, 2, Dir::H, Some(f32::INFINITY)),
            (1, 2, Dir::H, Some(f32::NEG_INFINITY)),
        ] {
            assert!(!n.set_boundary(a, b, dir, p, R));
            assert_eq!(n, before);
        }
    }

    #[test]
    fn pane_boundary_rejects_nonadjacent_leaves_after_layout_changes() {
        let mut n = Node::Leaf(1);
        n.split_with(1, 2, Dir::H, 0.5);
        n.split_with(1, 3, Dir::H, 0.5);
        let before = n.clone();
        // Pane 3, not pane 1, is now at the right edge of the first subtree.
        assert!(!n.set_boundary(1, 2, Dir::H, Some(56.5), R));
        assert_eq!(n, before);
        assert!(n.set_boundary(3, 2, Dir::H, Some(56.5), R));
    }

    #[test]
    fn pane_boundary_clamps_monotonically_and_keeps_minimum_nested_leaf_cells() {
        let mut n = Node::Leaf(1);
        n.split_with(1, 2, Dir::H, 0.5);
        n.split_with(1, 3, Dir::H, 0.5);
        let tiny = Rect { w: 3, h: 2, ..R };
        for p in [-100.0, 0.0, 1.0, 2.0, 3.0, 100.0] {
            assert!(n.set_boundary(3, 2, Dir::H, Some(p), tiny));
            let mut out = vec![];
            n.layout(tiny, &mut out);
            assert_eq!(
                out.iter().map(|(_, r)| r.w).collect::<Vec<_>>(),
                vec![1, 1, 1]
            );
        }
        let mut previous = 0;
        for cell in 0..=81 {
            assert!(n.set_boundary(3, 2, Dir::H, Some(cell as f32), R));
            let mut out = vec![];
            n.layout(R, &mut out);
            let edge = out[2].1.x;
            assert!(edge >= previous);
            assert!(out.iter().all(|(_, r)| r.w > 0 && r.h > 0));
            previous = edge;
        }
    }

    #[test]
    fn remove_and_resize() {
        let mut n = Node::Leaf(1);
        n.split_with(1, 2, Dir::H, 0.5);
        n.split_with(2, 3, Dir::V, 0.5);
        assert!(n.resize(1, Dir::H, 0.1));
        let mut out = vec![];
        n.layout(R, &mut out);
        assert_eq!(out[0].1.w, 48);
        assert!(n.remove(2));
        let mut l = vec![];
        n.leaves(&mut l);
        assert_eq!(l, vec![1, 3]);
        assert!(n.remove(3));
        assert!(matches!(n, Node::Leaf(1)));
    }
}
