use shobui::{
    Canvas, PointerEvent, Viewport,
    scroll::{ScrollInput, ScrollMotion, ScrollOptions, ScrollPhase, Scrollbar},
};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use crate::{
    assets::{ImageSlot, Images},
    mount::{Geometry, ListRange, MountBatch, Mutation, NodeId, PaintProp, PreparedText, ROOT},
    virtual_list::VirtualList,
};

pub type NodeRef = Rc<RefCell<Node>>;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Column,
    Panel,
    Label,
    Button,
    Text,
    Image,
    List,
    Scroll,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Tone {
    #[default]
    Normal,
    Accent,
    Muted,
    Alternate,
}

#[derive(Clone, Copy, Default)]
pub enum Fit {
    #[default]
    Contain,
    Cover,
    Fill,
}

pub struct Node {
    id: NodeId,
    pub kind: Kind,
    pub children: Vec<NodeRef>,
    #[cfg(test)]
    pub text: String,
    pub list: Option<Box<VirtualList>>,
    scroll: Option<Box<NativeScroll>>,
    pub tone: Tone,
    pub image: Option<Rc<ImageSlot>>,
    pub fit: Fit,
    geometry: Geometry,
    prepared: Option<PreparedText>,
}

struct NativeScroll {
    height: f32,
    content: f32,
    scrollbar: bool,
    options: ScrollOptions,
    motion: ScrollMotion,
}

impl Default for NativeScroll {
    fn default() -> Self {
        Self {
            height: 240.0,
            content: 0.0,
            scrollbar: true,
            options: ScrollOptions {
                smooth_wheel: false,
                line_height: 52.0,
            },
            motion: ScrollMotion::default(),
        }
    }
}

impl NativeScroll {
    fn max(&self) -> f32 {
        (self.content - self.height).max(0.0)
    }

    fn bar(&self, rect: Rect) -> Option<Scrollbar> {
        if !self.scrollbar {
            return None;
        }
        Scrollbar::new(rect.bounds(), self.content, self.motion.position())
    }
}

impl Node {
    fn new(id: NodeId, kind: Kind) -> NodeRef {
        Rc::new(RefCell::new(Self {
            id,
            kind,
            children: Vec::new(),
            #[cfg(test)]
            text: String::new(),
            list: (kind == Kind::List).then(|| Box::new(VirtualList::default())),
            scroll: (kind == Kind::Scroll).then(|| Box::new(NativeScroll::default())),
            tone: Tone::Normal,
            image: None,
            fit: Fit::Contain,
            geometry: Geometry::default(),
            prepared: None,
        }))
    }

    fn apply(&mut self, prop: PaintProp, images: &Images) {
        match prop {
            #[cfg(test)]
            PaintProp::Text(text) => self.text = text,
            PaintProp::List(count, height) => {
                if let Some(list) = &mut self.list {
                    list.configure(count, height);
                }
            }
            PaintProp::Scrollbar(enabled) => {
                if let Some(scroll) = &mut self.scroll {
                    scroll.scrollbar = enabled;
                }
            }
            PaintProp::SmoothWheel(enabled) => {
                if let Some(scroll) = &mut self.scroll {
                    scroll.options.smooth_wheel = enabled;
                }
            }
            PaintProp::WheelLineHeight(height) => {
                if let Some(scroll) = &mut self.scroll {
                    scroll.options.line_height = height;
                }
            }
            PaintProp::Image(source) => {
                self.image = source.as_deref().map(|source| images.get(source))
            }
            PaintProp::ImageFit(fit) => self.fit = fit,
            PaintProp::Tone(tone) => self.tone = tone,
        }
    }

    fn set_geometry(&mut self, geometry: Geometry) {
        self.geometry = geometry;
        if let Some(scroll) = &mut self.scroll {
            scroll.height = geometry.frame[3];
            scroll.content = geometry.content_height;
            let max = scroll.max();
            scroll.motion.constrain(max);
        }
    }

