use std::{
    collections::VecDeque, error::Error, io, rc::Rc, sync::mpsc::TryRecvError, time::Instant,
};

use shobui::{Canvas, INITIAL_WIDTH, PointerEvent, View, Viewport, scroll::ScrollInput};

use crate::{
    assets::{Images, Redraw},
    bundle::Bundle,
    layout::content_width,
    mount::{Input, MountBatch},
    native::{Click, Tree},
    quickjs::Engine,
};

pub struct JsView {
    tree: Tree,
    images: Rc<Images>,
    engine: Engine,
    busy: bool,
    revision: u64,
    requested_width: f32,
    clicks: VecDeque<(Click, u64)>,
}

impl JsView {
    pub fn load(bundle: Bundle, entry: (String, Vec<u8>)) -> io::Result<Self> {
        let images = Images::new(bundle.clone())?;
        let engine = Engine::start(bundle, entry)?;
        Ok(Self {
            tree: Tree::default(),
            images,
            engine,
            busy: true,
            revision: 0,
            requested_width: content_width(INITIAL_WIDTH),
            clicks: VecDeque::new(),
        })
    }

    fn mount(&mut self, batch: MountBatch) {
        if !batch.ops.is_empty() || !batch.ranges.is_empty() || !batch.frames.is_empty() {
            self.revision += 1;
        }
        self.tree.mount(batch, &self.images);
        self.busy = false;
    }

    fn send(&mut self, input: Input) -> io::Result<()> {
        self.engine
            .input
            .send(input)
            .map_err(|_| io::Error::other("JavaScript engine stopped"))?;
        self.busy = true;
        Ok(())
    }

    fn dispatch_click(&mut self) -> io::Result<()> {
        if !self.busy {
            while let Some((click, revision)) = self.clicks.pop_front() {
                // Recycled nodes keep their ID when rebound to a different item.
                if !click.recycled || revision == self.revision {
                    return self.send(Input::Click(click.id));
                }
            }
        }
        Ok(())
    }
}

impl View for JsView {
    fn set_redraw(&mut self, redraw: Redraw) {
        self.images.set_redraw(redraw.clone());
        let _ = self.engine.redraw.set(redraw);
    }

    fn content_height(&self, _width: f32) -> f32 {
        self.tree.content_height()
    }

    fn scroll(
        &mut self,
        input: ScrollInput,
        cursor: Option<[f32; 2]>,
        viewport: &Viewport,
        now: Instant,
    ) -> Option<bool> {
        self.tree.scroll(input, cursor, viewport, now)
    }

    fn advance_scroll(&mut self, now: Instant) -> bool {
        self.tree.advance_scroll(now)
    }

    fn prepare(&mut self, viewport: &Viewport) -> Result<(), Box<dyn Error>> {
        if self.busy {
            match self.engine.batches.try_recv() {
                Ok(batch) => self.mount(batch?),
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => {
                    return Err(io::Error::other("JavaScript engine stopped").into());
                }
            }
        }
        self.dispatch_click()?;
        if !self.busy {
            let width = content_width(viewport.width);
            if self.requested_width != width {
                self.requested_width = width;
                self.send(Input::Resize(viewport.width))?;
                return Ok(());
            }
            // There is at most one turn in flight. Compute only the latest viewport;
            // scrolling during a slow turn never queues obsolete list ranges.
            let ranges = self.tree.list_updates(viewport);
            if !ranges.is_empty() {
                self.send(Input::Ranges(ranges))?;
            }
        }
        Ok(())
    }

    fn paint(&mut self, canvas: &mut Canvas, viewport: Viewport, now: Instant) -> bool {
        self.tree.paint(canvas, viewport, now)
    }

