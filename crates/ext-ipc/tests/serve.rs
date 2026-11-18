use std::time::{Duration, Instant};

use craft_ext_ipc::{Access, Buffer, Channel, Engine, Error, Fault, Format, Layout, Level, Message, Session, serve};

struct Fill;

impl Engine for Fill {
    fn call(&mut self, method: &str, args: &[u8], session: &mut Session<'_>) -> Result<Vec<u8>, Fault> {
        match method {
            "fill" => {
                session.progress(1, 2).map_err(|e| Fault { code: -1, message: e.to_string() })?;
                let buffer = session.buffer(u64::from(args[1])).ok_or(Fault { code: -2, message: "no lease".into() })?;
                buffer.pixels_mut().map_err(|e| Fault { code: -2, message: e.to_string() })?.fill(args[2]);
                Ok(vec![0xf5])
            }
            "spin" => {
                session.progress(0, 1).map_err(|e| Fault { code: -1, message: e.to_string() })?;
                while !session.cancelled() {
                    std::thread::yield_now();
                }
                Err(Fault { code: -5, message: "cancelled".into() })
            }
            "park" => {
                let (woken, wait) = std::sync::mpsc::channel();
                session.cancel().on_cancel(move || woken.send(()).unwrap());
                session.progress(0, 1).map_err(|e| Fault { code: -1, message: e.to_string() })?;
                wait.recv().unwrap();
                Err(Fault { code: -5, message: "cancelled".into() })
            }
            _ => Err(Fault { code: -3, message: format!("unknown {method}") }),
        }
    }

    fn event(&mut self, name: &str, _payload: &[u8], session: &mut Session<'_>) -> Result<(), Fault> {
        session.log(Level::Info, name).map_err(|e| Fault { code: -1, message: e.to_string() })?;
        Err(Fault { code: -4, message: "busy".into() })
    }
}

#[test]
fn serve_answers_heartbeats_calls_events_and_leases_until_shutdown() {
    let (mut host, worker) = Channel::pair().unwrap();
    let running = std::thread::spawn(move || serve(&mut Fill, worker));
    let mut buffer = Buffer::create(Layout::packed(Format::Rgba8, 2, 1).unwrap()).unwrap();

    host.send(&Message::Heartbeat { seq: 9 }).unwrap();
    assert_eq!(host.recv().unwrap(), Message::Heartbeat { seq: 9 });

    host.send(&Message::Lease(buffer.lease(3, Access::ReadWrite))).unwrap();
    host.send(&Message::Call { id: 1, method: "fill".into(), args: vec![0x82, 3, 7] }).unwrap();
    assert_eq!(host.recv().unwrap(), Message::Progress { id: 1, done: 1, total: 2 });
    assert_eq!(host.recv().unwrap(), Message::Reply { id: 1, result: Ok(vec![0xf5]) });
    assert_eq!(buffer.pixels(), [7; 8]);

    host.send(&Message::Release { id: 3 }).unwrap();
    host.send(&Message::Call { id: 2, method: "fill".into(), args: vec![0x82, 3, 7] }).unwrap();
    assert_eq!(host.recv().unwrap(), Message::Progress { id: 2, done: 1, total: 2 });
    assert_eq!(host.recv().unwrap(), Message::Reply { id: 2, result: Err(Fault { code: -2, message: "no lease".into() }) });

    buffer.renew().unwrap();
    host.send(&Message::Lease(buffer.lease(4, Access::Read))).unwrap();
    let mut stale = buffer.lease(5, Access::Read);
    stale.generation = 1;
    host.send(&Message::Lease(stale)).unwrap();
    assert_eq!(host.recv().unwrap(), Message::Release { id: 5 });

    host.send(&Message::Event { name: "doc.changed".into(), payload: vec![0xf6] }).unwrap();
    assert_eq!(host.recv().unwrap(), Message::Log { level: Level::Info, text: "doc.changed".into() });
    assert_eq!(host.recv().unwrap(), Message::Log { level: Level::Error, text: "event doc.changed failed (-4): busy".into() });

    host.send(&Message::Cancel { id: 1 }).unwrap();
    host.send(&Message::Shutdown).unwrap();
    assert!(running.join().unwrap().is_ok());
}

#[test]
fn serve_refuses_a_message_only_a_worker_sends() {
    let (mut host, worker) = Channel::pair().unwrap();
    let running = std::thread::spawn(move || serve(&mut Fill, worker));
    host.send(&Message::Progress { id: 1, done: 0, total: 1 }).unwrap();
    assert!(matches!(running.join().unwrap(), Err(Error::Unexpected("Progress"))));
}

#[test]
fn a_running_call_answers_heartbeats_and_stops_on_cancel_within_100_ms() {
    let (mut host, worker) = Channel::pair().unwrap();
    let running = std::thread::spawn(move || serve(&mut Fill, worker));
    for (id, method) in [(7, "spin"), (8, "park")] {
        host.send(&Message::Call { id, method: method.into(), args: vec![0xf6] }).unwrap();
        assert_eq!(host.recv().unwrap(), Message::Progress { id, done: 0, total: 1 });
        host.send(&Message::Heartbeat { seq: id }).unwrap();
        assert_eq!(host.recv().unwrap(), Message::Heartbeat { seq: id });
        host.send(&Message::Cancel { id: 99 }).unwrap();
        host.send(&Message::Heartbeat { seq: 100 + id }).unwrap();
        assert_eq!(host.recv().unwrap(), Message::Heartbeat { seq: 100 + id });
        let asked = Instant::now();
        host.send(&Message::Cancel { id }).unwrap();
        assert_eq!(host.recv().unwrap(), Message::Reply { id, result: Err(Fault { code: -5, message: "cancelled".into() }) });
        assert!(asked.elapsed() < Duration::from_millis(100), "{:?}", asked.elapsed());
    }
    host.send(&Message::Shutdown).unwrap();
    assert!(running.join().unwrap().is_ok());
}

#[test]
fn serve_returns_closed_when_the_host_goes_away() {
    let (host, worker) = Channel::pair().unwrap();
    let running = std::thread::spawn(move || serve(&mut Fill, worker));
    drop(host);
    assert!(matches!(running.join().unwrap(), Err(Error::Closed)));
}