    fn children_in(&self, top: f32, bottom: f32) -> &[NodeRef] {
        if !self.geometry.ordered {
            return &self.children;
        }
        let start = self.children.partition_point(|child| {
            let [_, y, _, h] = child.borrow().geometry.frame;
            y + h <= top
        });
        let visible = &self.children[start..];
        let end = visible.partition_point(|child| child.borrow().geometry.frame[1] < bottom);
        &visible[..end]
    }

    fn collect_ranges(&self, rect: Rect, top: f32, bottom: f32, updates: &mut Vec<ListRange>) {
        if rect.height <= 0.0 || rect.y >= bottom || rect.y + rect.height <= top {
            return;
        }
        match self.kind {
            Kind::Column | Kind::Panel | Kind::Scroll => {
                let (top, bottom) = if self.scroll.is_some() {
                    (top.max(rect.y), bottom.min(rect.y + rect.height))
                } else {
                    (top, bottom)
                };
                let content = self.content_rect(rect);
                for child in self.children_in(top - content.y, bottom - content.y) {
                    let child = child.borrow();
                    child.collect_ranges(content.child(child.geometry.frame), top, bottom, updates);
                }
            }
            Kind::List => {
                let list = self.list.as_ref().unwrap();
                if let Some(rows) = list.request(top - rect.y, bottom - rect.y) {
                    updates.push(ListRange { id: self.id, rows });
                    return;
                }
                for (i, y, h) in list.visible(top - rect.y, bottom - rect.y, self.children.len()) {
                    let row = Rect {
                        y: rect.y + y,
                        height: h,
                        ..rect
                    };
                    let child = self.children[i].borrow();
                    child.collect_ranges(
                        row.child(child.geometry.frame),
                        top.max(row.y),
                        bottom.min(row.y + h),
                        updates,
                    );
                }
            }
            _ => {}
        }
    }

    fn content_rect(&self, mut rect: Rect) -> Rect {
        if let Some(scroll) = &self.scroll {
            rect.y -= scroll.motion.position();
        }
        rect
    }

    fn child_at(&self, rect: Rect, point: [f32; 2]) -> Option<(&NodeRef, Rect)> {
        match self.kind {
            Kind::Column | Kind::Panel | Kind::Scroll => {
                let content = self.content_rect(rect);
                let hit = |child: &NodeRef| {
                    let rect = content.child(child.borrow().geometry.frame);
                    rect.contains(point).then_some(rect)
                };
                if self.geometry.ordered {
                    let i = self.children.partition_point(|child| {
                        let [_, y, _, height] = child.borrow().geometry.frame;
                        content.y + y + height <= point[1]
                    });
                    let child = self.children.get(i)?;
                    Some((child, hit(child)?))
                } else {
                    self.children
                        .iter()
                        .rev()
                        .find_map(|child| Some((child, hit(child)?)))
                }
            }
            Kind::List => {
                let (i, y, height) = self
                    .list
                    .as_ref()?
                    .hit(point[1] - rect.y, self.children.len())?;
                let child = &self.children[i];
                let row = Rect {
                    y: rect.y + y,
                    height,
                    ..rect
                };
                let mut cell = row.child(child.borrow().geometry.frame);
                cell.height = cell.height.min((row.y + height - cell.y).max(0.0));
                Some((child, cell))
            }
            _ => None,
        }
    }

