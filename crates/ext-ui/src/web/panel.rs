use super::handle::{self, Rules, Window};
use craft_ext_runtime::host::{AppHost, Code, OpError};
use craft_ext_runtime::runtime::{Outcome, Runtime};
use craft_ext_runtime::web::{BLOCKED, BRIDGE, Page, SCHEME};
use objc2::MainThreadMarker;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::http::{Response, header::CONTENT_TYPE};
use wry::raw_window_handle::HasWindowHandle;
use wry::{PageLoadEvent, Rect, WebView, WebViewBuilder};

const BEAT: Duration = Duration::from_secs(2);
const PATIENCE: Duration = Duration::from_secs(10);
const RELOAD: &str = "craft-web-reload";
const CRASHED: &str = r#"<!doctype html><meta charset="utf-8"><body style="font:13px -apple-system,sans-serif;display:grid;place-content:center;gap:12px;height:100vh;margin:0;text-align:center"><p>This panel stopped working.</p><button onclick="window.ipc.postMessage('craft-web-reload')">Reload</button></body>"#;

pub enum Placement<'a> {
    Docked { parent: &'a dyn HasWindowHandle, bounds: egui::Rect },
    Window { title: &'a str, size: egui::Vec2 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Preparing,
    Loading,
    Live,
    Crashed,
    Refused(String),
}

pub struct WebPanel {
    webview: WebView,
    _window: Option<Window>,
    page: Page,
    state: State,
    rules: Rules,
    loaded: Rc<Cell<bool>>,
    inbox: Rc<RefCell<Vec<String>>>,
    beat: Arc<Mutex<Option<String>>>,
    since: Instant,
    asked: bool,
}

impl WebPanel {
    pub fn open(page: Page, placement: Placement<'_>) -> Result<WebPanel, OpError> {
        let mtm = MainThreadMarker::new().ok_or_else(|| OpError::new(Code::Internal, "web panels open on the main thread"))?;
        let package = page.package();
        let (loaded, inbox) = (Rc::new(Cell::new(false)), Rc::new(RefCell::new(Vec::new())));
        let (on_load, on_message) = (Rc::clone(&loaded), Rc::clone(&inbox));
        let builder = WebViewBuilder::new()
            .with_initialization_script(BRIDGE)
            .with_custom_protocol(SCHEME.to_owned(), move |_, request| {
                let response = match package.serve(&request.uri().to_string()) {
                    Ok((bytes, mime)) => Response::builder().header(CONTENT_TYPE, mime).body(Cow::Owned(bytes)),
                    Err(_) => Response::builder().status(404).body(Cow::Borrowed(&[][..])),
                };
                response.unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..])))
            })
            .with_ipc_handler(move |request| on_message.borrow_mut().push(request.into_body()))
            .with_on_page_load_handler(move |event, _| on_load.set(on_load.get() || matches!(event, PageLoadEvent::Finished)));
        let failed = |e: wry::Error| OpError::new(Code::Internal, format!("the web panel could not open: {e}"));
        let (webview, window) = match placement {
            Placement::Docked { parent, bounds } => (builder.with_bounds(rect(bounds)).build_as_child(&parent).map_err(failed)?, None),
            Placement::Window { title, size } => {
                let window = Window::open(mtm, title, f64::from(size.x), f64::from(size.y))
                    .ok_or_else(|| OpError::new(Code::Internal, "the web panel window could not open"))?;
                (builder.build(&window).map_err(failed)?, Some(window))
            }
        };
        Ok(WebPanel {
            webview,
            _window: window,
            page,
            state: State::Preparing,
            rules: handle::compile(mtm, BLOCKED),
            loaded,
            inbox,
            beat: Arc::default(),
            since: Instant::now(),
            asked: false,
        })
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn set_bounds(&self, bounds: egui::Rect) {
        let _ = self.webview.set_bounds(rect(bounds));
    }

    pub fn pump<A: AppHost>(&mut self, runtime: &mut Runtime<A>, outcomes: &mut Vec<Outcome>) {
        self.advance();
        let messages = std::mem::take(&mut *self.inbox.borrow_mut());
        for text in messages {
            match (text == RELOAD, &self.state) {
                (true, State::Crashed) => self.load(),
                (true, _) => {}
                (false, State::Loading | State::Live) => self.page.post(runtime, &text),
                (false, _) => {}
            }
        }
        for reply in self.page.replies(outcomes) {
            let _ = self.webview.evaluate_script(&reply.script());
        }
    }

    fn advance(&mut self) {
        match self.state {
            State::Preparing => match self.rules.take() {
                Some(Ok(rules)) => {
                    handle::attach(&self.webview, &rules);
                    self.load();
                }
                Some(Err(reason)) => self.state = State::Refused(reason),
                None => {}
            },
            State::Loading if self.loaded.replace(false) => {
                self.state = State::Live;
                self.since = Instant::now();
            }
            State::Loading if self.since.elapsed() > PATIENCE => self.crash(),
            State::Live => self.listen(),
            _ => {}
        }
    }

    fn listen(&mut self) {
        let answer = self.beat.lock().unwrap_or_else(PoisonError::into_inner).take();
        match (self.asked, answer) {
            (true, Some(answer)) if answer == "1" => {
                self.asked = false;
                self.since = Instant::now();
            }
            (true, Some(_)) => self.crash(),
            (true, None) if self.since.elapsed() > PATIENCE => self.crash(),
            (false, _) if self.since.elapsed() > BEAT => {
                let beat = Arc::clone(&self.beat);
                self.asked = true;
                self.since = Instant::now();
                let _ = self
                    .webview
                    .evaluate_script_with_callback("1", move |answer| *beat.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer));
            }
            _ => {}
        }
    }

    fn load(&mut self) {
        self.loaded.set(false);
        self.asked = false;
        self.state = State::Loading;
        self.since = Instant::now();
        let _ = self.webview.load_url(&self.page.url());
    }

    fn crash(&mut self) {
        self.state = State::Crashed;
        self.asked = false;
        let _ = self.webview.load_html(CRASHED);
    }
}

fn rect(bounds: egui::Rect) -> Rect {
    Rect {
        position: LogicalPosition::new(f64::from(bounds.min.x), f64::from(bounds.min.y)).into(),
        size: LogicalSize::new(f64::from(bounds.width()), f64::from(bounds.height())).into(),
    }
}
