//! Author SDK for native helpers. A helper is a normal executable that the app starts out of
//! process. It speaks the plugin worker's protocol (`craft-ext-ipc` frames over the socket the app
//! hands it on stdin), so the app supervises it like any worker: heartbeats, deadlines, Stop all.
//! Write the handler; this crate runs the loop.
//!
//! ```no_run
//! use craft_native::{Host, Hello, Event};
//!
//! fn handle(host: &mut Host, hello: &Hello, event: Event) -> Result<(), String> {
//!     if let Event::Command { .. } = event {
//!         let job = host.start_job("Upscale").map_err(|e| e.to_string())?;
//!         std::thread::spawn(move || {
//!             for step in 0..10 {
//!                 if job.cancelled() { return; }
//!                 job.progress(Some(step as f32 / 10.0), "upscaling");
//!             }
//!             job.finish(craft_native::json!({"tiles": 10}));
//!         });
//!     }
//!     let _ = hello;
//!     Ok(())
//! }
//!
//! fn main() -> std::process::ExitCode {
//!     craft_native::run(handle)
//! }
//! ```
//!
//! The app sends each action as a `run` call and each notification as an event; both reach the
//! handler as an [`Event`]. Arguments and results are JSON carried in one CBOR byte string, the same
//! wire Wasm plugins use. stdin and stdout belong to the app: print nothing yourself; use
//! [`Host::log`].

#![warn(missing_docs)]

use craft_ext_ipc::{Channel, Fault, Level, Message, Reader, Writer};
pub use craft_guest::job::Outcome as JobOutcome;
pub use craft_guest::{CallError, Event};
pub use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const NO_HELLO: &str = "the app has not sent its hello event, so this helper does not know which app it serves and runs nothing";

/// What the app said about itself when it started the helper (its `hello` event). The helper runs
/// no handler until the hello arrives: actions before it fail and events before it are logged and
/// dropped.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hello {
    /// The app id, such as `"photocraft"`.
    pub app: String,
    /// Contracts the app provides, as `(name, level)`.
    pub contracts: Vec<(String, String)>,
}

impl Hello {
    fn from_value(v: &Value) -> Hello {
        let pair = |c: &Value| Some((c.get(0)?.as_str()?.to_owned(), c.get(1)?.as_str()?.to_owned()));
        Hello {
            app: v["app"].as_str().unwrap_or_default().to_owned(),
            contracts: v["contracts"].as_array().map(|a| a.iter().filter_map(pair).collect()).unwrap_or_default(),
        }
    }
}

fn encode(value: &Value) -> Vec<u8> {
    let json = value.to_string().into_bytes();
    let len = json.len() as u64;
    let mut out = Vec::with_capacity(json.len() + 9);
    match len {
        0..24 => out.push(0x40 | len as u8),
        24..0x100 => out.extend([0x58, len as u8]),
        0x100..0x1_0000 => out.extend([&[0x59][..], &(len as u16).to_be_bytes()].concat()),
        0x1_0000..0x1_0000_0000 => out.extend([&[0x5a][..], &(len as u32).to_be_bytes()].concat()),
        _ => out.extend([&[0x5b][..], &len.to_be_bytes()].concat()),
    }
    out.extend_from_slice(&json);
    out
}

fn decode(cbor: &[u8]) -> Result<Value, String> {
    let malformed = || "the app sent something that is not one CBOR byte string holding JSON".to_owned();
    let (&head, rest) = cbor.split_first().ok_or_else(malformed)?;
    if head >> 5 != 2 && head >> 5 != 3 {
        return Err(malformed());
    }
    let (len, body) = match head & 0x1f {
        n @ 0..24 => (u64::from(n), rest),
        info @ 24..=27 => {
            let (len, body) = rest.split_at_checked(1 << (info - 24)).ok_or_else(malformed)?;
            (len.iter().fold(0u64, |acc, &b| (acc << 8) | u64::from(b)), body)
        }
        _ => return Err(malformed()),
    };
    if body.len() as u64 != len {
        return Err(malformed());
    }
    serde_json::from_slice(body).map_err(|e| format!("the app sent something that is not JSON: {e}"))
}