    fn paint(&self, canvas: &mut Canvas, rect: Rect, visible: [f32; 2], entrance: f32) -> bool {
        let [top, bottom] = visible;
        if rect.height <= 0.0 || rect.y >= bottom || rect.y + rect.height <= top {
            return false;
        }
        match self.kind {
            Kind::Column | Kind::Panel | Kind::Scroll => {
                let animating =
                    self.kind == Kind::Panel && self.tone == Tone::Accent && entrance < 1.0;
                if self.kind == Kind::Panel {
                    let color = if self.tone == Tone::Alternate {
                        [28, 39, 58, 255]
                    } else {
                        [24, 34, 51, 255]
                    };
                    canvas.rounded_rect(
                        [rect.x, rect.y, rect.width, rect.height],
                        12.0,
                        [42, 54, 75, 255],
                    );
                    canvas.rounded_rect(
                        [
                            rect.x + 1.0,
                            rect.y + 1.0,
                            rect.width - 2.0,
                            rect.height - 2.0,
                        ],
                        11.0,
                        color,
                    );
                    if self.tone == Tone::Accent {
                        let fraction = 1.0 - (1.0 - entrance).powi(3);
                        canvas.rounded_rect(
                            [
                                rect.x + 16.0,
                                rect.y + rect.height - 7.0,
                                (rect.width - 32.0) * fraction,
                                2.0,
                            ],
                            1.0,
                            ACCENT,
                        );
                    }
                }
                let scroll = self.scroll.as_ref();
                let visible = if scroll.is_some() {
                    [top.max(rect.y), bottom.min(rect.y + rect.height)]
                } else {
                    visible
                };
                let content = self.content_rect(rect);
                let paint_children = |canvas: &mut Canvas| {
                    let mut active = animating;
                    for child in self.children_in(visible[0] - content.y, visible[1] - content.y) {
                        let child = child.borrow();
                        active |= child.paint(
                            canvas,
                            content.child(child.geometry.frame),
                            visible,
                            entrance,
                        );
                    }
                    active
                };
                if let Some(scroll) = scroll {
                    canvas.with_clip(rect.bounds(), |canvas| {
                        let active = paint_children(canvas);
                        if let Some(bar) = scroll.bar(rect) {
                            bar.paint(canvas);
                        }
                        active
                    })
                } else {
                    paint_children(canvas)
                }
            }
            Kind::List => {
                let mut active = false;
                let list = self.list.as_ref().unwrap();
                let (top, bottom) = (top - rect.y, bottom - rect.y);
                for (y, h) in list.unbound(top, bottom) {
                    canvas.rounded_rect(
                        [rect.x, rect.y + y, rect.width, h.min(56.0)],
                        12.0,
                        [24, 34, 51, 255],
                    );
                }
                for (i, y, h) in list.visible(top, bottom, self.children.len()) {
                    let row = Rect {
                        y: rect.y + y,
                        height: h,
                        ..rect
                    };
                    let node = self.children[i].borrow();
                    active |= canvas.with_clip([row.x, row.y, row.width, h], |canvas| {
                        node.paint(
                            canvas,
                            row.child(node.geometry.frame),
                            [visible[0].max(row.y), visible[1].min(row.y + h)],
                            entrance,
                        )
                    });
                }
                active
            }
            Kind::Label | Kind::Text => {
                self.paint_text(canvas, rect, visible, text_color(self.tone), false);
                false
            }
            Kind::Button => {
                canvas.rounded_rect(rect.bounds(), 9.0, [42, 86, 190, 255]);
                self.paint_text(canvas, rect, visible, [245, 250, 255, 255], true);
                false
            }
            Kind::Image => {
                let bounds = rect.bounds();
                let scale = canvas.pixel_ratio();
                let pixel_width = (rect.width * scale).ceil() as u32;
                let pixel_height = (rect.height * scale).ceil() as u32;
                if let Some(image) = self
                    .image
                    .as_ref()
                    .and_then(|slot| slot.visible(pixel_width, pixel_height))
                {
                    let (bounds, uv) = image_geometry(bounds, image.size(), self.fit);
                    canvas.rounded_image(bounds, uv, 12.0, &image);
                } else {
                    canvas.rounded_rect(bounds, 12.0, [27, 36, 53, 255]);
                    self.paint_text(canvas, rect, visible, [182, 201, 225, 255], true);
                }
                false
            }
        }
    }

