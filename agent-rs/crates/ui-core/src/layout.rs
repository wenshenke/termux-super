//! Thin, pure-Rust wrapper over the `taffy` flexbox layout engine.
//!
//! [`LayoutTree`] owns the node tree, a small builder-style [`Style`] factory,
//! and computes absolute [`LayoutBox`] rectangles for every node. Text
//! measure nodes carry a closure that returns their measured size when taffy
//! needs it; no text knowledge lives in this module.

use crate::geometry::{Point, Size};
use std::rc::Rc;
use taffy::{
    AlignItems, AvailableSpace, FlexDirection, JustifyContent, LengthPercentage,
    LengthPercentageAuto, NodeId, Position, Style, TaffyTree,
};

/// A per-node measure closure: given the known size taffy already knows, return
/// the node's measured size.
pub type MeasureFn = Rc<dyn Fn(taffy::Size<Option<f32>>) -> taffy::Size<f32>>;

/// Computed absolute rectangle for a laid-out node.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct LayoutBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl LayoutBox {
    pub fn origin(self) -> Point {
        Point::new(self.x, self.y)
    }

    pub fn size(self) -> Size {
        Size::new(self.width, self.height)
    }
}

/// The layout tree.
pub struct LayoutTree {
    tree: TaffyTree<Option<MeasureFn>>,
}

impl Default for LayoutTree {
    fn default() -> Self {
        Self::new()
    }
}

impl LayoutTree {
    /// Create an empty layout tree.
    pub fn new() -> Self {
        LayoutTree {
            tree: TaffyTree::new(),
        }
    }

    /// Add a container node with the given style and children.
    pub fn add_node(&mut self, style: Style, children: &[NodeId]) -> NodeId {
        self.tree
            .new_with_children(style, children)
            .expect("taffy node creation failed")
    }

    /// Add a leaf node. The optional measure closure is used by taffy to size
    /// the node (e.g. a text run).
    pub fn add_leaf(&mut self, style: Style, measure: Option<MeasureFn>) -> NodeId {
        self.tree
            .new_leaf_with_context(style, measure)
            .expect("taffy leaf creation failed")
    }

    /// Replace a node's style.
    pub fn set_style(&mut self, node: NodeId, style: Style) {
        self.tree.set_style(node, style).expect("set_style failed");
    }

    /// Force the subtree to re-measure on the next layout pass.
    pub fn mark_dirty(&mut self, node: NodeId) {
        self.tree.mark_dirty(node).expect("mark_dirty failed");
    }

    /// Run layout for `root` against the given available size.
    pub fn compute(
        &mut self,
        root: NodeId,
        avail_w: f32,
        avail_h: f32,
    ) -> Result<(), taffy::TaffyError> {
        let available = taffy::Size {
            width: AvailableSpace::Definite(avail_w),
            height: AvailableSpace::Definite(avail_h),
        };
        self.tree.compute_layout_with_measure(
            root,
            available,
            |known, _avail, _node, ctx, _style| match ctx.and_then(|c| c.as_ref()) {
                Some(measure) => measure(taffy::Size {
                    width: known.width,
                    height: known.height,
                }),
                None => taffy::Size::ZERO,
            },
        )
    }

    /// Absolute rectangle for a node after [`Self::compute`].
    pub fn box_of(&self, node: NodeId) -> LayoutBox {
        match self.tree.layout(node) {
            Ok(layout) => LayoutBox {
                x: layout.location.x,
                y: layout.location.y,
                width: layout.size.width,
                height: layout.size.height,
            },
            Err(_) => LayoutBox::default(),
        }
    }

    /// Raw taffy node id by index (mainly for debugging).
    pub fn node_count(&self) -> usize {
        self.tree.total_node_count()
    }
}

// ---------------------------------------------------------------------------
// Style builders
// ---------------------------------------------------------------------------

/// Factory for [`Style`] values.
pub mod styles {
    use super::*;

    /// Empty style (block, auto).
    pub fn empty() -> Style {
        Style::default()
    }

    /// Horizontal flex row.
    pub fn row() -> Style {
        Style {
            flex_direction: FlexDirection::Row,
            ..Default::default()
        }
    }

    /// Vertical flex column.
    pub fn column() -> Style {
        Style {
            flex_direction: FlexDirection::Column,
            ..Default::default()
        }
    }

    /// Fixed gap between children.
    pub fn gap(size: f32) -> Style {
        Style {
            gap: taffy::Size {
                width: LengthPercentage::Length(size),
                height: LengthPercentage::Length(size),
            },
            ..Default::default()
        }
    }

    /// Convenience: row with a fixed gap.
    pub fn row_gap(size: f32) -> Style {
        let mut s = row();
        s.gap = taffy::Size {
            width: LengthPercentage::Length(size),
            height: LengthPercentage::Length(size),
        };
        s
    }

    /// Convenience: column with a fixed gap.
    pub fn column_gap(size: f32) -> Style {
        let mut s = column();
        s.gap = taffy::Size {
            width: LengthPercentage::Length(size),
            height: LengthPercentage::Length(size),
        };
        s
    }

    /// Uniform padding.
    pub fn padding(all: f32) -> Style {
        Style {
            padding: taffy::Rect {
                left: LengthPercentage::Length(all),
                right: LengthPercentage::Length(all),
                top: LengthPercentage::Length(all),
                bottom: LengthPercentage::Length(all),
            },
            ..Default::default()
        }
    }

    /// Per-side padding.
    pub fn padding_ltrb(left: f32, top: f32, right: f32, bottom: f32) -> Style {
        Style {
            padding: taffy::Rect {
                left: LengthPercentage::Length(left),
                top: LengthPercentage::Length(top),
                right: LengthPercentage::Length(right),
                bottom: LengthPercentage::Length(bottom),
            },
            ..Default::default()
        }
    }