#[derive(Clone)]
struct Out {
    writer: Arc<Mutex<Writer>>,
    next: Arc<AtomicU64>,
}

impl Out {
    fn send(&self, message: &Message) -> Result<(), String> {
        self.writer.lock().unwrap_or_else(PoisonError::into_inner).send(message).map_err(|e| e.to_string())
    }

    fn call(&self, op: &str, args: &Value) -> Result<u64, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        self.send(&Message::Call { id, method: op.to_owned(), args: encode(args) }).map(|()| id)
    }
}

type Cancels = Arc<Mutex<BTreeMap<u64, Arc<AtomicBool>>>>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A background job started with [`Host::start_job`]. Move it to a worker thread; report progress
/// and finish from there. The event that started it has already ended.
pub struct Job {
    id: u64,
    finished: bool,
    out: Out,
    cancel: Arc<AtomicBool>,
    cancels: Cancels,
}

impl Job {
    /// The job's id, as delivered back in the `job` event.
    pub fn id(&self) -> u64 {
        self.id
    }
    /// Whether the person cancelled it. Check this between steps and stop early.
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    /// Reports `fraction` 0..=1 (or `None` while unknown) and a short note.
    pub fn progress(&self, fraction: Option<f32>, note: &str) {
        let _ = self.out.call("job.progress", &json!({"job": self.id, "value": fraction, "note": note}));
    }
    /// Finishes with a result; the plugin's session receives it as a `job` event.
    pub fn finish(mut self, result: Value) {
        self.finished = true;
        let _ = self.out.call("job.finish", &json!({"job": self.id, "result": result}));
    }
    /// Finishes with an error message.
    pub fn fail(mut self, message: &str) {
        self.finished = true;
        let _ = self.out.call("job.finish", &json!({"job": self.id, "error": message}));
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.out.call("job.finish", &json!({"job": self.id, "error": "the helper dropped this job without finishing it"}));
        }
        lock(&self.cancels).remove(&self.id);
    }
}

type Inbox = Receiver<Result<Message, String>>;

/// The app, as seen from inside one event.
pub struct Host {
    inbox: Inbox,
    deferred: VecDeque<Message>,
    out: Out,
    current: Option<u64>,
    cancels: Cancels,
}

impl Host {
    fn next(&mut self) -> Option<Message> {
        self.deferred.pop_front().or_else(|| self.inbox.recv().ok()?.ok())
    }

    /// Calls an app operation, checked against the plugin's grants like any other call.
    pub fn call(&mut self, op: &str, args: Value) -> Result<Value, CallError> {
        let id = self.out.call(op, &args).map_err(|e| CallError::from_reply(-7, e))?;
        loop {
            match self.inbox.recv() {
                Ok(Ok(Message::Reply { id: got, result })) if got == id => {
                    return match result {
                        Ok(bytes) => decode(&bytes).map_err(|e| CallError::from_reply(-7, e)),
                        Err(fault) => Err(CallError::from_reply(fault.code, fault.message)),
                    };
                }
                Ok(Ok(Message::Reply { .. })) => {}
                Ok(Ok(other)) => self.deferred.push_back(other),
                Ok(Err(_)) | Err(_) => return Err(CallError::from_reply(-7, "the app closed the connection".into())),
            }
        }
    }

    /// Writes to the app's plugin console (0 = debug … 3 = error).
    pub fn log(&self, level: i32, text: &str) {
        let level = match level {
            ..=0 => Level::Debug,
            1 => Level::Info,
            2 => Level::Warn,
            _ => Level::Error,
        };
        let _ = self.out.send(&Message::Log { level, text: text.to_owned() });
    }