    fn paint_text(
        &self,
        canvas: &mut Canvas,
        rect: Rect,
        visible: [f32; 2],
        color: [u8; 4],
        centered: bool,
    ) {
        let Some(text) = &self.prepared else {
            return;
        };
        let [left, top, right, bottom] = self.geometry.padding;
        let x = rect.x
            + left
            + match self.kind {
                Kind::Button => 14.0,
                Kind::Image => 8.0,
                _ => 0.0,
            };
        let clip = Rect {
            x,
            y: rect.y + top,
            width: (rect.width - (x - rect.x) - right).max(0.0),
            height: (rect.height - top - bottom).max(0.0),
        };
        let line_height = text.paragraph.line_height;
        canvas.with_clip(clip.bounds(), |canvas| {
            let origin_y = if centered {
                clip.y + (clip.height - line_height) * 0.5
            } else {
                clip.y
            };
            let first = ((visible[0].max(clip.y) - origin_y) / line_height).floor() as usize;
            let end =
                ((visible[1].min(clip.y + clip.height) - origin_y) / line_height).ceil() as usize;
            for (index, line) in text
                .paragraph
                .lines
                .iter()
                .enumerate()
                .take(end)
                .skip(first)
            {
                let y = origin_y
                    + (index as f32 + 0.5) * line_height
                    + (line.ascent - line.descent) * 0.5;
                canvas.shaped_text([x, y], &text.font, line, text.size, color);
            }
        });
    }
}

fn image_geometry(mut bounds: [f32; 4], [w, h]: [u32; 2], fit: Fit) -> ([f32; 4], [f32; 4]) {
    let mut uv = [0.0, 0.0, 1.0, 1.0];
    let sx = bounds[2] / w as f32;
    let sy = bounds[3] / h as f32;
    match fit {
        Fit::Contain => {
            let scale = sx.min(sy);
            let width = w as f32 * scale;
            let height = h as f32 * scale;
            bounds[0] += (bounds[2] - width) * 0.5;
            bounds[1] += (bounds[3] - height) * 0.5;
            bounds[2] = width;
            bounds[3] = height;
        }
        Fit::Cover => {
            let scale = sx.max(sy);
            if scale > 0.0 {
                uv[2] = sx / scale;
                uv[3] = sy / scale;
                uv[0] = (1.0 - uv[2]) * 0.5;
                uv[1] = (1.0 - uv[3]) * 0.5;
            }
        }
        Fit::Fill => {}
    }
    (bounds, uv)
}

const ACCENT: [u8; 4] = [146, 185, 255, 255];

fn text_color(tone: Tone) -> [u8; 4] {
    match tone {
        Tone::Accent => ACCENT,
        Tone::Muted => [168, 182, 204, 255],
        _ => [235, 241, 251, 255],
    }
}

#[derive(Clone, Copy)]
struct Rect {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl Rect {
    fn child(self, [x, y, width, height]: [f32; 4]) -> Self {
        Self {
            x: self.x + x,
            y: self.y + y,
            width,
            height,
        }
    }

    fn bounds(self) -> [f32; 4] {
        [self.x, self.y, self.width, self.height]
    }

    fn contains(self, [x, y]: [f32; 2]) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Click {
    pub id: NodeId,
    pub recycled: bool,
}

pub struct Tree {
    pub root: NodeRef,
    nodes: HashMap<NodeId, NodeRef>,
    started: Option<Instant>,
    pressed: Option<Click>,
    moving_scrolls: Vec<NodeId>,
    pixel_scroll: Option<(Option<NodeId>, Instant)>,
    drag: Option<(NodeId, Rect, f32)>,
}

impl Default for Tree {
    fn default() -> Self {
        let root = Node::new(ROOT, Kind::Column);
        Self {
            nodes: HashMap::from([(ROOT, root.clone())]),
            root,
            started: None,
            pressed: None,
            moving_scrolls: Vec::new(),
            pixel_scroll: None,
            drag: None,
        }
    }
}

impl Tree {
    pub fn content_height(&self) -> f32 {
        self.root.borrow().geometry.content_height + 48.0
    }

