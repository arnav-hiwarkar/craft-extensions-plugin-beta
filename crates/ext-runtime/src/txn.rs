use crate::caller::Identity;
use crate::host::{AppEvent, AppHost, Code, Command, HookPoint, OpError, OpSpec, PixelRegion, SurfaceChange};
use craft_ext_core::classes::ClassTable;
use serde_json::Value;
use std::panic::{AssertUnwindSafe, catch_unwind};

struct Panicked;

fn guarded<T>(f: impl FnOnce() -> T) -> Result<T, Panicked> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|_| Panicked)
}

fn panicked() -> OpError {
    OpError::new(Code::Internal, "the app failed while serving this plugin; its changes were rolled back")
}

pub fn contain<H: AppHost, T>(host: &mut H, f: impl FnOnce(&mut H) -> Result<T, OpError>) -> Result<T, OpError> {
    match guarded(|| f(host)) {
        Ok(result) => result,
        Err(Panicked) => {
            let _ = guarded(|| host.abort());
            Err(panicked())
        }
    }
}

#[derive(Debug)]
enum State {
    Idle,
    Open,
    Ended(OpError),
}

#[derive(Debug)]
pub(crate) struct Txn {
    label: String,
    state: State,
}

impl Txn {
    pub(crate) fn new(label: String) -> Txn {
        Txn { label, state: State::Idle }
    }

    pub(crate) fn open(&self) -> bool {
        matches!(self.state, State::Open)
    }

    pub(crate) fn ended(&self) -> bool {
        matches!(self.state, State::Ended(_))
    }

    pub(crate) fn run<H: AppHost>(&mut self, host: &mut H, f: impl FnOnce(&mut Nested<'_, H>) -> Result<Value, OpError>) -> Result<Value, OpError> {
        if let State::Ended(why) = &self.state {
            return Err(OpError::new(Code::Cancelled, format!("this action was rolled back: {}", why.message)));
        }
        if matches!(self.state, State::Idle) {
            match guarded(|| host.begin(&self.label)) {
                Ok(Ok(())) => self.state = State::Open,
                Ok(Err(error)) => return Err(error),
                Err(Panicked) => {
                    self.state = State::Open;
                    self.end(host, panicked());
                    return Err(panicked());
                }
            }
        }
        let mut nested = Nested { host, broken: false };
        match guarded(|| f(&mut nested)) {
            Ok(result) => {
                if nested.broken {
                    let why = result.as_ref().err().cloned().unwrap_or_else(|| OpError::new(Code::Internal, "a step was rolled back"));
                    self.end(host, why);
                }
                result
            }
            Err(Panicked) => {
                self.end(host, panicked());
                Err(panicked())
            }
        }
    }

    pub(crate) fn end<H: AppHost>(&mut self, host: &mut H, why: OpError) {
        if matches!(self.state, State::Open) {
            let _ = guarded(|| host.abort());
        }
        if !self.ended() {
            self.state = State::Ended(why);
        }
    }

    pub(crate) fn finish<H: AppHost>(mut self, host: &mut H, result: Result<Value, OpError>) -> Result<Value, OpError> {
        match (std::mem::replace(&mut self.state, State::Idle), result) {
            (State::Ended(why), _) => Err(why),
            (State::Open, Ok(value)) => match guarded(|| host.commit()) {
                Ok(()) => Ok(value),
                Err(Panicked) => {
                    let _ = guarded(|| host.abort());
                    Err(panicked())
                }
            },
            (State::Open, Err(error)) => {
                let _ = guarded(|| host.abort());
                Err(error)
            }
            (State::Idle, result) => result,
        }
    }
}

pub(crate) struct Nested<'a, H> {
    host: &'a mut H,
    broken: bool,
}

impl<H: AppHost> AppHost for Nested<'_, H> {
    type Gpu = H::Gpu;

    fn commands(&self) -> &[Command] {
        self.host.commands()
    }

    fn class_table(&self) -> &ClassTable {
        self.host.class_table()
    }

    fn adapter_ops(&self) -> &[OpSpec] {
        self.host.adapter_ops()
    }

    fn run(&mut self, id: &str, args: Value) -> Result<Value, OpError> {
        self.host.run(id, args)
    }

    fn op(&mut self, id: &str, args: Value) -> Result<Value, OpError> {
        self.host.op(id, args)
    }

    fn begin(&mut self, _label: &str) -> Result<(), OpError> {
        Ok(())
    }

    fn commit(&mut self) {}

    fn abort(&mut self) {
        self.broken = true;
    }

    fn read_pixels(&self, region: &PixelRegion, into: &mut [u8]) -> Result<(), OpError> {
        self.host.read_pixels(region, into)
    }

    fn write_pixels(&mut self, region: &PixelRegion, from: &[u8]) -> Result<(), OpError> {
        self.host.write_pixels(region, from)
    }

    fn present(&mut self, caller: &Identity, change: SurfaceChange) -> Result<(), OpError> {
        self.host.present(caller, change)
    }

    fn service(&mut self, op: &str, args: Value) -> Result<Value, OpError> {
        self.host.service(op, args)
    }

    fn poll_events(&mut self, into: &mut Vec<AppEvent>) {
        self.host.poll_events(into)
    }

    fn hook_points(&self) -> &[HookPoint] {
        self.host.hook_points()
    }

    fn gpu(&self) -> Option<&Self::Gpu> {
        self.host.gpu()
    }
}
