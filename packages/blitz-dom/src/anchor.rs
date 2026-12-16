//! Named anchors are indexed when styles change. Read geometry when Taffy
//! positions an out-of-flow box, after its containing block laid out the flow.
use crate::{BaseDocument, NodeId};
use kurbo::Rect;
use smallvec::SmallVec;
use std::cell::{OnceCell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use style::Atom;
use style::logical_geometry::{PhysicalAxis, PhysicalSide};
use style::values::DashedIdent;
use style::values::computed::position::AnchorSide;
use style::values::generics::length::AnchorSizeKeyword;
use style::values::generics::position::{AnchorSideKeyword, GenericAnchorSide};
use style::values::specified::position::PositionAnchorKeyword;
use stylo_taffy::anchor::{AnchorResolver, AnchorUsedValues};

#[derive(Default)]
pub(crate) struct AnchorIndex {
    by_name: HashMap<Atom, SmallVec<[NodeId; 1]>>,
    by_node: HashMap<NodeId, SmallVec<[Atom; 1]>>,
}

impl AnchorIndex {
    pub(crate) fn remove(&mut self, id: NodeId) {
        if let Some(names) = self.by_node.remove(&id) {
            for name in names {
                if let Some(ids) = self.by_name.get_mut(&name) {
                    ids.retain(|other| *other != id);
                    if ids.is_empty() {
                        self.by_name.remove(&name);
                    }
                }
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }
}

impl BaseDocument {
    pub(crate) fn update_anchor_names(&mut self, id: NodeId) {
        let index = &mut self.anchor_index;
        let style = self.nodes[id].primary_styles();
        let names = style
            .as_ref()
            .map(|s| s.get_box().anchor_name.value.0.as_ref())
            .unwrap_or_default();
        if let Some(existing) = index.by_node.get(&id) {
            if existing.iter().eq(names.iter().map(|name| &name.0)) {
                return;
            }
            index.remove(id);
        }
        if !names.is_empty() {
            for name in names {
                index.by_name.entry(name.0.clone()).or_default().push(id);
            }
            index
                .by_node
                .insert(id, names.iter().map(|name| name.0.clone()).collect());
        }
    }

    pub(crate) fn resolve_anchor_values(
        &self,
        query: NodeId,
        area: Option<(NodeId, taffy::OofPositioningArea)>,
        order: &AnchorOrder,
        style: &style::properties::ComputedValues,
    ) -> Box<AnchorUsedValues> {
        let (owner, size, offset) = match area {
            Some((owner, area)) => (Some(owner), area.size, area.offset),
            None => {
                let viewport = self.stylist.device().au_viewport_size();
                (
                    None,
                    taffy::Size {
                        width: viewport.width.to_f32_px(),
                        height: viewport.height.to_f32_px(),
                    },
                    taffy::Point::ZERO,
                )
            }
        };
        let resolver = GeometryResolver {
            document: self,
            query,
            owner,
            size,
            offset,
            order,
            cached: Default::default(),
        };
        Box::new(AnchorUsedValues::resolve(style, &resolver))
    }
}

/// Cache sibling positions only for parents whose children need comparing.
/// The tree cannot change within a layout pass. Each sibling list is indexed
/// at most once even if many positioned boxes share a late anchor.
#[derive(Default)]
pub(crate) struct AnchorOrder(RefCell<HashMap<NodeId, usize>>);

impl AnchorOrder {
    fn compare(&self, doc: &BaseDocument, a: NodeId, b: NodeId) -> Ordering {
        doc.compare_document_order_by(a, b, |parent, a, b| {
            if parent.children.first() == Some(&a) {
                return Ordering::Less;
            }
            if parent.children.first() == Some(&b) {
                return Ordering::Greater;
            }
            let mut ranks = self.0.borrow_mut();
            if !ranks.contains_key(&a) {
                ranks.extend(parent.children.iter().enumerate().map(|(i, &id)| (id, i)));
            }
            ranks.get(&a).cmp(&ranks.get(&b))
        })
    }
}

struct GeometryResolver<'a> {
    document: &'a BaseDocument,
    query: NodeId,
    owner: Option<NodeId>,
    size: taffy::Size<f32>,
    offset: taffy::Point<f32>,
    order: &'a AnchorOrder,
    cached: OnceCell<(Atom, Option<Rect>)>,
}

impl GeometryResolver<'_> {
    fn scope(&self, mut current: Option<NodeId>) -> Option<NodeId> {
        while let Some(id) = current {
            let node = self.document.get_node(id)?;
            if node.primary_styles().is_some_and(|style| {
                style.get_box().anchor_scope.value
                    == style::values::specified::position::ScopedNameList::all()
            }) {
                return Some(id);
            }
            current = node.parent;
        }
        None
    }

    fn anchor(&self, name: &DashedIdent) -> Option<Rect> {
        // Insets and sizes commonly use the same reference. Share it only
        // while resolving this box, never across layout passes.
        let (key, rect) = self
            .cached
            .get_or_init(|| (name.0.clone(), self.lookup(name)));
        if *key == name.0 {
            *rect
        } else {
            self.lookup(name)
        }
    }

    fn lookup(&self, name: &DashedIdent) -> Option<Rect> {
        let doc = self.document;
        let query = doc.get_node(self.query)?;
        let style = query.primary_styles()?;
        let name = if name.0.is_empty() {
            match &style.get_position().position_anchor.value {
                PositionAnchorKeyword::Ident(name) => name,
                PositionAnchorKeyword::Auto => {
                    let origin = query.parent.filter(|&id| {
                        let parent = &doc.nodes[id];
                        parent.before() == Some(self.query) || parent.after() == Some(self.query)
                    });
                    let target = origin.or_else(|| doc.popover_invoker(self.query));
                    return self.geometry(target?);
                }
                _ => return None,
            }
        } else {
            name
        };
        let ids = doc.anchor_index.by_name.get(&name.0)?;
        let scope = self.scope(query.parent);
        ids.iter()
            .copied()
            .filter(|&id| self.scope(Some(id)) == scope)
            .filter_map(|id| self.geometry(id).map(|rect| (id, rect)))
            .max_by(|a, b| self.order.compare(doc, a.0, b.0))
            .map(|(_, rect)| rect)
    }

    fn geometry(&self, id: NodeId) -> Option<Rect> {
        let doc = self.document;
        let node = doc.get_node(id)?;
        if id == self.query || !node.flags.is_in_document() || node.display_style()?.is_contents() {
            return None;
        }
        // The document is laid out first, followed by layer roots in stack order.
        // Higher layers may still have coordinates from the preceding frame.
        let source_layer = doc.layer_index(id);
        let query_layer = doc.layer_index(self.query);
        if source_layer > query_layer {
            return None;
        }
        // Hidden descendants can retain layout data from an earlier frame.
        let mut ancestor = Some(id);
        while let Some(key) = ancestor {
            let n = doc.get_node(key)?;
            if key == self.query || n.display_style().is_some_and(|d| d.is_none()) {
                return None;
            }
            ancestor = n.parent;
        }
        let (mut current, rect) = if let Some(fragments) = node.inline_fragment_boxes() {
            let bounds = fragments
                .map(|r| Rect::new(r.left as f64, r.top as f64, r.right as f64, r.bottom as f64))
                .reduce(|a, b| a.union(b))?;
            (node.inline_root_ancestor()?, bounds)
        } else {
            let layout = node.unrounded_layout();
            (
                node,
                Rect::new(0., 0., layout.size.width as f64, layout.size.height as f64),
            )
        };
        let mut x = -self.offset.x;
        let mut y = -self.offset.y;
        while Some(current.id) != self.owner {
            let layout = current.unrounded_layout();
            x += layout.location.x;
            y += layout.location.y;
            if current.is_root_element() || current.is_layer_root() {
                if self.owner.is_some() {
                    return None;
                }
                break;
            }
            if current.is_out_of_flow() {
                // Hoisted child links are committed after all siblings have
                // been placed. During this pass use the style-based owner.
                if source_layer == query_layer
                    && !self.order.compare(doc, current.id, self.query).is_lt()
                {
                    return None;
                }
                let parent = self.positioned_owner(current)?;
                current = doc.get_node(parent)?;
            } else {
                current = doc.get_node(current.layout_parent.get()?)?;
            }
        }
        Some(rect + kurbo::Vec2::new(x as f64, y as f64))
    }

    fn positioned_owner(&self, node: &crate::Node) -> Option<NodeId> {
        use style::properties::generated::longhands::position::computed_value::T as Position;
        let mut id = node.parent;
        while let Some(parent) = id {
            let n = self.document.get_node(parent)?;
            if n.is_root_element() {
                return Some(parent);
            }
            if let Some(style) = n.primary_styles() {
                let claims = stylo_taffy::convert::containing_block_claims(&style);
                if claims.fixed || (node.position() == Position::Absolute && claims.absolute) {
                    return Some(parent);
                }
            }
            id = n.parent;
        }
        None
    }
}

impl AnchorResolver for GeometryResolver<'_> {
    fn inset(&self, name: &DashedIdent, side: &AnchorSide, property: PhysicalSide) -> Option<f32> {
        let rect = self.anchor(name)?;
        let horizontal = matches!(property, PhysicalSide::Left | PhysicalSide::Right);
        let end = matches!(property, PhysicalSide::Right | PhysicalSide::Bottom);
        let fraction = match side {
            GenericAnchorSide::Percentage(value) => value.0,
            GenericAnchorSide::Keyword(keyword) => match keyword {
                AnchorSideKeyword::Top
                | AnchorSideKeyword::Left
                | AnchorSideKeyword::Start
                | AnchorSideKeyword::SelfStart => 0.0,
                AnchorSideKeyword::Bottom
                | AnchorSideKeyword::Right
                | AnchorSideKeyword::End
                | AnchorSideKeyword::SelfEnd => 1.0,
                AnchorSideKeyword::Center => 0.5,
                AnchorSideKeyword::Inside => {
                    if end {
                        1.0
                    } else {
                        0.0
                    }
                }
                AnchorSideKeyword::Outside => {
                    if end {
                        0.0
                    } else {
                        1.0
                    }
                }
            },
        };
        let (start, size, extent) = if horizontal {
            (rect.x0 as f32, rect.width() as f32, self.size.width)
        } else {
            (rect.y0 as f32, rect.height() as f32, self.size.height)
        };
        let offset = start + fraction * size;
        Some(if end { extent - offset } else { offset })
    }

    fn size(&self, name: &DashedIdent, size: AnchorSizeKeyword, axis: PhysicalAxis) -> Option<f32> {
        let rect = self.anchor(name)?;
        let horizontal = match size {
            AnchorSizeKeyword::None => matches!(axis, PhysicalAxis::Horizontal),
            AnchorSizeKeyword::Width
            | AnchorSizeKeyword::Inline
            | AnchorSizeKeyword::SelfInline => true,
            AnchorSizeKeyword::Height | AnchorSizeKeyword::Block | AnchorSizeKeyword::SelfBlock => {
                false
            }
        };
        Some(if horizontal {
            rect.width() as f32
        } else {
            rect.height() as f32
        })
    }
}
