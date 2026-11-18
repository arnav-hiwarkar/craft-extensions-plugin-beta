use crate::supervisor::{Context, Error, Key, Plugin, Serve, Supervisor};
use craft_ext_ipc::Fault;
use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

pub type Wake = Arc<dyn Fn() + Send + Sync>;

pub(crate) type Answer = Result<Vec<u8>, Fault>;

pub(crate) enum Inbound {
    Call { action: Option<u64>, key: Key, method: String, args: Vec<u8>, reply: Sender<Answer> },
    Finished { action: u64, result: Result<Vec<u8>, Error> },
}

pub(crate) struct Job {
    pub(crate) action: u64,
    pub(crate) context: Context,
    pub(crate) method: String,
    pub(crate) args: Vec<u8>,
}

pub(crate) struct Inbox {
    sender: Sender<Inbound>,
    current: Mutex<BTreeMap<Key, u64>>,
    wake: Wake,
}

impl Inbox {
    pub(crate) fn new(wake: Wake) -> (Arc<Inbox>, Receiver<Inbound>) {
        let (sender, inbound) = mpsc::channel();
        (Arc::new(Inbox { sender, current: Mutex::new(BTreeMap::new()), wake }), inbound)
    }

    pub(crate) fn submit(&self, key: &Key, method: &str, args: Vec<u8>) -> Receiver<Answer> {
        let action = lock(&self.current).get(key).copied();
        let (reply, answer) = mpsc::channel();
        let _ = self.sender.send(Inbound::Call { action, key: key.clone(), method: method.to_owned(), args, reply });
        (self.wake)();
        answer
    }

    fn finished(&self, key: &Key, action: u64, result: Result<Vec<u8>, Error>) {
        lock(&self.current).remove(key);
        let _ = self.sender.send(Inbound::Finished { action, result });
        (self.wake)();
    }
}

impl Serve for Inbox {
    fn serve(&self, plugin: &Key, method: &str, args: &[u8]) -> Result<Vec<u8>, Fault> {
        self.submit(plugin, method, args.to_vec())
            .recv()
            .unwrap_or_else(|_| Err(Fault { code: crate::host::Code::Cancelled as i32, message: "plugins were stopped".into() }))
    }
}

pub(crate) fn lane(supervisor: &Arc<Supervisor>, inbox: &Arc<Inbox>, plugin: Plugin) -> Option<Sender<Job>> {
    let (jobs, queue) = mpsc::channel::<Job>();
    let (supervisor, inbox) = (Arc::clone(supervisor), Arc::clone(inbox));
    thread::Builder::new()
        .name("craft-ext-lane".into())
        .spawn(move || {
            for job in queue {
                lock(&inbox.current).insert(plugin.key.clone(), job.action);
                let result = supervisor.call(&plugin, job.context, &job.method, &job.args);
                inbox.finished(&plugin.key, job.action, result);
            }
        })
        .ok()
        .map(|_| jobs)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
