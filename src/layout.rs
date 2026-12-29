use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use shobui::{
    Font, INITIAL_WIDTH,
    paragraph::{self, Paragraph},
};
use taffy::{NodeId as TaffyId, prelude::*};

use crate::{
    layout_style,
    mount::{
        Geometry, ListRange, MountBatch, Mutation, NodeId, PaintProp, PreparedText, Prop, ROOT,
    },
    native::Kind,
};

pub fn content_width(width: f32) -> f32 {
    (width - 48.0).clamp(0.0, 624.0)
}

fn flows(kind: Kind) -> bool {
    matches!(kind, Kind::Column | Kind::Panel | Kind::Scroll)
}
fn inline(kind: Kind) -> bool {
    matches!(kind, Kind::Label | Kind::Button)
}
fn draws_text(kind: Kind) -> bool {
    matches!(kind, Kind::Label | Kind::Button | Kind::Text | Kind::Image)
}

struct Node {
    layout: TaffyId,
    kind: Kind,
    parent: Option<NodeId>,
    children: Vec<NodeId>,
    forgotten: bool,
    style: Option<Box<Style>>,
    width: Option<f32>,
    height: Option<f32>,
    list_height: f32,
    text: String,
    inline_text: String,
    font: Option<Arc<Font>>,
    size: f32,
    line_height: Option<f32>,
    max_lines: Option<usize>,
    paragraph: Option<(f32, Arc<Paragraph>)>,
    sent_text_width: Option<f32>,
    sent_frame: Option<Geometry>,
}

impl Node {
    fn new(layout: TaffyId, kind: Kind) -> Self {
        Self {
            layout,
            kind,
            parent: None,
            children: Vec::new(),
            forgotten: false,
            style: None,
            width: None,
            height: None,
            list_height: 0.0,
            text: String::new(),
            inline_text: String::new(),
            font: None,
            size: 16.0,
            line_height: None,
            max_lines: None,
            paragraph: None,
            sent_text_width: None,
            sent_frame: None,
        }
    }

    fn paragraph(&mut self, width: f32, font: &Arc<Font>) -> &Arc<Paragraph> {
        let width = if self.kind == Kind::Label {
            width
        } else {
            f32::INFINITY
        };
        if self
            .paragraph
            .as_ref()
            .is_none_or(|(cached, _)| *cached != width)
        {
            let text = if inline(self.kind) {
                &self.inline_text
            } else {
                &self.text
            };
            let wrap = self.kind == Kind::Label;
            let paragraph = paragraph::layout(
                self.font.as_deref().unwrap_or(font),
                text,
                self.size,
                width,
                self.line_height.unwrap_or(self.size * 1.3).max(self.size),
                if wrap { self.max_lines } else { Some(1) },
            );
            self.paragraph = Some((width, Arc::new(paragraph)));
        }
        &self.paragraph.as_ref().unwrap().1
    }

    fn measure(
        &mut self,
        known: Size<Option<f32>>,
        available: Size<AvailableSpace>,
        font: &Arc<Font>,
    ) -> Size<f32> {
        let (width, height) = match self.kind {
            Kind::List => (0.0, self.list_height),
            Kind::Image => (0.0, self.height.unwrap_or(128.0)),
            Kind::Text if self.text.is_empty() => (0.0, 0.0),
            Kind::Button | Kind::Label | Kind::Text => {
                let width = known.width.unwrap_or(match available.width {
                    AvailableSpace::Definite(width) => width,
                    AvailableSpace::MinContent => 0.0,
                    AvailableSpace::MaxContent => f32::INFINITY,
                });
                let kind = self.kind;
                let size = self.size;
                let text = self.paragraph(width, font);
                let advance = text
                    .lines
                    .iter()
                    .map(|line| line.advance)
                    .fold(0.0, f32::max);
                match kind {
                    Kind::Button => (advance + 28.0, (size * 1.25 + 12.0).max(40.0)),
                    Kind::Text => (advance, 20.0),
                    _ => (advance, text.height()),
                }
            }
            _ => (0.0, 0.0),
        };
        Size {
            width: known.width.unwrap_or(width),
            height: known.height.unwrap_or(height),
        }
    }
}

pub struct EngineLayout {
    tree: TaffyTree<NodeId>,
    nodes: HashMap<NodeId, Node>,
    width: f32,
    dirty: bool,
    inline_dirty: HashSet<NodeId>,
    retired: Vec<NodeId>,
    font: Arc<Font>,
}

