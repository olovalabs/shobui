use std::{
    cell::RefCell,
    collections::HashMap,
    io::{self, Read},
    rc::{Rc, Weak},
    sync::{Arc, Mutex, Weak as SyncWeak, mpsc},
    thread,
    time::Duration,
};

use resvg::usvg;
use shobui::Image;

use crate::bundle::{ASSET_PREFIX, Bundle};
use ureq::{
    Agent,
    config::ConfigBuilder,
    tls::{RootCerts, TlsConfig, TlsProvider},
    typestate::AgentScope,
};

pub type Redraw = Arc<dyn Fn() + Send + Sync>;
type SharedRedraw = Arc<Mutex<Option<Redraw>>>;
type AssetError = Box<dyn std::error::Error + Send + Sync>;
const MAX_DOWNLOAD_BYTES: u64 = 6 * 1024 * 1024;

struct Job {
    state: SyncWeak<Mutex<State>>,
    operation: Operation,
}

enum Operation {
    Load { source: Arc<str>, display: [u32; 2] },
    Resize { tree: Arc<usvg::Tree>, bucket: u32 },
}

enum State {
    Unloaded,
    Loading,
    Raster(Arc<Image>),
    Vector {
        tree: Arc<usvg::Tree>,
        image: Arc<Image>,
        bucket: u32,
        resizing: bool,
    },
    Failed,
}

struct Workers {
    local: mpsc::Sender<Job>,
    remote: mpsc::Sender<Job>,
}

pub struct ImageSlot {
    source: Arc<str>,
    state: Arc<Mutex<State>>,
    workers: Rc<Workers>,
}

impl ImageSlot {
    pub fn visible(&self, width_px: u32, height_px: u32) -> Option<Arc<Image>> {
        if width_px == 0 || height_px == 0 {
            return None;
        }
        let display = [width_px, height_px];
        let mut state = self.state.lock().unwrap();
        match &mut *state {
            State::Unloaded => {
                let sender = if is_remote(&self.source) {
                    &self.workers.remote
                } else {
                    &self.workers.local
                };
                let queued = sender.send(Job {
                    state: Arc::downgrade(&self.state),
                    operation: Operation::Load {
                        source: self.source.clone(),
                        display,
                    },
                });
                *state = if queued.is_ok() {
                    State::Loading
                } else {
                    State::Failed
                };
                None
            }
            State::Raster(image) => Some(image.clone()),
            State::Vector {
                tree,
                image,
                bucket,
                resizing,
            } => {
                if !*resizing {
                    let requested = Image::svg_bucket(tree, display);
                    if requested > *bucket {
                        // Keep the old image visible and retain just one high-water resolution.
                        *bucket = requested;
                        *resizing = self
                            .workers
                            .local
                            .send(Job {
                                state: Arc::downgrade(&self.state),
                                operation: Operation::Resize {
                                    tree: tree.clone(),
                                    bucket: requested,
                                },
                            })
                            .is_ok();
                    }
                }
                Some(image.clone())
            }
            State::Loading | State::Failed => None,
        }
    }
}

pub struct Images {
    sources: RefCell<HashMap<Arc<str>, Weak<ImageSlot>>>,
    workers: Rc<Workers>,
    redraw: SharedRedraw,
}

impl Images {
    pub fn new(bundle: Bundle) -> io::Result<Rc<Self>> {
        Self::with_remote(Agent::new_with_config(http_config().build()), Some(bundle))
    }

    fn with_remote(remote: Agent, bundle: Option<Bundle>) -> io::Result<Rc<Self>> {
        let redraw = SharedRedraw::default();
        let workers = Rc::new(Workers {
            local: start_worker("shobui-images", redraw.clone(), None, bundle)?,
            remote: start_worker("shobui-http-images", redraw.clone(), Some(remote), None)?,
        });
        Ok(Rc::new(Self {
            sources: RefCell::new(HashMap::new()),
            workers,
            redraw,
        }))
    }

    pub fn set_redraw(&self, redraw: Redraw) {
        *self.redraw.lock().unwrap() = Some(redraw);
    }