    pub fn mount(&mut self, batch: MountBatch, images: &Images) {
        if self.pressed.is_some_and(|click| click.recycled)
            && (!batch.ranges.is_empty() || !batch.ops.is_empty() || !batch.frames.is_empty())
        {
            self.pressed = None;
        }
        // A list reconfiguration in this turn can invalidate the acknowledged window.
        for range in batch.ranges {
            if let Some(node) = self.nodes.get(&range.id)
                && let Some(list) = &mut node.borrow_mut().list
            {
                list.commit(range.rows);
            }
        }
        for op in batch.ops {
            match op {
                Mutation::Create(id, kind) => {
                    self.nodes.insert(id, Node::new(id, kind));
                }
                Mutation::Forget(id) => {
                    self.nodes.remove(&id);
                }
                Mutation::Insert(parent, child, index) => {
                    self.nodes[&parent]
                        .borrow_mut()
                        .children
                        .insert(index, self.nodes[&child].clone());
                }
                Mutation::Remove(parent, index) => {
                    self.nodes[&parent].borrow_mut().children.remove(index);
                }
                Mutation::Set(id, prop) => {
                    self.nodes[&id].borrow_mut().apply(prop, images);
                }
            }
        }
        for (id, geometry) in batch.frames {
            self.nodes[&id].borrow_mut().set_geometry(geometry);
        }
        for (id, text) in batch.text {
            self.nodes[&id].borrow_mut().prepared = Some(text);
        }
    }

    pub fn list_updates(&self, viewport: &Viewport) -> Vec<ListRange> {
        let rect = self.root_rect(viewport);
        let mut updates = Vec::new();
        self.root
            .borrow()
            .collect_ranges(rect, 0.0, viewport.height, &mut updates);
        updates
    }

    fn root_rect(&self, viewport: &Viewport) -> Rect {
        let geometry = self.root.borrow().geometry;
        let width = geometry.frame[2];
        Rect {
            x: (viewport.width - width) * 0.5,
            y: 24.0 - viewport.scroll,
            width,
            height: geometry.content_height,
        }
    }

    pub fn paint(&mut self, canvas: &mut Canvas, viewport: Viewport, now: Instant) -> bool {
        canvas.rect(0.0, 0.0, viewport.width, viewport.height, [16, 22, 34, 255]);
        let elapsed = now
            .duration_since(*self.started.get_or_insert(now))
            .as_secs_f32();
        let rect = self.root_rect(&viewport);
        self.root.borrow().paint(
            canvas,
            rect,
            [0.0, viewport.height],
            (elapsed / 0.55).min(1.0),
        )
    }

    pub fn scroll(
        &mut self,
        input: ScrollInput,
        cursor: Option<[f32; 2]>,
        viewport: &Viewport,
        now: Instant,
    ) -> Option<bool> {
        if self.drag.is_some() {
            return Some(false);
        }
        let select = |tree: &Self| {
            let point = cursor?;
            let rect = tree.root_rect(viewport);
            scroll_hit(&tree.root, rect, point, &|scroll, _| {
                scroll
                    .motion
                    .can_move(
                        input,
                        scroll.height,
                        scroll.max(),
                        scroll.options.line_height,
                    )
                    .then_some(())
            })
            .map(|(id, _, _)| id)
        };
        let target = match input {
            ScrollInput::Pixels { delta, phase } => {
                if matches!(phase, ScrollPhase::Start) {
                    self.pixel_scroll = None;
                }
                if delta == 0.0 {
                    if matches!(phase, ScrollPhase::End) {
                        self.pixel_scroll = None;
                    }
                    return Some(false);
                }
                let target = self
                    .pixel_scroll
                    .filter(|(_, last)| {
                        now.saturating_duration_since(*last) < Duration::from_millis(180)
                    })
                    .map_or_else(|| select(self), |(target, _)| target);
                self.pixel_scroll = (!matches!(phase, ScrollPhase::End)).then_some((target, now));
                target
            }
            _ => select(self),
        }?;
        let Some(node) = self.nodes.get(&target) else {
            return Some(false);
        };
        let mut node = node.borrow_mut();
        let scroll = node.scroll.as_mut().unwrap();
        let max = scroll.max();
        let changed = scroll
            .motion
            .input(input, scroll.height, max, scroll.options, now);
        if changed {
            self.pressed = None;
        }
        if scroll.motion.moving() && !self.moving_scrolls.contains(&target) {
            self.moving_scrolls.push(target);
        }
        Some(changed)
    }