impl Default for EngineLayout {
    fn default() -> Self {
        let mut tree = TaffyTree::new();
        tree.disable_rounding();
        let mut style = layout_style::defaults(Kind::Column);
        style.size.width = percent(1.0_f32);
        let root = tree.new_leaf_with_context(style, ROOT).unwrap();
        Self {
            tree,
            nodes: HashMap::from([(ROOT, Node::new(root, Kind::Column))]),
            width: content_width(INITIAL_WIDTH),
            dirty: true,
            inline_dirty: HashSet::new(),
            retired: Vec::new(),
            font: Font::builtin(),
        }
    }
}

impl EngineLayout {
    pub fn resize(&mut self, width: f32) {
        let width = content_width(width);
        if self.width != width {
            self.width = width;
            self.dirty = true;
        }
    }

    pub fn commit(&mut self, ops: Vec<Mutation>, ranges: Vec<ListRange>) -> MountBatch {
        // The window receives structure and paint ops, never layout styles or measurements.
        let mut ops: Vec<_> = ops.into_iter().filter_map(|op| self.stage(op)).collect();
        ops.extend(self.retired.drain(..).map(Mutation::Forget));
        let mut batch = MountBatch {
            ops,
            ranges,
            ..MountBatch::default()
        };
        if std::mem::take(&mut self.dirty) {
            for id in self.inline_dirty.drain() {
                if self.nodes.contains_key(&id) {
                    let mut text =
                        std::mem::take(&mut self.nodes.get_mut(&id).unwrap().inline_text);
                    text.clear();
                    collect_text(&self.nodes, id, &mut text);
                    self.nodes.get_mut(&id).unwrap().inline_text = text;
                }
            }
            self.solve(ROOT, self.width);
            self.publish_geometry(ROOT, &mut batch);
        }
        batch
    }

    fn stage(&mut self, op: Mutation) -> Option<Mutation<PaintProp>> {
        Some(match op {
            Mutation::Create(id, kind) => {
                let layout = self
                    .tree
                    .new_leaf_with_context(layout_style::defaults(kind), id)
                    .unwrap();
                self.nodes.insert(id, Node::new(layout, kind));
                self.refresh_style(id);
                Mutation::Create(id, kind)
            }
            Mutation::Forget(id) => {
                if let Some(node) = self.nodes.get_mut(&id) {
                    node.forgotten = true;
                    if node.parent.is_none() {
                        self.retire(id);
                    }
                }
                return None;
            }
            Mutation::Insert(parent, child, index) => {
                let child_layout = self.nodes[&child].layout;
                let p = self.nodes.get_mut(&parent).unwrap();
                p.children.insert(index, child);
                if flows(p.kind) {
                    self.tree
                        .insert_child_at_index(p.layout, index, child_layout)
                        .unwrap();
                }
                let is_cell = p.kind == Kind::List;
                self.nodes.get_mut(&child).unwrap().parent = Some(parent);
                if is_cell {
                    self.refresh_style(child);
                }
                self.invalidate_inline(parent);
                self.dirty = true;
                Mutation::Insert(parent, child, index)
            }
            Mutation::Remove(parent, index) => {
                let p = self.nodes.get_mut(&parent).unwrap();
                let child = p.children.remove(index);
                let was_cell = p.kind == Kind::List;
                if flows(p.kind) {
                    self.tree.remove_child_at_index(p.layout, index).unwrap();
                }
                self.nodes.get_mut(&child).unwrap().parent = None;
                if self.nodes[&child].forgotten {
                    self.retire(child);
                } else if was_cell {
                    self.refresh_style(child);
                }
                self.invalidate_inline(parent);
                self.dirty = true;
                Mutation::Remove(parent, index)
            }
            Mutation::Set(id, prop) => Mutation::Set(id, self.property(id, prop)?),
        })
    }

    fn retire(&mut self, id: NodeId) {
        let node = self.nodes.remove(&id).unwrap();
        self.tree.remove(node.layout).unwrap();
        self.retired.push(id);
        for child in node.children {
            let child_node = self.nodes.get_mut(&child).unwrap();
            child_node.parent = None;
            if child_node.forgotten {
                self.retire(child);
            } else if node.kind == Kind::List {
                self.refresh_style(child);
            }
        }
    }

