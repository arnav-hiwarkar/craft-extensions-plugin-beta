use crate::error::Error;
use crate::frame::Channel;
use crate::message::{Fault, Level, Message};
use crate::shm::Buffer;
use std::collections::BTreeMap;

pub trait Engine {
    fn call(&mut self, method: &str, args: &[u8], session: &mut Session<'_>) -> Result<Vec<u8>, Fault>;
    fn event(&mut self, name: &str, payload: &[u8], session: &mut Session<'_>) -> Result<(), Fault>;
}

pub struct Session<'a> {
    channel: &'a mut Channel,
    leases: &'a mut BTreeMap<u64, Buffer>,
    call: Option<u64>,
}

impl Session<'_> {
    pub fn buffer(&mut self, lease: u64) -> Option<&mut Buffer> {
        self.leases.get_mut(&lease)
    }

    pub fn progress(&mut self, done: u64, total: u64) -> Result<(), Error> {
        match self.call {
            Some(id) => self.channel.send(&Message::Progress { id, done, total }),
            None => Ok(()),
        }
    }

    pub fn log(&mut self, level: Level, text: &str) -> Result<(), Error> {
        self.channel.send(&Message::Log { level, text: text.to_owned() })
    }
}

pub fn serve(engine: &mut dyn Engine, mut channel: Channel) -> Result<(), Error> {
    let mut leases = BTreeMap::new();
    loop {
        match channel.recv()? {
            Message::Heartbeat { seq } => channel.send(&Message::Heartbeat { seq })?,
            Message::Call { id, method, args } => {
                let mut session = Session { channel: &mut channel, leases: &mut leases, call: Some(id) };
                let result = engine.call(&method, &args, &mut session);
                channel.send(&Message::Reply { id, result })?;
            }
            Message::Event { name, payload } => {
                let mut session = Session { channel: &mut channel, leases: &mut leases, call: None };
                if let Err(fault) = engine.event(&name, &payload, &mut session) {
                    let text = format!("event {name} failed ({}): {}", fault.code, fault.message);
                    channel.send(&Message::Log { level: Level::Error, text })?;
                }
            }
            Message::Lease(lease) => match Buffer::open(&lease) {
                Ok(buffer) => {
                    leases.insert(lease.id, buffer);
                }
                Err(_) => channel.send(&Message::Release { id: lease.id })?,
            },
            Message::Release { id } => {
                leases.remove(&id);
            }
            Message::Cancel { .. } => {}
            Message::Shutdown => return Ok(()),
            other => return Err(Error::Unexpected(other.kind())),
        }
    }
}