    pub fn advance_scroll(&mut self, now: Instant) -> bool {
        self.moving_scrolls.retain(|id| {
            self.nodes
                .get(id)
                .is_some_and(|node| node.borrow_mut().scroll.as_mut().unwrap().motion.tick(now))
        });
        !self.moving_scrolls.is_empty()
    }

    pub fn scrollbar(&mut self, event: PointerEvent, viewport: &Viewport) -> Option<bool> {
        let (point, id, rect, anchor) = match event {
            PointerEvent::Press(point) => {
                let (id, rect, anchor) = scroll_hit(
                    &self.root,
                    self.root_rect(viewport),
                    point,
                    &|scroll, rect| scroll.bar(rect)?.grab(point),
                )?;
                self.pressed = None;
                self.drag = Some((id, rect, anchor));
                (point, id, rect, anchor)
            }
            PointerEvent::Move(point) => {
                let (id, rect, anchor) = self.drag?;
                (point, id, rect, anchor)
            }
            PointerEvent::Release(_) | PointerEvent::Cancel => {
                self.drag.take()?;
                return Some(false);
            }
        };
        let changed = self.nodes.get(&id).is_some_and(|node| {
            let mut node = node.borrow_mut();
            let scroll = node.scroll.as_mut().unwrap();
            let max = scroll.max();
            scroll
                .bar(rect)
                .is_some_and(|bar| scroll.motion.jump(bar.offset(point[1], anchor), max))
        });
        Some(changed)
    }

