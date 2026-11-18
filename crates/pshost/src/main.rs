#[allow(unsafe_code)]
mod load;
mod pipl;
mod pixels;
#[allow(unsafe_code)]
mod record;
#[allow(unsafe_code)]
mod selectors;
#[allow(unsafe_code)]
mod suites;

use craft_ext_ipc::{Channel, Engine, Fault, Session, serve};
use pixels::Image;
use selectors::Filter;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::path::Path;
use std::process::ExitCode;
use suites::{Descriptor, Play, Script};

const REFUSED: i32 = -1;

#[derive(Deserialize)]
struct Run {
    source: u64,
    target: u64,
    parameters: Option<Vec<u8>>,
    descriptor: Option<Descriptor>,
    play: Play,
}

#[derive(Serialize)]
struct Loaded<'a> {
    name: &'a str,
    category: &'a str,
    entry: &'a str,
}

#[derive(Serialize)]
struct Done {
    parameters: Option<Vec<u8>>,
    descriptor: Option<Descriptor>,
}

#[derive(Default)]
struct Helper {
    filter: Option<Filter>,
}

impl Engine for Helper {
    fn call(&mut self, method: &str, args: &[u8], session: &mut Session<'_>) -> Result<Vec<u8>, Fault> {
        match method {
            "load" => {
                let path: String = decode(args)?;
                let plugin = load::open(Path::new(&path))?;
                let pipl = &plugin.pipl;
                let reply = encode(&Loaded { name: &pipl.name, category: &pipl.category, entry: pipl.entry.as_deref().unwrap_or_default() });
                self.filter = Some(Filter::new(plugin));
                reply
            }
            "filter" => {
                let run: Run = decode(args)?;
                let filter = self.filter.as_mut().ok_or_else(|| refused("no filter is loaded"))?;
                let image = Image::read(session.buffer(run.source).ok_or_else(|| refused("the source lease is not held"))?).map_err(refused)?;
                image.fits(session.buffer(run.target).ok_or_else(|| refused("the target lease is not held"))?.layout()).map_err(refused)?;
                let cancel = session.cancel();
                let mut progress = |done: i32, total: i32| {
                    let _ = session.progress(done.max(0) as u64, total.max(0) as u64);
                };
                let script = Script { play: run.play, descriptor: run.descriptor };
                let outcome = filter.run(image, run.parameters, &script, cancel, &mut progress)?;
                outcome.image.write(session.buffer(run.target).ok_or_else(|| refused("the target lease is not held"))?).map_err(refused)?;
                encode(&Done { parameters: outcome.parameters, descriptor: outcome.descriptor })
            }
            _ => Err(refused(format!("unknown method {method}"))),
        }
    }

    fn event(&mut self, name: &str, _payload: &[u8], _session: &mut Session<'_>) -> Result<(), Fault> {
        Err(refused(format!("unknown event {name}")))
    }
}

pub(crate) fn refused(message: impl Into<String>) -> Fault {
    Fault { code: REFUSED, message: message.into() }
}

fn decode<T: DeserializeOwned>(args: &[u8]) -> Result<T, Fault> {
    let (&head, rest) = args.split_first().ok_or_else(|| refused("the arguments are empty"))?;
    let (len, rest) = match head {
        0x40..=0x57 => (usize::from(head - 0x40), rest),
        0x58 => rest.split_first().map(|(n, rest)| (usize::from(*n), rest)).ok_or_else(|| refused("the arguments are truncated"))?,
        0x59 if rest.len() >= 2 => (usize::from(u16::from_be_bytes([rest[0], rest[1]])), &rest[2..]),
        0x5a if rest.len() >= 4 => (u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize, &rest[4..]),
        _ => return Err(refused("the arguments are not a CBOR byte string")),
    };
    let body = rest.get(..len).filter(|_| rest.len() == len).ok_or_else(|| refused("the arguments are truncated"))?;
    postcard::from_bytes(body).map_err(|e| refused(format!("the arguments are malformed: {e}")))
}

fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, Fault> {
    let body = postcard::to_stdvec(value).map_err(|e| refused(e.to_string()))?;
    let len = u32::try_from(body.len()).map_err(|_| refused("the reply is too large"))?;
    let mut out = match len {
        0..=23 => vec![0x40 | len as u8],
        24..=0xff => vec![0x58, len as u8],
        0x100..=0xffff => [&[0x59][..], &(len as u16).to_be_bytes()].concat(),
        _ => [&[0x5a][..], &len.to_be_bytes()].concat(),
    };
    out.extend_from_slice(&body);
    Ok(out)
}

fn main() -> ExitCode {
    if std::env::args_os().len() > 1 {
        eprintln!("craft-pshost: takes no arguments; the host hands it a socket on stdin");
        return ExitCode::FAILURE;
    }
    let served = Channel::inherited().and_then(|mut channel| channel.hello().and_then(|()| serve(&mut Helper::default(), channel)));
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("craft-pshost: {e}");
            ExitCode::FAILURE
        }
    }
}