    fn property(&mut self, id: NodeId, prop: Prop) -> Option<PaintProp> {
        let node = self.nodes.get_mut(&id).unwrap();
        match prop {
            Prop::Layout(style) => {
                node.style = Some(style);
                self.refresh_style(id);
            }
            Prop::ImageWidth(width) if node.kind == Kind::Image => {
                node.width = width;
                self.refresh_style(id);
            }
            Prop::ImageHeight(height) if node.kind == Kind::Image => {
                node.height = Some(height);
                self.refresh_style(id);
            }
            Prop::ScrollHeight(height) if node.kind == Kind::Scroll => {
                node.height = Some(height);
                self.refresh_style(id);
            }
            Prop::List(count, row_height) => {
                let height = count as f32 * row_height;
                if node.list_height != height {
                    node.list_height = height;
                    self.mark_dirty(id);
                }
                return Some(PaintProp::List(count, row_height));
            }
            Prop::Text(text) | Prop::Alt(text) => {
                if node.text != text {
                    #[cfg(not(test))]
                    {
                        node.text = text;
                    }
                    #[cfg(test)]
                    {
                        node.text = text.clone();
                    }
                    self.invalidate_paragraph(id);
                    self.invalidate_inline(id);
                }
                #[cfg(test)]
                return Some(PaintProp::Text(text));
            }
            Prop::FontSize(size) if node.size != size => {
                node.size = size;
                self.invalidate_paragraph(id);
            }
            Prop::Font(font) => {
                if node.font.as_ref().map(|f| f.id()) != font.as_ref().map(|f| f.id()) {
                    node.font = font;
                    self.invalidate_paragraph(id);
                }
            }
            Prop::LineHeight(height) if node.line_height != height => {
                node.line_height = height;
                self.invalidate_paragraph(id);
            }
            Prop::MaxLines(lines) if node.max_lines != lines => {
                node.max_lines = lines;
                self.invalidate_paragraph(id);
            }
            Prop::Scrollbar(enabled) => return Some(PaintProp::Scrollbar(enabled)),
            Prop::SmoothWheel(enabled) => return Some(PaintProp::SmoothWheel(enabled)),
            Prop::WheelLineHeight(height) => return Some(PaintProp::WheelLineHeight(height)),
            Prop::Image(source) => return Some(PaintProp::Image(source)),
            Prop::ImageFit(fit) => return Some(PaintProp::ImageFit(fit)),
            Prop::Tone(tone) => return Some(PaintProp::Tone(tone)),
            _ => {}
        }
        None
    }

    fn invalidate_inline(&mut self, id: NodeId) {
        let mut cursor = Some(id);
        while let Some(id) = cursor {
            let node = &self.nodes[&id];
            cursor = node.parent;
            if inline(node.kind) && self.inline_dirty.insert(id) {
                self.invalidate_paragraph(id);
            }
        }
    }

    fn invalidate_paragraph(&mut self, id: NodeId) {
        let node = self.nodes.get_mut(&id).unwrap();
        node.paragraph = None;
        node.sent_text_width = None;
        self.mark_dirty(id);
    }

    fn mark_dirty(&mut self, id: NodeId) {
        self.tree.mark_dirty(self.nodes[&id].layout).unwrap();
        self.dirty = true;
    }

    fn refresh_style(&mut self, id: NodeId) {
        let node = &self.nodes[&id];
        let mut style = node
            .style
            .as_deref()
            .cloned()
            .unwrap_or_else(|| layout_style::defaults(node.kind));
        if style.size.width.is_auto() {
            if let Some(width) = node.width {
                style.size.width = length(width);
            } else if node
                .parent
                .is_some_and(|parent| self.nodes[&parent].kind == Kind::List)
            {
                style.size.width = percent(1.0_f32);
            }
        }
        if node.kind == Kind::Image && style.max_size.width.is_auto() {
            style.max_size.width = percent(1.0_f32);
        }
        if style.size.height.is_auto() {
            match node.kind {
                Kind::Image => style.size.height = length(node.height.unwrap_or(128.0)),
                Kind::Scroll => style.size.height = length(node.height.unwrap_or(240.0)),
                _ => {}
            }
        }
        if self.tree.style(node.layout).unwrap() != &style {
            self.tree.set_style(node.layout, style).unwrap();
            self.dirty = true;
        }
    }

    fn solve(&mut self, id: NodeId, width: f32) {
        let nodes = &mut self.nodes;
        let font = &self.font;
        self.tree
            .compute_layout_with_measure(
                nodes[&id].layout,
                Size {
                    width: AvailableSpace::Definite(width),
                    height: AvailableSpace::MaxContent,
                },
                |known, available, _, id, _| {
                    nodes
                        .get_mut(id.unwrap())
                        .unwrap()
                        .measure(known, available, font)
                },
            )
            .unwrap();
    }

