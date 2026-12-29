use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io,
    rc::Rc,
    sync::{
        Arc, OnceLock, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

use rquickjs::{
    Array, CatchResultExt, Class, Context, Ctx, Exception, Function, JsLifetime, Module, Object,
    Runtime, TypedArray, class::Trace, function::Func,
};
use shobui::{Font, decode_data_url};

use crate::{
    assets::Redraw,
    bundle::{ASSET_PREFIX, Bundle, RelativeModules},
    layout::EngineLayout,
    layout_style,
    mount::{Input, ListRange, MountBatch, Mutation, NodeId, Prop, ROOT},
    native::{Fit, Kind, Tone},
};

pub struct Engine {
    pub input: mpsc::Sender<Input>,
    pub batches: mpsc::Receiver<io::Result<MountBatch>>,
    pub redraw: Arc<OnceLock<Redraw>>,
    stop: Arc<AtomicBool>,
}

impl Engine {
    pub fn start(bundle: Bundle, entry: (String, Vec<u8>)) -> io::Result<Self> {
        let (input, events) = mpsc::channel();
        let (mounts, batches) = mpsc::channel();
        let redraw = Arc::new(OnceLock::<Redraw>::new());
        let wake = redraw.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let interrupt = stop.clone();
        thread::Builder::new()
            .name("shobui-js".into())
            .spawn(move || {
                let publish = |batch| {
                    if mounts.send(batch).is_err() {
                        return false;
                    }
                    if let Some(redraw) = wake.get() {
                        redraw();
                    }
                    true
                };
                if let Err(error) = run(bundle, entry, events, interrupt, &publish) {
                    publish(Err(error));
                }
            })?;
        Ok(Self {
            input,
            batches,
            redraw,
            stop,
        })
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn run(
    bundle: Bundle,
    (name, source): (String, Vec<u8>),
    events: mpsc::Receiver<Input>,
    stop: Arc<AtomicBool>,
    publish: &impl Fn(io::Result<MountBatch>) -> bool,
) -> io::Result<()> {
    let runtime = Runtime::new().map_err(js_error)?;
    runtime.set_memory_limit(64 * 1024 * 1024);
    runtime.set_interrupt_handler(Some(Box::new(move || stop.load(Ordering::Relaxed))));
    runtime.set_loader(RelativeModules, bundle.clone());
    let context = Context::full(&runtime).map_err(js_error)?;
    let ops = Rc::new(RefCell::new(Vec::new()));
    turn(&context, |ctx| {
        install(ctx, &ops, bundle)?;
        Module::evaluate(ctx.clone(), name, source)?.finish::<()>()
    })?;
    let mut layout = EngineLayout::default();
    if !publish(Ok(layout.commit(ops.take(), Vec::new()))) {
        return Ok(());
    }
    for event in events {
        turn(&context, |ctx| match &event {
            Input::Click(id) => ctx
                .globals()
                .get::<_, Function>("__shobuiClick")?
                .call((*id,)),
            Input::Ranges(ranges) => dispatch_ranges(ctx, ranges),
            Input::Resize(_) => Ok(()),
        })?;
        let ranges = match event {
            Input::Ranges(ranges) => ranges,
            Input::Click(_) => Vec::new(),
            Input::Resize(width) => {
                layout.resize(width);
                Vec::new()
            }
        };
        if !publish(Ok(layout.commit(ops.take(), ranges))) {
            break;
        }
    }
    Ok(())
}

fn turn(
    context: &Context,
    call: impl for<'js> FnOnce(&Ctx<'js>) -> rquickjs::Result<()>,
) -> io::Result<()> {
    context.with(|ctx| {
        call(&ctx).catch(&ctx).map_err(js_error)?;
        ctx.drain_jobs().map_err(|error| {
            io::Error::other(match error.into_value(&ctx) {
                Ok(value) => format!("JavaScript job failed: {value:?}"),
                Err(_) => error.to_string(),
            })
        })
    })
}

fn js_error(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

fn dispatch_ranges(ctx: &Ctx<'_>, ranges: &[ListRange]) -> rquickjs::Result<()> {
    let args = Array::new(ctx.clone())?;
    for (i, range) in ranges.iter().enumerate() {
        let item = Array::new(ctx.clone())?;
        item.set(0, range.id)?;
        item.set(1, range.rows.start)?;
        item.set(2, range.rows.end)?;
        args.set(i, item)?;
    }
    ctx.globals()
        .get::<_, Function>("__shobuiRanges")?
        .call((args,))
}

type Ops = Rc<RefCell<Vec<Mutation>>>;

#[derive(Trace, JsLifetime)]
#[rquickjs::class]
struct Handle {
    id: NodeId,
    #[qjs(skip_trace)]
    kind: Kind,
    #[qjs(skip_trace)]
    children: Cell<usize>,
    #[qjs(skip_trace)]
    ops: Ops,
}

#[rquickjs::methods]
impl Handle {
    #[qjs(get, rename = "id")]
    fn id(&self) -> NodeId {
        self.id
    }
}

impl Handle {
    fn new(id: NodeId, kind: Kind, ops: &Ops) -> Self {
        Self {
            id,
            kind,
            children: Cell::new(0),
            ops: ops.clone(),
        }
    }

    fn set(&self, prop: Prop) {
        self.ops.borrow_mut().push(Mutation::Set(self.id, prop));
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if self.id != ROOT {
            self.ops.borrow_mut().push(Mutation::Forget(self.id));
        }
    }
}

fn install<'js>(ctx: &Ctx<'js>, ops: &Ops, bundle: Bundle) -> rquickjs::Result<()> {
    let bridge = Object::new(ctx.clone())?;
    let files = bundle.clone();
    bridge.set(
        "readAsset",
        Func::from(move |ctx: Ctx<'js>, url: String| {
            let bytes = files
                .asset(&url)
                .map_err(|err| Exception::throw_message(&ctx, &err.to_string()))?;
            TypedArray::new(ctx, bytes)
        }),
    )?;
    let files = bundle.clone();
    bridge.set(
        "readTextAsset",
        Func::from(move |ctx: Ctx<'js>, url: String| {
            let bytes = files
                .asset(&url)
                .map_err(|err| Exception::throw_message(&ctx, &err.to_string()))?;
            String::from_utf8(bytes).map_err(|err| Exception::throw_message(&ctx, &err.to_string()))
        }),
    )?;
    let next = Cell::new(ROOT + 1);
    let writes = ops.clone();
    bridge.set(
        "create",
        Func::from(move |ctx: Ctx<'js>, tag: String| {
            let kind = match tag.as_str() {
                "ui-column" => Kind::Column,
                "ui-panel" => Kind::Panel,
                "ui-text" => Kind::Label,
                "ui-button" => Kind::Button,
                "ui-image" => Kind::Image,
                "ui-list" => Kind::List,
                "ui-scroll" => Kind::Scroll,
                "#text" => Kind::Text,
                _ => return Err(Exception::throw_type(&ctx, "unknown native element")),
            };
            let id = next.get();
            next.set(
                id.checked_add(1)
                    .ok_or_else(|| Exception::throw_range(&ctx, "too many native nodes"))?,
            );
            let node = Class::instance(ctx, Handle::new(id, kind, &writes))?;
            writes.borrow_mut().push(Mutation::Create(id, kind));
            Ok(node)
        }),
    )?;
    bridge.set(
        "insert",
        Func::from(
            |ctx: Ctx<'js>, parent: Class<'js, Handle>, child: Class<'js, Handle>, index: usize| {
                let parent = parent.borrow();
                let count = parent.children.get();
                if index > count {
                    return Err(Exception::throw_range(
                        &ctx,
                        "native insert index out of bounds",
                    ));
                }
                let id = child.borrow().id;
                parent.children.set(count + 1);
                parent
                    .ops
                    .borrow_mut()
                    .push(Mutation::Insert(parent.id, id, index));
                Ok(())
            },
        ),
    )?;
    bridge.set(
        "remove",
        Func::from(|ctx: Ctx<'js>, parent: Class<'js, Handle>, index: usize| {
            let parent = parent.borrow();
            let count = parent.children.get();
            if index >= count {
                return Err(Exception::throw_range(
                    &ctx,
                    "native remove index out of bounds",
                ));
            }
            parent.children.set(count - 1);
            parent
                .ops
                .borrow_mut()
                .push(Mutation::Remove(parent.id, index));
            Ok(())
        }),
    )?;

    let fonts = RefCell::new(HashMap::<String, Weak<Font>>::new());
    bridge.set(
        "font",
        Func::from(
            move |ctx: Ctx<'js>, node: Class<'js, Handle>, source: Option<String>| {
                let face = if let Some(source) = source {
                    let mut fonts = fonts.borrow_mut();
                    if let Some(font) = fonts.get(&source).and_then(Weak::upgrade) {
                        Some(font)
                    } else {
                        let bytes = if source.starts_with(ASSET_PREFIX) {
                            bundle.asset(&source).map_err(Into::into)
                        } else {
                            decode_data_url(&source)
                        };
                        let font = bytes
                            .and_then(|bytes| Ok(Font::from_bytes(bytes)?))
                            .map_err(|error| Exception::throw_type(&ctx, &error.to_string()))?;
                        fonts.retain(|_, face| face.strong_count() > 0);
                        fonts.insert(source, Arc::downgrade(&font));
                        Some(font)
                    }
                } else {
                    None
                };
                node.borrow().set(Prop::Font(face));
                Ok::<(), rquickjs::Error>(())
            },
        ),
    )?;
    bridge.set(
        "list",
        Func::from(|node: Class<'js, Handle>, count: u32, height: f32| {
            node.borrow().set(Prop::List(count as usize, height));
        }),
    )?;
    macro_rules! property {
        ($name:literal, $variant:ident, $ty:ty, $map:expr) => {
            bridge.set(
                $name,
                Func::from(|node: Class<'js, Handle>, value: $ty| {
                    node.borrow().set(Prop::$variant(($map)(value)));
                }),
            )?;
        };
    }
    property!("text", Text, String, |value| value);
    property!("fontSize", FontSize, Option<f32>, |value: Option<f32>| {
        value
            .filter(|n| n.is_finite())
            .unwrap_or(16.0)
            .clamp(6.0, 96.0)
    });
    property!("lineHeight", LineHeight, Option<f32>, |value: Option<
        f32,
    >| value
        .filter(|n| n.is_finite())
        .map(|n| n.clamp(6.0, 256.0)));
    property!("maxLines", MaxLines, Option<u32>, |value: Option<u32>| {
        value.map(|n| n.max(1) as usize)
    });
    property!("image", Image, Option<String>, |value| value);
    property!("imageWidth", ImageWidth, Option<f32>, |value: Option<
        f32,
    >| value
        .filter(|n| n.is_finite())
        .map(|n| n.max(0.0)));
    property!("imageHeight", ImageHeight, Option<f32>, |value: Option<
        f32,
    >| value
        .filter(|n| n.is_finite())
        .unwrap_or(128.0)
        .clamp(0.0, 4096.0));
    property!("imageFit", ImageFit, Option<String>, |value: Option<
        String,
    >| match value.as_deref() {
        Some("cover") => Fit::Cover,
        Some("fill") => Fit::Fill,
        _ => Fit::Contain,
    });
    property!("alt", Alt, Option<String>, Option::unwrap_or_default);
    property!(
        "scrollHeight",
        ScrollHeight,
        Option<f32>,
        |value: Option<f32>| {
            value
                .filter(|n| n.is_finite())
                .unwrap_or(240.0)
                .clamp(1.0, 8192.0)
        }
    );
    property!("scrollbar", Scrollbar, Option<bool>, |value: Option<
        bool,
    >| value
        .unwrap_or(true));
    property!("smoothWheel", SmoothWheel, Option<bool>, |value: Option<
        bool,
    >| value
        .unwrap_or(false));
    property!(
        "wheelLineHeight",
        WheelLineHeight,
        Option<f32>,
        |value: Option<f32>| {
            value
                .filter(|n| n.is_finite() && *n > 0.0)
                .unwrap_or(52.0)
                .min(4096.0)
        }
    );
    property!(
        "tone",
        Tone,
        Option<String>,
        |value: Option<String>| match value.as_deref() {
            Some("accent") => Tone::Accent,
            Some("muted") => Tone::Muted,
            Some("alternate") => Tone::Alternate,
            _ => Tone::Normal,
        }
    );
    bridge.set(
        "layout",
        Func::from(|node: Class<'js, Handle>, style: Option<Object<'js>>| {
            let node = node.borrow();
            let style = match style {
                Some(style) => layout_style::from_js(node.kind, &style)?,
                None => layout_style::defaults(node.kind),
            };
            node.set(Prop::Layout(Box::new(style)));
            Ok::<(), rquickjs::Error>(())
        }),
    )?;
    ctx.globals().set("__shobuiHost", bridge)?;
    ctx.globals().set(
        "__shobuiRoot",
        Class::instance(ctx.clone(), Handle::new(ROOT, Kind::Column, ops))?,
    )
}
