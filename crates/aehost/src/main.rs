#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod cmd;
mod load;
mod params;
mod pipl;
mod suites;
mod ui;
mod world;

use cmd::{Frame, Instance};
use craft_ext_ipc::{Channel, Engine, Fault, Session, serve};
use load::Library;
use params::{Param, Value};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::ExitCode;
use world::World;

const NOT_LOADED: i32 = -2;
const UNKNOWN: i32 = -3;

#[derive(Deserialize)]
struct Load {
    bundle: PathBuf,
}

#[derive(Serialize)]
struct Info {
    name: String,
    match_name: String,
    category: String,
    version: u32,
    out_flags: u32,
    out_flags2: u32,
    params: Vec<Param>,
}

#[derive(Deserialize)]
struct Render {
    input: u64,
    output: u64,
    frame: Frame,
    values: Vec<(u16, Value)>,
}

#[derive(Default)]
struct Host {
    effect: Option<Instance>,
    controls: ui::Controls,
}

impl Host {
    fn load(&mut self, args: &[u8]) -> Result<Vec<u8>, Fault> {
        let Load { bundle } = decode(args)?;
        self.effect = None;
        self.controls = ui::Controls::default();
        let effect = Instance::open(Library::open(&bundle)?)?;
        let pipl = effect.library().pipl();
        let (version, out_flags, out_flags2) = effect.flags();
        let info = Info {
            name: pipl.name.clone(),
            match_name: pipl.match_name.clone(),
            category: pipl.category.clone(),
            version,
            out_flags,
            out_flags2,
            params: effect.schema().to_vec(),
        };
        self.effect = Some(effect);
        encode(&info)
    }

    fn effect(&mut self) -> Result<&mut Instance, Fault> {
        self.effect.as_mut().ok_or_else(|| fault(NOT_LOADED, "no effect is loaded"))
    }

    fn controls(&mut self) -> Result<Vec<u8>, Fault> {
        encode(&ui::layout(self.effect()?))
    }

    fn control_event(&mut self, args: &[u8], session: &mut Session<'_>) -> Result<Vec<u8>, Fault> {
        let request: ui::Request = decode(args)?;
        let effect = self.effect.as_mut().ok_or_else(|| fault(NOT_LOADED, "no effect is loaded"))?;
        encode(&self.controls.dispatch(effect, request, session)?)
    }

    fn render(&mut self, args: &[u8], session: &mut Session<'_>) -> Result<Vec<u8>, Fault> {
        let Render { input, output, frame, values } = decode(args)?;
        let effect = self.effect.as_mut().ok_or_else(|| fault(NOT_LOADED, "no effect is loaded"))?;
        let mut source = World::from_lease(lease(session, input)?, false)?;
        let mut target = World::from_lease(lease(session, output)?, true)?;
        effect.render(frame, &values, &mut source, &mut target, session.cancel())?;
        target.store(lease(session, output)?)?;
        encode(&())
    }
}

impl Engine for Host {
    fn call(&mut self, method: &str, args: &[u8], session: &mut Session<'_>) -> Result<Vec<u8>, Fault> {
        match method {
            "load" => self.load(args),
            "render" => self.render(args, session),
            "ui.controls" => self.controls(),
            "ui.event" => self.control_event(args, session),
            _ => Err(fault(UNKNOWN, &format!("unknown method {method}"))),
        }
    }

    fn event(&mut self, name: &str, _payload: &[u8], _session: &mut Session<'_>) -> Result<(), Fault> {
        Err(fault(UNKNOWN, &format!("unknown event {name}")))
    }
}

fn lease<'s>(session: &'s mut Session<'_>, id: u64) -> Result<&'s mut craft_ext_ipc::Buffer, Fault> {
    session.buffer(id).ok_or_else(|| fault(world::BAD_WORLD, &format!("lease {id} is not open")))
}

fn decode<'a, T: Deserialize<'a>>(args: &'a [u8]) -> Result<T, Fault> {
    let body = byte_string(args).ok_or_else(|| fault(cmd::BAD_VALUE, "arguments must be one CBOR byte string holding postcard"))?;
    postcard::from_bytes(body).map_err(|e| fault(cmd::BAD_VALUE, &format!("malformed arguments: {e}")))
}

fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, Fault> {
    let body = postcard::to_stdvec(value).map_err(|e| fault(cmd::BAD_VALUE, &format!("cannot encode the reply: {e}")))?;
    let len = body.len() as u64;
    let mut out = match len {
        0..24 => vec![0x40 | len as u8],
        24..0x100 => vec![0x58, len as u8],
        0x100..0x1_0000 => [&[0x59][..], &(len as u16).to_be_bytes()].concat(),
        0x1_0000..0x1_0000_0000 => [&[0x5a][..], &(len as u32).to_be_bytes()].concat(),
        _ => [&[0x5b][..], &len.to_be_bytes()].concat(),
    };
    out.extend_from_slice(&body);
    Ok(out)
}

fn byte_string(cbor: &[u8]) -> Option<&[u8]> {
    let (&head, rest) = cbor.split_first()?;
    if head >> 5 != 2 {
        return None;
    }
    let width = match head & 0x1f {
        n @ 0..24 => return (rest.len() == usize::from(n)).then_some(rest),
        24 => 1,
        25 => 2,
        26 => 4,
        27 => 8,
        _ => return None,
    };
    let (len, body) = rest.split_at_checked(width)?;
    (body.len() as u64 == len.iter().fold(0u64, |acc, &b| (acc << 8) | u64::from(b))).then_some(body)
}

fn fault(code: i32, message: &str) -> Fault {
    Fault { code, message: message.to_owned() }
}

fn main() -> ExitCode {
    let run = Channel::inherited().and_then(|mut channel| {
        channel.hello()?;
        serve(&mut Host::default(), channel)
    });
    match run {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("craft-aehost: {e}");
            ExitCode::FAILURE
        }
    }
}
