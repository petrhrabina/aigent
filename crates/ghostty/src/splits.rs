//! How the terminals of a tab share its place: a tree, whose every branch halves the place of the one
//! above it. Places are parts of the whole, from zero to one.

use crate::keybinds::{Direction, Go};

/// A split is not smaller than this part of the one above it.
const SMALLEST: f32 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    /// Next to each other.
    Horizontal,
    /// One above the other.
    Vertical,
}

impl Axis {
    fn of(direction: Direction) -> Self {
        match direction {
            Direction::Left | Direction::Right => Self::Horizontal,
            Direction::Up | Direction::Down => Self::Vertical,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Place {
    const WHOLE: Self = Self {
        x: 0.,
        y: 0.,
        width: 1.,
        height: 1.,
    };

    fn halves(self, axis: Axis, ratio: f32) -> (Self, Self) {
        match axis {
            Axis::Horizontal => {
                let width = self.width * ratio;
                (
                    Self { width, ..self },
                    Self {
                        x: self.x + width,
                        width: self.width - width,
                        ..self
                    },
                )
            }
            Axis::Vertical => {
                let height = self.height * ratio;
                (
                    Self { height, ..self },
                    Self {
                        y: self.y + height,
                        height: self.height - height,
                        ..self
                    },
                )
            }
        }
    }

    fn length(self, axis: Axis) -> f32 {
        match axis {
            Axis::Horizontal => self.width,
            Axis::Vertical => self.height,
        }
    }
}

/// The line between two halves.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Divider {
    /// Which branch it is of.
    pub branch: Branch,
    pub axis: Axis,
    /// Of both halves together.
    pub place: Place,
    pub ratio: f32,
}

/// The way to a branch from the root, true is the second half.
pub(crate) type Branch = Vec<bool>;

#[derive(Clone, Debug, PartialEq)]
enum Node<T> {
    Leaf(T),
    Split {
        axis: Axis,
        /// The part of the first half.
        ratio: f32,
        halves: Box<(Node<T>, Node<T>)>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Splits<T> {
    /// It is empty only while a branch is being changed.
    root: Option<Node<T>>,
}

impl<T: Copy + PartialEq> Splits<T> {
    pub fn new(first: T) -> Self {
        Self {
            root: Some(Node::Leaf(first)),
        }
    }

    #[cfg(test)]
    fn leaves(&self) -> Vec<T> {
        let (leaves, _) = self.places();
        leaves.into_iter().map(|(leaf, _)| leaf).collect()
    }

    /// Where the leaves are and the lines between them.
    pub fn places(&self) -> (Vec<(T, Place)>, Vec<Divider>) {
        let mut leaves = Vec::new();
        let mut dividers = Vec::new();
        if let Some(root) = &self.root {
            root.places(Place::WHOLE, &mut Vec::new(), &mut leaves, &mut dividers);
        }
        (leaves, dividers)
    }

    /// Halves the place of a leaf, the new one is in that direction from it.
    pub fn split(&mut self, leaf: T, direction: Direction, new: T) {
        self.root = self.root.take().map(|it| it.split(leaf, direction, new));
    }

    /// Its place goes to the other half. Returns whether there is any other one.
    pub fn remove(&mut self, leaf: T) -> bool {
        self.root = self.root.take().and_then(|it| it.without(leaf));
        self.root.is_some()
    }

    pub(crate) fn equalize(&mut self) {
        if let Some(root) = &mut self.root {
            root.equalize();
        }
    }

    pub(crate) fn set_ratio(&mut self, branch: &[bool], ratio: f32) {
        let mut node = self.root.as_mut();
        for is_second in branch {
            node = match node {
                Some(Node::Split { halves, .. }) => Some(if *is_second {
                    &mut halves.1
                } else {
                    &mut halves.0
                }),
                _ => None,
            };
        }
        if let Some(Node::Split { ratio: old, .. }) = node {
            *old = ratio.clamp(SMALLEST, 1. - SMALLEST);
        }
    }

    /// Moves the nearest line around the leaf that lies across the direction, by a part of the whole.
    pub fn resize(&mut self, leaf: T, direction: Direction, by: f32) {
        let axis = Axis::of(direction);
        let (_, dividers) = self.places();
        let Some(way) = self.root.as_ref().and_then(|it| it.way_to(leaf)) else {
            return;
        };
        let around = dividers
            .into_iter()
            .filter(|it| it.axis == axis && way.starts_with(&it.branch));
        let Some(nearest) = around.max_by_key(|it| it.branch.len()) else {
            return;
        };
        let by = match direction {
            Direction::Left | Direction::Up => -by,
            Direction::Right | Direction::Down => by,
        };
        let ratio = nearest.ratio + by / nearest.place.length(axis);
        self.set_ratio(&nearest.branch, ratio);
    }

    /// Where the user gets from a leaf. In a direction there can be nothing.
    pub fn neighbour(&self, leaf: T, go: Go) -> Option<T> {
        let (leaves, _) = self.places();
        let at = leaves.iter().position(|(it, _)| *it == leaf)?;
        let count = leaves.len();
        let direction = match go {
            Go::Next => return Some(leaves[(at + 1) % count].0),
            Go::Previous => return Some(leaves[(at + count - 1) % count].0),
            Go::To(direction) => direction,
        };
        let from = leaves[at].1;
        let near = |one: f32, other: f32| (one - other).abs() < 0.001;
        let touches = |to: &Place| match direction {
            Direction::Left => near(to.x + to.width, from.x),
            Direction::Right => near(to.x, from.x + from.width),
            Direction::Up => near(to.y + to.height, from.y),
            Direction::Down => near(to.y, from.y + from.height),
        };
        // How much of the side they share.
        let shared = |to: &Place| match Axis::of(direction) {
            Axis::Horizontal => {
                (to.y + to.height).min(from.y + from.height) - to.y.max(from.y)
            }
            Axis::Vertical => {
                (to.x + to.width).min(from.x + from.width) - to.x.max(from.x)
            }
        };
        let beside = leaves
            .iter()
            .filter(|(_, to)| touches(to) && shared(to) > 0.001);
        // Of equal ones it is the first.
        let best = beside
            .rev()
            .max_by(|(_, a), (_, b)| shared(a).total_cmp(&shared(b)));
        best.map(|(leaf, _)| *leaf)
    }
}

impl<T: Copy + PartialEq> Node<T> {
    fn places(
        &self,
        place: Place,
        branch: &mut Branch,
        leaves: &mut Vec<(T, Place)>,
        dividers: &mut Vec<Divider>,
    ) {
        match self {
            Self::Leaf(leaf) => leaves.push((*leaf, place)),
            Self::Split {
                axis,
                ratio,
                halves,
            } => {
                dividers.push(Divider {
                    branch: branch.clone(),
                    axis: *axis,
                    place,
                    ratio: *ratio,
                });
                let (first, second) = place.halves(*axis, *ratio);
                branch.push(false);
                halves.0.places(first, branch, leaves, dividers);
                branch.pop();
                branch.push(true);
                halves.1.places(second, branch, leaves, dividers);
                branch.pop();
            }
        }
    }

    fn way_to(&self, leaf: T) -> Option<Branch> {
        match self {
            Self::Leaf(it) => (*it == leaf).then(Vec::new),
            Self::Split { halves, .. } => {
                let ways = [(false, &halves.0), (true, &halves.1)];
                ways.into_iter().find_map(|(is_second, half)| {
                    let mut way = half.way_to(leaf)?;
                    way.insert(0, is_second);
                    Some(way)
                })
            }
        }
    }

    fn split(self, leaf: T, direction: Direction, new: T) -> Self {
        match self {
            Self::Leaf(it) if it == leaf => {
                let (old, new) = (Self::Leaf(leaf), Self::Leaf(new));
                Self::Split {
                    axis: Axis::of(direction),
                    ratio: 0.5,
                    halves: Box::new(match direction {
                        Direction::Right | Direction::Down => (old, new),
                        Direction::Left | Direction::Up => (new, old),
                    }),
                }
            }
            Self::Leaf(_) => self,
            Self::Split {
                axis,
                ratio,
                halves,
            } => Self::Split {
                axis,
                ratio,
                halves: Box::new((
                    halves.0.split(leaf, direction, new),
                    halves.1.split(leaf, direction, new),
                )),
            },
        }
    }

    fn without(self, leaf: T) -> Option<Self> {
        match self {
            Self::Leaf(it) => (it != leaf).then_some(self),
            Self::Split {
                axis,
                ratio,
                halves,
            } => match (halves.0.without(leaf), halves.1.without(leaf)) {
                (Some(first), Some(second)) => Some(Self::Split {
                    axis,
                    ratio,
                    halves: Box::new((first, second)),
                }),
                (one, other) => one.or(other),
            },
        }
    }

    /// Gives each half as much as it has leaves in a row, so all in a row are of the same size. Returns
    /// how many they are along each axis.
    fn equalize(&mut self) -> (f32, f32) {
        match self {
            Self::Leaf(_) => (1., 1.),
            Self::Split {
                axis,
                ratio,
                halves,
            } => {
                let (first, second) = (halves.0.equalize(), halves.1.equalize());
                match axis {
                    Axis::Horizontal => {
                        *ratio = first.0 / (first.0 + second.0);
                        (first.0 + second.0, first.1.max(second.1))
                    }
                    Axis::Vertical => {
                        *ratio = first.1 / (first.1 + second.1);
                        (first.0.max(second.0), first.1 + second.1)
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 │ 2
    ///   ├──
    ///   │ 3
    fn three() -> Splits<u8> {
        let mut splits = Splits::new(1);
        splits.split(1, Direction::Right, 2);
        splits.split(2, Direction::Down, 3);
        splits
    }

    fn place(splits: &Splits<u8>, leaf: u8) -> [i32; 4] {
        let (leaves, _) = splits.places();
        let (_, it) = leaves.into_iter().find(|(it, _)| *it == leaf).unwrap();
        #[expect(clippy::cast_possible_truncation, reason = "hundredths of one")]
        [it.x, it.y, it.width, it.height].map(|it| (it * 100.).round() as i32)
    }

    #[test]
    fn a_split_halves_the_place_of_one() {
        let splits = three();
        assert_eq!(splits.leaves(), [1, 2, 3]);
        assert_eq!(place(&splits, 1), [0, 0, 50, 100]);
        assert_eq!(place(&splits, 2), [50, 0, 50, 50]);
        assert_eq!(place(&splits, 3), [50, 50, 50, 50]);

        let mut splits = Splits::new(1);
        splits.split(1, Direction::Left, 2);
        assert_eq!(splits.leaves(), [2, 1]);
    }

    #[test]
    fn the_place_of_a_closed_one_goes_to_its_neighbour() {
        let mut splits = three();
        assert!(splits.remove(2));
        assert_eq!(place(&splits, 3), [50, 0, 50, 100]);
        assert!(splits.remove(1));
        assert_eq!(place(&splits, 3), [0, 0, 100, 100]);
        assert!(!splits.remove(3));
    }

    #[test]
    fn a_direction_leads_to_the_one_that_is_there() {
        let splits = three();
        let to = |leaf, direction| splits.neighbour(leaf, Go::To(direction));
        assert_eq!(to(1, Direction::Right), Some(2));
        assert_eq!(to(3, Direction::Left), Some(1));
        assert_eq!(to(2, Direction::Down), Some(3));
        assert_eq!(to(1, Direction::Left), None);
        assert_eq!(to(1, Direction::Down), None);
        assert_eq!(splits.neighbour(3, Go::Next), Some(1));
        assert_eq!(splits.neighbour(1, Go::Previous), Some(3));
    }

    #[test]
    fn the_nearest_line_across_the_direction_is_moved() {
        let mut splits = three();
        splits.resize(3, Direction::Up, 0.1);
        assert_eq!(place(&splits, 3), [50, 40, 50, 60]);
        splits.resize(3, Direction::Left, 0.1);
        assert_eq!(place(&splits, 3), [40, 40, 60, 60]);
        // There is no line across this one.
        splits.resize(1, Direction::Down, 0.1);
        assert_eq!(place(&splits, 1), [0, 0, 40, 100]);
        splits.resize(1, Direction::Left, 5.);
        assert_eq!(place(&splits, 1), [0, 0, 5, 100]);
    }

    #[test]
    fn equal_ones_are_equal_in_a_row_too() {
        let mut splits = Splits::new(1);
        splits.split(1, Direction::Right, 2);
        splits.split(2, Direction::Right, 3);
        assert_eq!(place(&splits, 3), [75, 0, 25, 100]);
        splits.equalize();
        assert_eq!(place(&splits, 1), [0, 0, 33, 100]);
        assert_eq!(place(&splits, 3), [67, 0, 33, 100]);
    }
}