    pub fn pointer(&mut self, event: PointerEvent, viewport: &Viewport) -> Option<Click> {
        let position = match event {
            PointerEvent::Press(position) | PointerEvent::Release(position) => position,
            PointerEvent::Move(_) => return None,
            PointerEvent::Cancel => {
                self.pressed = None;
                self.pixel_scroll = None;
                return None;
            }
        };
        let hit = pick(&self.root, self.root_rect(viewport), position, false);
        if matches!(event, PointerEvent::Press(_)) {
            self.pressed = hit;
            return None;
        }
        let pressed = self.pressed.take()?;
        hit.filter(|click| *click == pressed)
    }
}

fn pick(node: &NodeRef, rect: Rect, position: [f32; 2], recycled: bool) -> Option<Click> {
    if !rect.contains(position) {
        return None;
    }
    let current = node.borrow();
    if current.kind == Kind::Button {
        return Some(Click {
            id: current.id,
            recycled,
        });
    }
    let (child, rect) = current.child_at(rect, position)?;
    pick(
        child,
        rect,
        position,
        recycled || current.kind == Kind::List,
    )
}

fn scroll_hit<T>(
    node: &NodeRef,
    rect: Rect,
    point: [f32; 2],
    test: &impl Fn(&NativeScroll, Rect) -> Option<T>,
) -> Option<(NodeId, Rect, T)> {
    if !rect.contains(point) {
        return None;
    }
    let node = node.borrow();
    if let Some((child, rect)) = node.child_at(rect, point)
        && let Some(hit) = scroll_hit(child, rect, point, test)
    {
        return Some(hit);
    }
    test(node.scroll.as_ref()?, rect).map(|hit| (node.id, rect, hit))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nested() -> (Tree, Viewport) {
        use crate::{bundle::Bundle, layout::EngineLayout, mount::Prop};
        let mut tree = Tree::default();
        let bundle = Bundle::open(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let images = Images::new(bundle).unwrap();
        let batch = EngineLayout::default().commit(
            vec![
                Mutation::Create(1, Kind::Scroll),
                Mutation::Set(1, Prop::ScrollHeight(120.0)),
                Mutation::Create(2, Kind::Scroll),
                Mutation::Set(2, Prop::ScrollHeight(80.0)),
                Mutation::Create(3, Kind::List),
                Mutation::Set(3, Prop::List(1000, 32.0)),
                Mutation::Create(4, Kind::Image),
                Mutation::Insert(ROOT, 1, 0),
                Mutation::Insert(1, 2, 0),
                Mutation::Insert(2, 3, 0),
                Mutation::Insert(1, 4, 1),
            ],
            Vec::new(),
        );
        tree.mount(batch, &images);
        (
            tree,
            Viewport {
                width: 640.0,
                height: 480.0,
                scroll: 0.0,
            },
        )
    }

    fn offset(tree: &Tree, id: NodeId) -> f32 {
        tree.nodes[&id]
            .borrow()
            .scroll
            .as_ref()
            .unwrap()
            .motion
            .position()
    }

    #[test]
    fn nested_motion_latches_touchpad_and_bubbles_new_wheel_notches_at_edges() {
        let (mut tree, vp) = nested();
        let now = Instant::now();
        let inside = Some([100.0, 50.0]);
        let outside = Some([100.0, 300.0]);
        let pixels = |delta, phase| ScrollInput::Pixels { delta, phase };
        assert_eq!(
            tree.scroll(ScrollInput::Wheel(1.0), inside, &vp, now),
            Some(true)
        );
        assert_eq!(offset(&tree, 2), 52.0);
        assert_eq!(offset(&tree, 1), 0.0);

        tree.scroll(pixels(0.0, ScrollPhase::Start), inside, &vp, now);
        assert_eq!(
            tree.scroll(pixels(40_000.0, ScrollPhase::Move), inside, &vp, now),
            Some(true)
        );
        assert_eq!(offset(&tree, 2), 31_920.0);
        assert_eq!(
            tree.scroll(pixels(-5.5, ScrollPhase::Move), outside, &vp, now),
            Some(true)
        );
        assert_eq!(offset(&tree, 2), 31_914.5);
        assert_eq!(
            tree.scroll(pixels(12.0, ScrollPhase::Move), inside, &vp, now),
            Some(true)
        );
        assert_eq!(
            tree.scroll(pixels(12.0, ScrollPhase::Move), inside, &vp, now),
            Some(false)
        );
        assert_eq!(offset(&tree, 1), 0.0);
        tree.scroll(pixels(0.0, ScrollPhase::End), inside, &vp, now);
        assert_eq!(
            tree.scroll(ScrollInput::Wheel(1.0), inside, &vp, now),
            Some(true)
        );
        assert_eq!(offset(&tree, 1), 52.0);
        assert_eq!(
            tree.scroll(ScrollInput::Wheel(1.0), outside, &vp, now),
            None
        );
        assert_eq!(
            tree.scroll(ScrollInput::Wheel(2.0), inside, &vp, now),
            Some(true)
        );
        assert_eq!(tree.scroll(ScrollInput::Wheel(1.0), inside, &vp, now), None);
    }

    #[test]
    fn nested_scrollbar_drag_only_requests_rows_inside_its_viewport() {
        let (mut tree, vp) = nested();
        let ranges = tree.list_updates(&vp);
        assert_eq!(ranges[0].rows, 0..5);
        assert!(
            tree.scrollbar(PointerEvent::Press([609.0, 35.0]), &vp)
                .is_some()
        );
        assert_eq!(
            tree.scrollbar(PointerEvent::Move([609.0, 160.0]), &vp),
            Some(true)
        );
        assert_eq!(
            tree.scrollbar(PointerEvent::Release([609.0, 160.0]), &vp),
            Some(false)
        );
        assert_eq!(offset(&tree, 1), 0.0);
        let ranges = tree.list_updates(&vp);
        assert_eq!(ranges[0].rows, 995..1000);
        assert_eq!(tree.scrollbar(PointerEvent::Move([609.0, 30.0]), &vp), None);
    }

    #[test]
    fn image_fits_preserve_or_fill_aspect_ratio() {
        let bounds = [10.0, 20.0, 100.0, 100.0];
        assert_eq!(
            image_geometry(bounds, [200, 100], Fit::Contain),
            ([10.0, 45.0, 100.0, 50.0], [0.0, 0.0, 1.0, 1.0])
        );
        assert_eq!(
            image_geometry(bounds, [200, 100], Fit::Cover),
            (bounds, [0.25, 0.0, 0.5, 1.0])
        );
        assert_eq!(
            image_geometry(bounds, [200, 100], Fit::Fill),
            (bounds, [0.0, 0.0, 1.0, 1.0])
        );
    }
}