    /// Reports progress for the current action's own work. The app shows the fraction; the note
    /// goes to the plugin console.
    pub fn progress(&self, fraction: Option<f32>, note: &str) {
        if let Some(id) = self.current {
            let done = fraction.map_or(0, |f| (f.clamp(0.0, 1.0) * 1000.0) as u64);
            let total = if fraction.is_some() { 1000 } else { 0 };
            let _ = self.out.send(&Message::Progress { id, done, total });
        }
        if !note.is_empty() {
            self.log(0, note);
        }
    }

    /// Starts a background job listed in the app's jobs list.
    pub fn start_job(&mut self, label: &str) -> Result<Job, CallError> {
        let id = self.call("job.start", json!({"label": label}))?["job"]
            .as_u64()
            .ok_or_else(|| CallError::from_reply(-7, "job.start returned no id".into()))?;
        let cancel = Arc::new(AtomicBool::new(false));
        lock(&self.cancels).insert(id, cancel.clone());
        Ok(Job { id, finished: false, out: self.out.clone(), cancel, cancels: self.cancels.clone() })
    }
}

/// Runs the protocol on the socket the app handed over on stdin until the app shuts it down.
pub fn run(handler: impl FnMut(&mut Host, &Hello, Event) -> Result<(), String>) -> std::process::ExitCode {
    match Channel::inherited().map_err(|e| e.to_string()).and_then(|channel| serve(channel, handler)) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}

fn listen(mut reader: Reader, out: &Out, cancels: &Cancels, inbox: &Sender<Result<Message, String>>) {
    loop {
        let next = match reader.recv() {
            Ok(Message::Heartbeat { seq }) => match out.send(&Message::Heartbeat { seq }) {
                Ok(()) => continue,
                Err(e) => Err(e),
            },
            Ok(Message::Event { name, payload }) if name == "job.cancel" => {
                let job = decode(&payload).ok().and_then(|v| v["job"].as_u64());
                if let Some(flag) = job.and_then(|id| lock(cancels).get(&id).cloned()) {
                    flag.store(true, Ordering::Relaxed);
                }
                continue;
            }
            Ok(message) => Ok(message),
            Err(e) => Err(e.to_string()),
        };
        let more = matches!(next, Ok(ref m) if *m != Message::Shutdown);
        if inbox.send(next).is_err() || !more {
            return;
        }
    }
}

fn event_of(name: &str, payload: Value) -> Event {
    let value = match payload {
        Value::Object(mut map) => {
            map.entry("event").or_insert_with(|| Value::from(name));
            Value::Object(map)
        }
        other => json!({"event": name, "payload": other}),
    };
    Event::from_value(value)
}

fn action(args: Value) -> Event {
    match args.get("payload") {
        Some(payload) if payload.get("event").is_some() => Event::from_value(payload.clone()),
        payload => Event::from_value(json!({"event": args["kind"], "id": args["contribution"], "params": payload.cloned().unwrap_or(Value::Null)})),
    }
}

