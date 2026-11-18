use crate::error::Error;
use crate::frame::{Channel, Reader, Writer};
use crate::message::{Fault, Level, Message};
use crate::shm::Buffer;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

pub trait Engine {
    fn call(&mut self, method: &str, args: &[u8], session: &mut Session<'_>) -> Result<Vec<u8>, Fault>;
    fn event(&mut self, name: &str, payload: &[u8], session: &mut Session<'_>) -> Result<(), Fault>;
}

type Hook = Box<dyn FnOnce() + Send>;

#[derive(Clone, Default)]
pub struct Cancel(Arc<CancelState>);

#[derive(Default)]
struct CancelState {
    cancelled: AtomicBool,
    hooks: Mutex<Vec<Hook>>,
}

impl Cancel {
    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }

    pub fn on_cancel(&self, hook: impl FnOnce() + Send + 'static) {
        let mut hooks = lock(&self.0.hooks);
        if self.is_cancelled() {
            drop(hooks);
            hook();
        } else {
            hooks.push(Box::new(hook));
        }
    }

    fn cancel(&self) {
        let hooks = {
            let mut hooks = lock(&self.0.hooks);
            self.0.cancelled.store(true, Ordering::Release);
            std::mem::take(&mut *hooks)
        };
        hooks.into_iter().for_each(|hook| hook());
    }
}

pub struct Session<'a> {
    writer: &'a Mutex<Writer>,
    leases: &'a mut BTreeMap<u64, Buffer>,
    replies: &'a Receiver<Wake>,
    call: Option<u64>,
    cancel: Cancel,
}

pub(crate) enum Wake {
    Reply(u64, Result<Vec<u8>, Fault>),
    Cancelled,
}

impl Session<'_> {
    pub fn buffer(&mut self, lease: u64) -> Option<&mut Buffer> {
        self.leases.get_mut(&lease)
    }

    pub fn leases(&mut self) -> impl Iterator<Item = (u64, &mut Buffer)> {
        self.leases.iter_mut().map(|(id, buffer)| (*id, buffer))
    }

    pub fn request(&mut self, id: u64, method: &str, args: Vec<u8>) -> Result<(), Error> {
        lock(self.writer).send(&Message::Call { id, method: method.to_owned(), args })
    }

    pub fn reply(&mut self) -> Result<(u64, Result<Vec<u8>, Fault>), Error> {
        loop {
            if self.cancelled() {
                return Err(Error::Cancelled);
            }
            match self.replies.recv().map_err(|_| Error::Closed)? {
                Wake::Reply(id, result) => return Ok((id, result)),
                Wake::Cancelled => {}
            }
        }
    }

    pub fn progress(&mut self, done: u64, total: u64) -> Result<(), Error> {
        match self.call {
            Some(id) => lock(self.writer).send(&Message::Progress { id, done, total }),
            None => Ok(()),
        }
    }

    pub fn log(&mut self, level: Level, text: &str) -> Result<(), Error> {
        lock(self.writer).send(&Message::Log { level, text: text.to_owned() })
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub fn cancel(&self) -> Cancel {
        self.cancel.clone()
    }
}

enum Inbound {
    Call { id: u64, method: String, args: Vec<u8>, cancel: Cancel },
    Message(Message),
}

type Calls = Mutex<BTreeMap<u64, Cancel>>;

pub fn serve(engine: &mut dyn Engine, channel: Channel) -> Result<(), Error> {
    let (reader, writer) = channel.split();
    let writer = Arc::new(Mutex::new(writer));
    let calls = Arc::new(Calls::default());
    let (inbound, received) = mpsc::channel();
    let (wake, replies) = mpsc::channel();
    let listener = thread::Builder::new().name("craft-ext-ipc-listen".into()).spawn({
        let writer = Arc::clone(&writer);
        let calls = Arc::clone(&calls);
        move || listen(reader, &writer, &calls, &inbound, &wake)
    })?;
    let result = dispatch(engine, &received, &replies, &writer, &calls);
    lock(&writer).close();
    let joined = listener.join();
    result?;
    joined.map_err(|_| Error::Closed)
}

fn listen(mut reader: Reader, writer: &Mutex<Writer>, calls: &Calls, inbound: &Sender<Result<Inbound, Error>>, wake: &Sender<Wake>) {
    loop {
        let next = match reader.recv() {
            Ok(Message::Heartbeat { seq }) => match lock(writer).send(&Message::Heartbeat { seq }) {
                Ok(()) => continue,
                Err(e) => Err(e),
            },
            Ok(Message::Cancel { id }) => {
                let cancel = lock(calls).get(&id).cloned();
                if let Some(cancel) = cancel {
                    cancel.cancel();
                    let _ = wake.send(Wake::Cancelled);
                }
                continue;
            }
            Ok(Message::Reply { id, result }) => {
                let _ = wake.send(Wake::Reply(id, result));
                continue;
            }
            Ok(Message::Call { id, method, args }) => {
                let cancel = Cancel::default();
                lock(calls).insert(id, cancel.clone());
                Ok(Inbound::Call { id, method, args, cancel })
            }
            Ok(message) => Ok(Inbound::Message(message)),
            Err(e) => Err(e),
        };
        let more = matches!(next, Ok(Inbound::Call { .. } | Inbound::Message(Message::Event { .. } | Message::Lease(_) | Message::Release { .. })));
        if inbound.send(next).is_err() || !more {
            return;
        }
    }
}

fn dispatch(
    engine: &mut dyn Engine,
    received: &Receiver<Result<Inbound, Error>>,
    replies: &Receiver<Wake>,
    writer: &Mutex<Writer>,
    calls: &Calls,
) -> Result<(), Error> {
    let mut leases = BTreeMap::new();
    loop {
        match received.recv().map_err(|_| Error::Closed)?? {
            Inbound::Call { id, method, args, cancel } => {
                let mut session = Session { writer, leases: &mut leases, replies, call: Some(id), cancel: cancel.clone() };
                let result = engine.call(&method, &args, &mut session);
                let mut running = lock(calls);
                if running.get(&id).is_some_and(|current| Arc::ptr_eq(&current.0, &cancel.0)) {
                    running.remove(&id);
                }
                drop(running);
                lock(writer).send(&Message::Reply { id, result })?;
            }
            Inbound::Message(Message::Event { name, payload }) => {
                let mut session = Session { writer, leases: &mut leases, replies, call: None, cancel: Cancel::default() };
                if let Err(fault) = engine.event(&name, &payload, &mut session) {
                    let text = format!("event {name} failed ({}): {}", fault.code, fault.message);
                    lock(writer).send(&Message::Log { level: Level::Error, text })?;
                }
            }
            Inbound::Message(Message::Lease(lease)) => match Buffer::open(&lease) {
                Ok(buffer) => {
                    leases.insert(lease.id, buffer);
                }
                Err(_) => lock(writer).send(&Message::Release { id: lease.id })?,
            },
            Inbound::Message(Message::Release { id }) => {
                leases.remove(&id);
            }
            Inbound::Message(Message::Shutdown) => return Ok(()),
            Inbound::Message(other) => return Err(Error::Unexpected(other.kind())),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
