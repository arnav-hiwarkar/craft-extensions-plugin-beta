mod js;
mod services;
mod wasm;

use craft_ext_ipc::{Channel, Engine, EngineKind, Level, Message, serve};
use std::process::ExitCode;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("craft-plugin-worker: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    if std::env::args_os().len() > 1 {
        return Err("takes no arguments; the host hands it a socket on stdin".into());
    }
    let mut channel = Channel::inherited().map_err(|e| format!("stdin is not the host socket: {e}"))?;
    channel.hello().map_err(|e| e.to_string())?;
    let mut engine = match load(&mut channel) {
        Ok(engine) => engine,
        Err(e) => {
            let _ = channel.send(&Message::Log { level: Level::Error, text: e.clone() });
            return Err(e);
        }
    };
    serve(engine.as_mut(), channel).map_err(|e| e.to_string())
}

fn load(channel: &mut Channel) -> Result<Box<dyn Engine>, String> {
    match channel.recv().map_err(|e| e.to_string())? {
        Message::Load { engine: EngineKind::Wasm, manifest, package } => wasm::load(&manifest, &package),
        Message::Load { engine: EngineKind::Js, manifest, package } => js::load(&manifest, &package),
        other => Err(format!("expected Load, got {}", other.kind())),
    }
}