    fn pointer(&mut self, event: PointerEvent, viewport: Viewport) -> Result<bool, Box<dyn Error>> {
        if let Some(redraw) = self.tree.scrollbar(event, &viewport) {
            return Ok(redraw);
        }
        if let Some(click) = self.tree.pointer(event, &viewport) {
            self.clicks.push_back((click, self.revision));
            self.dispatch_click()?;
            return Ok(true);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{Kind, NodeRef};
    use std::{path::Path, time::Duration};

    fn find(node: &NodeRef, text: &str) -> Option<NodeRef> {
        let n = node.borrow();
        if n.kind == Kind::Text && n.text == text {
            return Some(node.clone());
        }
        n.children.iter().find_map(|child| find(child, text))
    }

    fn find_list(node: &NodeRef) -> Option<NodeRef> {
        let n = node.borrow();
        if n.kind == Kind::List {
            return Some(node.clone());
        }
        n.children.iter().find_map(find_list)
    }

    fn bundle() -> Bundle {
        Bundle::open(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist")))
            .expect("build the Vite UI before running tests")
    }

    fn demo() -> JsView {
        let bundle = bundle();
        let entry = bundle.entry().unwrap();
        let mut app = JsView::load(bundle, entry).unwrap();
        complete(&mut app);
        app
    }

    fn viewport(scroll: f32) -> Viewport {
        Viewport {
            width: 640.0,
            height: 480.0,
            scroll,
        }
    }

    fn click(app: &mut JsView, button: [f32; 2]) {
        app.pointer(PointerEvent::Press(button), viewport(0.0))
            .unwrap();
        app.pointer(PointerEvent::Release(button), viewport(0.0))
            .unwrap();
    }

    fn complete(app: &mut JsView) {
        assert!(app.busy);
        let batch = app
            .engine
            .batches
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        app.mount(batch);
    }

    #[test]
    fn solid_updates_the_existing_label_after_a_click() {
        let mut app = demo();
        let root = app.tree.root.clone();
        let heading = find(&root, "Hello, world!").unwrap();
        let prefix = find(&root, "Count: ").unwrap();
        let count = find(&root, "0").unwrap();
        let height = app.content_height(640.0);
        let button = [100.0, 150.0];
        app.pointer(PointerEvent::Press(button), viewport(0.0))
            .unwrap();
        app.pointer(PointerEvent::Release([0.0, 0.0]), viewport(0.0))
            .unwrap();
        assert!(!app.busy);
        for expected in ["1", "2"] {
            click(&mut app, button);
            complete(&mut app);
            assert_eq!(count.borrow().text, expected);
            assert!(Rc::ptr_eq(&count, &find(&root, expected).unwrap()));
            assert!(Rc::ptr_eq(&prefix, &find(&root, "Count: ").unwrap()));
            assert!(Rc::ptr_eq(&heading, &find(&root, "Hello, world!").unwrap()));
            assert_eq!(app.content_height(640.0), height);
        }
    }

    #[test]
    fn loads_renderer_chunk_and_its_data_on_click() {
        let mut app = demo();
        let root = app.tree.root.clone();
        let description = "QuickJS runs the Solid UI. Rust draws it with wgpu. This panel and its assets load on demand.";
        assert!(find(&root, description).is_none());
        click(&mut app, [100.0, 444.0]);
        complete(&mut app);
        assert!(find(&root, description).is_some());
    }

    #[test]
    fn distant_rows_rebind_without_recreating_existing_cells() {
        let mut app = demo();
        let list = find_list(&app.tree.root).unwrap();
        app.prepare(&viewport(640.0)).unwrap();
        complete(&mut app);
        let first = list.borrow().children.clone();
        assert!(first.len() >= 8 && first.len() <= 14);
        assert!(find(&list, "5  /  Vector images").is_some());
        let bottom = app.content_height(640.0) - 480.0;
        app.prepare(&viewport(bottom)).unwrap();
        complete(&mut app);
        let last = list.borrow().children.clone();
        assert!(last.len() <= 14);
        assert!(first.iter().zip(&last).all(|(a, b)| Rc::ptr_eq(a, b)));
        assert!(find(&last[999 % last.len()], "1000  /  Remote images").is_some());
        app.prepare(&viewport(640.0)).unwrap();
        complete(&mut app);
        assert!(find(&list, "5  /  Vector images").is_some());
    }

    #[test]
    fn queued_click_does_not_activate_a_recycled_row_after_rebinding() {
        let source = br#"
            const h = globalThis.__shobuiHost, root = globalThis.__shobuiRoot;
            const list = h.create('ui-list'), label = h.create('#text');
            h.list(list, 1000, 64); h.insert(root, list, 0);
            for (let i = 0; i < 5; i++) {
                const cell = h.create('ui-button');
                h.insert(list, cell, i);
                if (i === 0) h.insert(cell, label, 0);
            }
            globalThis.__shobuiClick = () => h.text(label, 'Clicked stale row');
            globalThis.__shobuiRanges = ([range]) => h.text(label, 'Bound ' + range[1]);
        "#;
        let mut app = JsView::load(bundle(), ("assets/test.js".into(), source.to_vec())).unwrap();
        complete(&mut app);
        let root = app.tree.root.clone();
        let initial = Viewport {
            height: 96.0,
            ..viewport(0.0)
        };
        app.prepare(&initial).unwrap();
        complete(&mut app);
        let far = Viewport {
            height: 96.0,
            ..viewport(6_424.0)
        };
        app.prepare(&far).unwrap();
        click(&mut app, [100.0, 35.0]);
        complete(&mut app);
        app.prepare(&far).unwrap();
        assert!(find(&root, "Bound 98").is_some());
        assert!(!app.busy);
    }

    #[test]
    fn grid_hit_testing_uses_the_engine_commit_after_resize() {
        let source = br#"
            const h = globalThis.__shobuiHost, root = globalThis.__shobuiRoot;
            const grid = h.create('ui-column');
            h.layout(grid, { display: 'grid', gridTemplateColumns: 'repeat(2, 1fr)', gap: 0 });
            h.insert(root, grid, 0);
            const labels = new Map();
            for (let i = 0; i < 2; i++) {
                const button = h.create('ui-button'), label = h.create('#text');
                labels.set(button.id, [label, i]);
                h.insert(button, label, 0);
                h.insert(grid, button, i);
            }
            globalThis.__shobuiClick = id => {
                const [label, index] = labels.get(id);
                h.text(label, index === 0 ? 'Left button' : 'Right button');
            };
        "#;
        let mut app = JsView::load(bundle(), ("assets/test.js".into(), source.to_vec())).unwrap();
        complete(&mut app);
        let root = app.tree.root.clone();
        click(&mut app, [250.0, 35.0]);
        complete(&mut app);
        assert!(find(&root, "Left button").is_some());
        assert!(find(&root, "Right button").is_none());

        let narrow = || Viewport {
            width: 384.0,
            ..viewport(0.0)
        };
        app.prepare(&narrow()).unwrap();
        complete(&mut app);
        app.pointer(PointerEvent::Press([250.0, 35.0]), narrow())
            .unwrap();
        app.pointer(PointerEvent::Release([250.0, 35.0]), narrow())
            .unwrap();
        complete(&mut app);
        assert!(find(&root, "Right button").is_some());
    }

    #[test]
    fn slow_js_does_not_block_native_frames_or_enqueue_scroll_history() {
        let source = br#"
            const h = globalThis.__shobuiHost, root = globalThis.__shobuiRoot;
            const button = h.create('ui-button'), label = h.create('#text'), list = h.create('ui-list');
            h.text(label, 'Ready'); h.insert(button, label, 0); h.insert(root, button, 0);
            h.list(list, 1000, 64); h.insert(root, list, 1);
            globalThis.__shobuiClick = () => {
                h.text(label, 'Intermediate');
                const stop = Date.now() + 350;
                while (Date.now() < stop) {}
                Promise.resolve().then(() => h.text(label, 'Committed'));
            };
            globalThis.__shobuiRanges = ([range]) => h.text(label, 'Range ' + range[1]);
        "#;
        let mut app = JsView::load(bundle(), ("assets/test.js".into(), source.to_vec())).unwrap();
        complete(&mut app);
        let root = app.tree.root.clone();
        click(&mut app, [100.0, 35.0]);
        let latest = viewport(6_472.0);
        for scroll in [350.0, 640.0, latest.scroll] {
            let view = viewport(scroll);
            app.prepare(&view).unwrap();
            let mut canvas = Canvas::default();
            app.paint(&mut canvas, view, Instant::now());
            assert!(find(&root, "Ready").is_some());
        }
        complete(&mut app);
        assert!(find(&root, "Committed").is_some());
        app.prepare(&latest).unwrap();
        complete(&mut app);
        assert!(find(&root, "Range 98").is_some());
        app.prepare(&latest).unwrap();
        assert!(!app.busy);
    }
}