/// [`run`] over a channel the caller already holds (for tests: one end of `Channel::pair`).
pub fn serve(mut channel: Channel, mut handler: impl FnMut(&mut Host, &Hello, Event) -> Result<(), String>) -> Result<(), String> {
    channel.hello().map_err(|e| e.to_string())?;
    let (reader, writer) = channel.split();
    let out = Out { writer: Arc::new(Mutex::new(writer)), next: Arc::default() };
    let cancels = Cancels::default();
    let (tx, inbox) = mpsc::channel();
    let listener = std::thread::Builder::new().name("craft-native-listen".into()).spawn({
        let (out, cancels) = (out.clone(), cancels.clone());
        move || listen(reader, &out, &cancels, &tx)
    });
    let listener = listener.map_err(|e| e.to_string())?;
    let mut host = Host { inbox, deferred: VecDeque::new(), out: out.clone(), current: None, cancels };
    let mut hello: Option<Hello> = None;
    while let Some(message) = host.next() {
        match message {
            Message::Shutdown => break,
            Message::Event { name, payload } => {
                let outcome = decode(&payload).and_then(|payload| match name.as_str() {
                    "hello" => {
                        hello = Some(Hello::from_value(&payload));
                        Ok(())
                    }
                    _ => match &hello {
                        Some(hello) => handler(&mut host, hello, event_of(&name, payload)),
                        None => Err(NO_HELLO.to_owned()),
                    },
                });
                if let Err(m) = outcome {
                    host.log(3, &format!("event {name} failed: {m}"));
                }
            }
            Message::Call { id, method, args } => {
                let result = match method.as_str() {
                    "run" => match &hello {
                        Some(hello) => {
                            host.current = Some(id);
                            let ran = decode(&args).and_then(|args| handler(&mut host, hello, action(args)));
                            host.current = None;
                            ran.map(|()| encode(&Value::Null)).map_err(|message| Fault { code: -1, message })
                        }
                        None => Err(Fault { code: -7, message: NO_HELLO.to_owned() }),
                    },
                    _ => Err(Fault { code: -3, message: format!("this helper has no method {method}") }),
                };
                out.send(&Message::Reply { id, result })?;
            }
            Message::Lease(lease) => out.send(&Message::Release { id: lease.id })?,
            _ => {}
        }
    }
    drop(host);
    listener.join().map_err(|_| "the listener thread panicked".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn app_call(app: &mut Channel, expect: &str) -> (u64, Value) {
        match app.recv().unwrap() {
            Message::Call { id, method, args } if method == expect => (id, decode(&args).unwrap()),
            other => panic!("expected a {expect} call, got {other:?}"),
        }
    }

    #[test]
    fn json_rides_in_one_cbor_byte_string_of_any_length() {
        for value in [json!(null), json!({"text": "x".repeat(30)}), json!("y".repeat(300)), json!("z".repeat(70_000))] {
            assert_eq!(decode(&encode(&value)), Ok(value));
        }
        assert_eq!(&encode(&json!(1))[..], &[0x41, b'1']);
        assert!(decode(&[0x82, 0x01]).is_err());
        assert!(decode(&[0x45, b'1']).is_err());
    }

    #[test]
    fn a_command_starts_a_job_that_reports_is_cancelled_and_finishes_after_the_action_replied() {
        let (mut app, helper) = Channel::pair().unwrap();
        let mut worker = None;
        let served = std::thread::spawn(move || {
            serve(helper, |host, hello, event| {
                assert_eq!(hello, &Hello { app: "photocraft".into(), contracts: vec![("photocraft.session".into(), "1.0".into())] });
                match event {
                    Event::Command { id } if id == "upscale" => {
                        let job = host.start_job("Upscale").map_err(|e| e.to_string())?;
                        worker = Some(std::thread::spawn(move || {
                            job.progress(Some(0.5), "half");
                            let start = Instant::now();
                            while !job.cancelled() && start.elapsed() < Duration::from_secs(5) {
                                std::thread::sleep(Duration::from_millis(2));
                            }
                            job.fail("stopped");
                        }));
                        Ok(())
                    }
                    Event::Command { id } => Err(format!("no command {id}")),
                    _ => Err("unexpected event".into()),
                }
            })
            .map(|()| worker.map(|w| w.join()))
        });
        app.hello().unwrap();
        app.send(&Message::Event {
            name: "hello".into(),
            payload: encode(&json!({"app": "photocraft", "contracts": [["photocraft.session", "1.0"]]})),
        })
        .unwrap();
        app.send(&Message::Call { id: 7, method: "run".into(), args: encode(&json!({"contribution": "upscale", "kind": "command", "payload": {}})) })
            .unwrap();
        let (start, args) = app_call(&mut app, "job.start");
        assert_eq!(args, json!({"label": "Upscale"}));
        app.send(&Message::Reply { id: start, result: Ok(encode(&json!({"job": 3}))) }).unwrap();
        let mut seen = Vec::new();
        loop {
            match app.recv().unwrap() {
                Message::Reply { id: 7, result } => {
                    assert_eq!(result, Ok(encode(&Value::Null)));
                    break;
                }
                Message::Call { method, args, .. } => seen.push((method, decode(&args).unwrap())),
                other => panic!("unexpected {other:?}"),
            }
        }
        app.send(&Message::Heartbeat { seq: 5 }).unwrap();
        app.send(&Message::Event { name: "job.cancel".into(), payload: encode(&json!({"job": 3})) }).unwrap();
        app.send(&Message::Call { id: 8, method: "run".into(), args: encode(&json!({"contribution": "sharpen", "kind": "command", "payload": {}})) })
            .unwrap();
        app.send(&Message::Call { id: 9, method: "describe".into(), args: encode(&Value::Null) }).unwrap();
        let mut rest = Vec::new();
        while rest.len() < 3 || !seen.iter().any(|(m, _)| m == "job.finish") {
            match app.recv().unwrap() {
                Message::Call { method, args, .. } => seen.push((method, decode(&args).unwrap())),
                other => rest.push(other),
            }
        }
        app.send(&Message::Shutdown).unwrap();
        assert!(served.join().unwrap().is_ok());
        assert!(seen.contains(&("job.progress".into(), json!({"job": 3, "value": 0.5, "note": "half"}))));
        assert_eq!(
            seen.iter().filter(|(m, _)| m == "job.finish").collect::<Vec<_>>(),
            [&("job.finish".to_owned(), json!({"job": 3, "error": "stopped"}))]
        );
        assert_eq!(
            rest,
            [
                Message::Heartbeat { seq: 5 },
                Message::Reply { id: 8, result: Err(Fault { code: -1, message: "no command sharpen".into() }) },
                Message::Reply { id: 9, result: Err(Fault { code: -3, message: "this helper has no method describe".into() }) },
            ]
        );
    }

    #[test]
    fn nothing_runs_before_the_app_says_hello() {
        let (mut app, helper) = Channel::pair().unwrap();
        let served = std::thread::spawn(move || serve(helper, |_, hello, _| Err(format!("ran for {}", hello.app))));
        app.hello().unwrap();
        app.send(&Message::Event { name: "selection.changed".into(), payload: encode(&json!([1])) }).unwrap();
        assert_eq!(app.recv().unwrap(), Message::Log { level: Level::Error, text: format!("event selection.changed failed: {NO_HELLO}") });
        app.send(&Message::Call { id: 4, method: "run".into(), args: encode(&json!({"contribution": "stamp", "kind": "command", "payload": {}})) })
            .unwrap();
        assert_eq!(app.recv().unwrap(), Message::Reply { id: 4, result: Err(Fault { code: -7, message: NO_HELLO.into() }) });
        app.send(&Message::Event { name: "hello".into(), payload: encode(&json!({"app": "figcraft", "contracts": []})) }).unwrap();
        app.send(&Message::Call { id: 5, method: "run".into(), args: encode(&json!({"contribution": "stamp", "kind": "command", "payload": {}})) })
            .unwrap();
        assert_eq!(app.recv().unwrap(), Message::Reply { id: 5, result: Err(Fault { code: -1, message: "ran for figcraft".into() }) });
        drop(app);
        assert_eq!(served.join().unwrap(), Ok(()));
    }

    #[test]
    fn a_failed_event_is_logged_and_a_closed_app_ends_the_loop() {
        let (mut app, helper) = Channel::pair().unwrap();
        let served = std::thread::spawn(move || serve(helper, |_, _, _| Err("refused".into())));
        app.hello().unwrap();
        app.send(&Message::Event { name: "hello".into(), payload: encode(&json!({"app": "photocraft", "contracts": []})) }).unwrap();
        app.send(&Message::Event { name: "selection.changed".into(), payload: encode(&json!([1])) }).unwrap();
        assert_eq!(app.recv().unwrap(), Message::Log { level: Level::Error, text: "event selection.changed failed: refused".into() });
        drop(app);
        assert_eq!(served.join().unwrap(), Ok(()));
    }
}