    /// Uniform margin.
    pub fn margin(all: f32) -> Style {
        Style {
            margin: taffy::Rect {
                left: LengthPercentageAuto::Length(all),
                right: LengthPercentageAuto::Length(all),
                top: LengthPercentageAuto::Length(all),
                bottom: LengthPercentageAuto::Length(all),
            },
            ..Default::default()
        }
    }

    /// Fixed width and height.
    pub fn size(width: f32, height: f32) -> Style {
        Style {
            size: taffy::Size {
                width: taffy::Dimension::Length(width),
                height: taffy::Dimension::Length(height),
            },
            ..Default::default()
        }
    }

    /// Percent width and height (0.0..=1.0).
    pub fn percent_size(width: f32, height: f32) -> Style {
        Style {
            size: taffy::Size {
                width: taffy::Dimension::Percent(width),
                height: taffy::Dimension::Percent(height),
            },
            ..Default::default()
        }
    }

    /// Flex grow / shrink factors.
    pub fn flex(grow: f32, shrink: f32) -> Style {
        Style {
            flex_grow: grow,
            flex_shrink: shrink,
            flex_basis: taffy::Dimension::Length(0.0),
            ..Default::default()
        }
    }

    /// Main-axis justification.
    pub fn justify(j: JustifyContent) -> Style {
        Style {
            justify_content: Some(j),
            ..Default::default()
        }
    }

    /// Cross-axis alignment.
    pub fn align(a: AlignItems) -> Style {
        Style {
            align_items: Some(a),
            ..Default::default()
        }
    }

    /// Absolutely positioned node, inset from the closest positioned ancestor.
    pub fn absolute(inset: f32) -> Style {
        Style {
            position: Position::Absolute,
            inset: taffy::Rect {
                left: LengthPercentageAuto::Length(inset),
                right: LengthPercentageAuto::Length(inset),
                top: LengthPercentageAuto::Length(inset),
                bottom: LengthPercentageAuto::Length(inset),
            },
            ..Default::default()
        }
    }

    /// Spacing helper: combine a base style with an extra padding margin.
    pub fn with_padding(mut base: Style, all: f32) -> Style {
        base.padding = taffy::Rect {
            left: LengthPercentage::Length(all),
            right: LengthPercentage::Length(all),
            top: LengthPercentage::Length(all),
            bottom: LengthPercentage::Length(all),
        };
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use taffy::JustifyContent;

    #[test]
    fn row_layout_sizes_children() {
        let mut tree = LayoutTree::new();
        let child_a = tree.add_leaf(styles::size(40.0, 40.0), None);
        let child_b = tree.add_leaf(styles::flex(1.0, 1.0), None);
        let mut root_style = styles::row_gap(8.0);
        root_style.size = taffy::Size {
            width: taffy::Dimension::Length(100.0),
            height: taffy::Dimension::Length(60.0),
        };
        let root = tree.add_node(root_style, &[child_a, child_b]);
        tree.compute(root, 100.0, 60.0).unwrap();
        let a = tree.box_of(child_a);
        let b = tree.box_of(child_b);
        assert_eq!(a.width, 40.0);
        assert_eq!(
            b.width,
            100.0 - 40.0 - 8.0,
            "flex child takes remaining space"
        );
        assert_eq!(tree.box_of(root).width, 100.0);
    }

    #[test]
    fn column_layout_stacks_vertically() {
        let mut tree = LayoutTree::new();
        let c1 = tree.add_leaf(styles::size(100.0, 20.0), None);
        let c2 = tree.add_leaf(styles::size(100.0, 30.0), None);
        let root = tree.add_node(styles::column_gap(4.0), &[c1, c2]);
        tree.compute(root, 100.0, 100.0).unwrap();
        assert_eq!(tree.box_of(c1).y, 0.0);
        assert_eq!(tree.box_of(c2).y, 20.0 + 4.0);
        assert_eq!(tree.box_of(root).height, 20.0 + 4.0 + 30.0);
    }

    #[test]
    fn percent_size_fills_parent() {
        let mut tree = LayoutTree::new();
        let child = tree.add_leaf(styles::percent_size(0.5, 1.0), None);
        let mut root_style = styles::row();
        root_style.size = taffy::Size {
            width: taffy::Dimension::Length(80.0),
            height: taffy::Dimension::Length(40.0),
        };
        let root = tree.add_node(root_style, &[child]);
        tree.compute(root, 80.0, 40.0).unwrap();
        assert_eq!(tree.box_of(child).width, 40.0);
        assert_eq!(tree.box_of(child).height, 40.0);
    }

    #[test]
    fn text_measure_node_uses_closure() {
        let mut tree = LayoutTree::new();
        let measured: MeasureFn = Rc::new(|_known| taffy::Size {
            width: 42.0,
            height: 18.0,
        });
        let leaf = tree.add_leaf(styles::empty(), Some(measured));
        let root = tree.add_node(styles::column(), &[leaf]);
        tree.compute(root, 100.0, 100.0).unwrap();
        assert_eq!(tree.box_of(leaf).width, 42.0);
        assert_eq!(tree.box_of(leaf).height, 18.0);
    }

    #[test]
    fn absolute_node_is_positioned_over_parent() {
        let mut tree = LayoutTree::new();
        let child = tree.add_leaf(styles::absolute(0.0), None);
        let root = tree.add_node(styles::size(100.0, 100.0), &[child]);
        tree.compute(root, 100.0, 100.0).unwrap();
        let b = tree.box_of(child);
        assert_eq!((b.x, b.y), (0.0, 0.0));
        let _ = JustifyContent::SpaceBetween;
    }
}
