use std::io;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

type Request = (Command, Sender<io::Result<Child>>);

static SPAWNER: OnceLock<Option<Sender<Request>>> = OnceLock::new();
static CHILDREN: Mutex<Vec<(u64, Child)>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(0);

/// A helper process started by [`spawn`]. Dropping it kills and reaps the process.
pub struct Launched(u64);

/// Starts `command` on one dedicated thread that lives as long as the app, so a child that asks to die
/// with the thread that started it (Linux `PR_SET_PDEATHSIG`) dies exactly when the app does. Every child
/// still running when the app exits normally is killed and reaped then.
pub fn spawn(command: Command) -> io::Result<Launched> {
    let stopped = || io::Error::other("the helper spawner thread stopped");
    let spawner = SPAWNER.get_or_init(start).as_ref().ok_or_else(|| io::Error::other("the helper spawner thread could not start"))?;
    let (reply, answer) = mpsc::channel();
    spawner.send((command, reply)).map_err(|_| stopped())?;
    let child = answer.recv().map_err(|_| stopped())??;
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    children().push((id, child));
    Ok(Launched(id))
}

impl Launched {
    /// Kills and reaps the process now.
    pub fn kill(&mut self) {
        let taken = {
            let mut children = children();
            children.iter().position(|(id, _)| *id == self.0).map(|at| children.swap_remove(at).1)
        };
        if let Some(mut child) = taken {
            stop(&mut child);
        }
    }
}

impl Drop for Launched {
    fn drop(&mut self) {
        self.kill();
    }
}

fn start() -> Option<Sender<Request>> {
    let (requests, received) = mpsc::channel::<Request>();
    std::thread::Builder::new()
        .name("craft-plugin-spawner".into())
        .spawn(move || {
            for (mut command, reply) in received {
                let child = command.spawn();
                drop(command);
                let _ = reply.send(child);
            }
        })
        .ok()?;
    reap_at_exit();
    Some(requests)
}

fn children() -> MutexGuard<'static, Vec<(u64, Child)>> {
    CHILDREN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

extern "C" fn reap() {
    let running = std::mem::take(&mut *children());
    for (_, mut child) in running {
        stop(&mut child);
    }
}

#[allow(unsafe_code)]
fn reap_at_exit() {
    // SAFETY: atexit only stores the pointer to `reap`, a function with the C signature it expects that takes no arguments.
    unsafe {
        libc::atexit(reap);
    }
}