    pub fn get(&self, source: &str) -> Rc<ImageSlot> {
        let mut sources = self.sources.borrow_mut();
        if let Some(slot) = sources.get(source).and_then(Weak::upgrade) {
            return slot;
        }
        sources.retain(|_, weak| weak.strong_count() > 0);
        let source: Arc<str> = Arc::from(source);
        let slot = Rc::new(ImageSlot {
            source: source.clone(),
            state: Arc::new(Mutex::new(State::Unloaded)),
            workers: self.workers.clone(),
        });
        sources.insert(source, Rc::downgrade(&slot));
        slot
    }
}

fn start_worker(
    name: &str,
    wake: SharedRedraw,
    remote: Option<Agent>,
    bundle: Option<Bundle>,
) -> io::Result<mpsc::Sender<Job>> {
    let (sender, receiver) = mpsc::channel::<Job>();
    thread::Builder::new().name(name.into()).spawn(move || {
        for job in receiver {
            if job.state.strong_count() == 0 {
                continue;
            }
            match job.operation {
                Operation::Load { source, display } => {
                    let loaded = match &remote {
                        Some(agent) => fetch(agent, &source),
                        None if source.starts_with(ASSET_PREFIX) => bundle
                            .as_ref()
                            .ok_or_else(|| AssetError::from("no app bundle is configured"))
                            .and_then(|bundle| Ok(bundle.asset(&source)?)),
                        None => Image::decode_inline(&source),
                    }
                    .and_then(|bytes| decode(&bytes, display));
                    if let Some(state) = job.state.upgrade() {
                        let loaded = report(loaded).unwrap_or(State::Failed);
                        *state.lock().unwrap() = loaded;
                    } else {
                        continue;
                    }
                }
                Operation::Resize { tree, bucket } => {
                    let render = Image::from_svg(&tree, bucket);
                    if let Some(state) = job.state.upgrade() {
                        let render = report(render).map(Arc::new);
                        let mut state = state.lock().unwrap();
                        let State::Vector {
                            image, resizing, ..
                        } = &mut *state
                        else {
                            unreachable!("only loaded SVGs are resized");
                        };
                        if let Some(render) = render {
                            *image = render;
                        }
                        *resizing = false;
                    } else {
                        continue;
                    }
                }
            }
            let redraw = wake.lock().unwrap().clone();
            if let Some(redraw) = redraw {
                redraw();
            }
        }
    })?;
    Ok(sender)
}

fn report<T>(result: Result<T, AssetError>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            eprintln!("Shobui image: {error}");
            None
        }
    }
}

fn decode(bytes: &[u8], display: [u32; 2]) -> Result<State, AssetError> {
    // SVG may start with a BOM, XML declaration or comment, regardless of HTTP MIME type.
    let xml = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if xml.trim_ascii_start().starts_with(b"<") {
        let tree = Image::parse_svg(bytes)?;
        let bucket = Image::svg_bucket(&tree, display);
        let image = Image::from_svg(&tree, bucket)?;
        return Ok(State::Vector {
            tree: Arc::new(tree),
            image: Arc::new(image),
            bucket,
            resizing: false,
        });
    }
    Ok(State::Raster(Arc::new(Image::from_bytes(bytes)?)))
}

fn is_remote(source: &str) -> bool {
    source.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    })
}

fn http_config() -> ConfigBuilder<AgentScope> {
    Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(Duration::from_secs(10)))
        .timeout_connect(Some(Duration::from_secs(3)))
        .max_redirects(4)
}

