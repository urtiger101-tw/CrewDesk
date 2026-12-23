use super::{Dir, Node, Rect};
use proptest::prelude::*;

#[derive(Clone, Debug)]
enum Edit {
    Split(usize, Dir, u16),
    Remove(usize),
    Swap(usize, usize),
    Resize(usize, Dir, i16),
    Boundary(usize, usize, Dir, Option<i16>),
}

fn edits() -> impl Strategy<Value = Edit> {
    let leaf = || 0usize..64;
    let axis = || prop::sample::select(vec![Dir::H, Dir::V]);
    prop_oneof![
        (leaf(), axis(), 5u16..=95).prop_map(|(i, dir, ratio)| Edit::Split(i, dir, ratio)),
        leaf().prop_map(Edit::Remove),
        (leaf(), leaf()).prop_map(|(a, b)| Edit::Swap(a, b)),
        (leaf(), axis(), -200i16..=200).prop_map(|(i, dir, delta)| Edit::Resize(i, dir, delta)),
        (leaf(), leaf(), axis(), prop::option::of(-100i16..=200))
            .prop_map(|(a, b, dir, position)| Edit::Boundary(a, b, dir, position)),
    ]
}

// Independent geometric oracle: compare the cells occupied by two half-open rectangles.
fn overlaps(a: Rect, b: Rect) -> bool {
    a.x.max(b.x) < (a.x + a.w).min(b.x + b.w) && a.y.max(b.y) < (a.y + a.h).min(b.y + b.h)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..crate::property_tests::config() })]

    #[test]
    fn prop_invariant_layout_edits_preserve_leaf_order_and_rectangles(
        steps in prop::collection::vec((edits(), 0u16..=48, 0u16..=48), 1..=40),
    ) {
        let mut tree = Node::Leaf(1);
        let mut model = vec![1];
        for (step, (edit, width, height)) in steps.into_iter().enumerate() {
            let area = Rect { x: 7, y: 11, w: width, h: height };
            let len = model.len();
            match edit {
                Edit::Split(i, dir, ratio) => {
                    let i = i % len;
                    let fresh = step + 2;
                    prop_assert!(tree.split_with(model[i], fresh, dir, f32::from(ratio) / 100.0));
                    model.insert(i + 1, fresh);
                }
                Edit::Remove(i) => {
                    let i = i % len;
                    prop_assert_eq!(tree.remove(model[i]), len > 1);
                    if len > 1 {
                        model.remove(i);
                    }
                }
                Edit::Swap(a, b) => {
                    let (a, b) = (a % len, b % len);
                    tree = tree.swapped(model[a], model[b]);
                    model.swap(a, b);
                }
                Edit::Resize(i, dir, delta) => {
                    tree.resize(model[i % len], dir, f32::from(delta) / 100.0);
                }
                Edit::Boundary(a, b, dir, position) => {
                    let before = tree.clone();
                    if !tree.set_boundary(
                        model[a % len], model[b % len], dir, position.map(f32::from), area,
                    ) {
                        prop_assert_eq!(&tree, &before);
                    }
                }
            }

            let mut leaves = Vec::new();
            tree.leaves(&mut leaves);
            prop_assert_eq!(&leaves, &model);
            let mut placed = Vec::new();
            tree.layout(area, &mut placed);
            prop_assert_eq!(placed.iter().map(|(id, _)| *id).collect::<Vec<_>>(), &model[..]);
            for (i, (_, rect)) in placed.iter().enumerate() {
                prop_assert!(rect.x >= area.x && rect.x + rect.w <= area.x + area.w);
                prop_assert!(rect.y >= area.y && rect.y + rect.h <= area.y + area.h);
                prop_assert!(placed[..i].iter().all(|(_, other)| !overlaps(*rect, *other)));
            }
        }
    }
}