    fn publish_geometry(&mut self, id: NodeId, batch: &mut MountBatch) {
        let node = &self.nodes[&id];
        let layout = *self.tree.layout(node.layout).unwrap();
        let shown = self.tree.style(node.layout).unwrap().display != Display::None;
        let ordered = flows(node.kind) && {
            let mut previous_end = f32::NEG_INFINITY;
            node.children.iter().all(|child| {
                let layout = self.tree.layout(self.nodes[child].layout).unwrap();
                let ordered = layout.location.y >= previous_end;
                previous_end = layout.location.y + layout.size.height;
                ordered
            })
        };
        let frame = Geometry {
            frame: [
                layout.location.x,
                layout.location.y,
                layout.size.width,
                layout.size.height,
            ],
            padding: [
                layout.padding.left,
                layout.padding.top,
                layout.padding.right,
                layout.padding.bottom,
            ],
            content_height: layout.size.height.max(layout.content_size.height),
            ordered,
        };
        let node = self.nodes.get_mut(&id).unwrap();
        if node.sent_frame != Some(frame) {
            node.sent_frame = Some(frame);
            batch.frames.push((id, frame));
        }
        if !shown {
            return;
        }
        if draws_text(node.kind) {
            let width = if node.kind == Kind::Label {
                (frame.frame[2] - frame.padding[0] - frame.padding[2]).max(0.0)
            } else {
                f32::INFINITY
            };
            if node.sent_text_width != Some(width) {
                let paragraph = node.paragraph(width, &self.font).clone();
                node.sent_text_width = Some(width);
                batch.text.push((
                    id,
                    PreparedText {
                        font: node.font.as_ref().unwrap_or(&self.font).clone(),
                        size: node.size,
                        paragraph,
                    },
                ));
            }
        } else {
            let is_list = node.kind == Kind::List;
            for i in 0..node.children.len() {
                let child = self.nodes[&id].children[i];
                // List leaves represent all rows; separately solve only the recycled pool.
                if is_list {
                    self.solve(child, layout.size.width);
                }
                self.publish_geometry(child, batch);
            }
        }
    }
}

fn collect_text(nodes: &HashMap<NodeId, Node>, id: NodeId, text: &mut String) {
    let node = &nodes[&id];
    if node.kind == Kind::Text {
        text.push_str(&node.text);
    } else {
        for id in &node.children {
            collect_text(nodes, *id, text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(batch: &MountBatch, id: NodeId) -> [f32; 4] {
        batch
            .frames
            .iter()
            .find(|(node, _)| *node == id)
            .unwrap()
            .1
            .frame
    }

    #[test]
    fn flex_wrap_reflows_on_resize_and_unrelated_nodes_do_not_remount() {
        let mut engine = EngineLayout::default();
        let mut row = layout_style::defaults(Kind::Column);
        row.flex_direction = FlexDirection::Row;
        row.flex_wrap = FlexWrap::Wrap;
        let initial = engine.commit(
            vec![
                Mutation::Create(1, Kind::Column),
                Mutation::Set(1, Prop::Layout(Box::new(row))),
                Mutation::Insert(ROOT, 1, 0),
                Mutation::Create(2, Kind::Image),
                Mutation::Set(2, Prop::ImageWidth(Some(180.0))),
                Mutation::Create(3, Kind::Image),
                Mutation::Set(3, Prop::ImageWidth(Some(180.0))),
                Mutation::Insert(1, 2, 0),
                Mutation::Insert(1, 3, 1),
            ],
            Vec::new(),
        );
        assert_eq!(frame(&initial, 3), [188.0, 0.0, 180.0, 128.0]);
        engine.resize(384.0);
        let narrow = engine.commit(Vec::new(), Vec::new());
        assert_eq!(frame(&narrow, 3), [0.0, 136.0, 180.0, 128.0]);
        assert!(narrow.frames.iter().all(|(id, _)| *id != 2));
        assert!(narrow.ops.is_empty());
    }

    #[test]
    fn grid_tracks_size_text_and_only_changed_glyphs_cross_threads() {
        let mut engine = EngineLayout::default();
        let mut grid = layout_style::defaults(Kind::Column);
        grid.display = Display::Grid;
        grid.grid_template_columns = vec![flex(1.0_f32), flex(2.0_f32)];
        let initial = engine.commit(
            vec![
                Mutation::Create(1, Kind::Column),
                Mutation::Set(1, Prop::Layout(Box::new(grid))),
                Mutation::Insert(ROOT, 1, 0),
                Mutation::Create(2, Kind::Label),
                Mutation::Insert(1, 2, 0),
                Mutation::Create(3, Kind::Text),
                Mutation::Set(3, Prop::Text("Original label".into())),
                Mutation::Insert(2, 3, 0),
                Mutation::Create(4, Kind::Button),
                Mutation::Insert(1, 4, 1),
            ],
            Vec::new(),
        );
        let left = frame(&initial, 2);
        let right = frame(&initial, 4);
        assert!((right[2] - left[2] * 2.0).abs() < 0.01);
        let updated = engine.commit(
            vec![Mutation::Set(3, Prop::Text("Different label".into()))],
            Vec::new(),
        );
        assert!(updated.frames.is_empty());
        assert_eq!(
            updated.text.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            [2]
        );
        let paint = engine.commit(
            vec![Mutation::Set(2, Prop::Tone(crate::native::Tone::Muted))],
            Vec::new(),
        );
        assert!(paint.frames.is_empty() && paint.text.is_empty());
    }
}