fn fetch(agent: &Agent, source: &str) -> Result<Vec<u8>, AssetError> {
    if source.len() > 8192 {
        return Err(io::Error::other("image URL is too long").into());
    }
    let https_only = source
        .split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("https"));
    let mut response = agent
        .get(source)
        .config()
        .https_only(https_only)
        .build()
        .call()?;
    if !response.status().is_success() {
        return Err(io::Error::other(format!("image HTTP status {}", response.status())).into());
    }
    let body = response.body_mut();
    let length = body.content_length().unwrap_or(0);
    if length > MAX_DOWNLOAD_BYTES {
        return Err(io::Error::other("remote image is larger than 6 MiB").into());
    }
    let mut bytes = Vec::with_capacity(length as usize);
    body.as_reader()
        .take(MAX_DOWNLOAD_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
        return Err(io::Error::other("remote image is larger than 6 MiB").into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::{TcpListener, TcpStream},
    };

    const PNG: &[u8] = include_bytes!("../ui/src/landscape.png");
    const SVG: &[u8] = br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10"><path d="M0 0h8v10H0z"/></svg>"#;
    const WAIT: Duration = Duration::from_secs(3);

    fn fixture(serve: impl FnOnce(TcpStream) + Send + 'static) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/asset", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(WAIT)).unwrap();
            socket.set_write_timeout(Some(WAIT)).unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with("GET /asset HTTP/1.1"));
            loop {
                line.clear();
                assert!(reader.read_line(&mut line).unwrap() != 0);
                if line == "\r\n" {
                    break;
                }
            }
            serve(socket);
        });
        (url, server)
    }

    fn respond(mut socket: TcpStream, content_type: &str, payload: &[u8]) {
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", payload.len()).unwrap();
        socket.write_all(payload).unwrap();
    }

    fn fixture_agent() -> Agent {
        Agent::new_with_config(http_config().proxy(None).build())
    }

    fn watched() -> (Rc<Images>, mpsc::Receiver<()>) {
        let images = Images::with_remote(fixture_agent(), None).unwrap();
        let (tx, rx) = mpsc::channel();
        images.set_redraw(Arc::new(move || {
            let _ = tx.send(());
        }));
        (images, rx)
    }

    #[test]
    fn remote_raster_deduplicates_visible_requests_and_wakes_window() {
        let (url, server) = fixture(|socket| respond(socket, "image/png", PNG));
        let (images, redraw) = watched();
        let first = images.get(&url);
        let second = images.get(&url);
        assert!(Rc::ptr_eq(&first, &second));
        assert!(first.visible(320, 84).is_none());
        redraw.recv_timeout(WAIT).unwrap();
        let first = first.visible(320, 84).unwrap();
        let second = second.visible(640, 168).unwrap();
        assert_eq!(first.size(), [320, 84]);
        assert!(Arc::ptr_eq(&first, &second));
        server.join().unwrap();
    }

    #[test]
    fn local_svg_can_render_and_resize_while_remote_svg_waits() {
        let (started, incoming) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let (url, server) = fixture(move |socket| {
            started.send(()).unwrap();
            wait.recv_timeout(WAIT * 3).unwrap();
            respond(socket, "application/octet-stream", SVG);
        });
        let (images, redraw) = watched();
        let remote = images.get(&url);
        assert!(remote.visible(100, 50).is_none());
        incoming.recv_timeout(WAIT).unwrap();
        let local = images.get("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 20 10'%3E%3Cpath d='M0 0h8v10H0z'/%3E%3C/svg%3E");
        assert!(local.visible(100, 50).is_none());
        redraw.recv_timeout(WAIT).unwrap();
        let image = local.visible(110, 55).unwrap();
        assert_eq!(image.size(), [128, 64]);
        assert!(Arc::ptr_eq(&image, &local.visible(200, 100).unwrap()));
        redraw.recv_timeout(WAIT).unwrap();
        let larger = local.visible(200, 100).unwrap();
        assert_eq!(larger.size(), [256, 128]);
        assert!(Arc::ptr_eq(&larger, &local.visible(100, 50).unwrap()));
        release.send(()).unwrap();
        redraw.recv_timeout(WAIT).unwrap();
        assert_eq!(remote.visible(100, 50).unwrap().size(), [128, 64]);
        server.join().unwrap();
    }

    #[test]
    fn rejects_oversized_chunked_response_without_content_length() {
        let (url, server) = fixture(|mut socket| {
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")
                .unwrap();
            let data = [b'a'; 16 * 1024];
            for _ in 0..=MAX_DOWNLOAD_BYTES / data.len() as u64 {
                if socket
                    .write_all(b"4000\r\n")
                    .and_then(|_| socket.write_all(&data))
                    .and_then(|_| socket.write_all(b"\r\n"))
                    .is_err()
                {
                    return;
                }
            }
            let _ = socket.write_all(b"0\r\n\r\n");
        });
        let error = fetch(&fixture_agent(), &url).unwrap_err();
        assert!(error.to_string().contains("larger than 6 MiB"));
        server.join().unwrap();
    }
}
