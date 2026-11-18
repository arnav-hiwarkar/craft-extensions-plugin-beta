use crate::load::Plugin;
use crate::pixels::{Image, Tiles};
use crate::record::{self, BAD_PARAMETERS, Handle, Host, NO_ERR};
use crate::suites::{Descriptor, Play, REPORT_STRING, Script, dialog};
use craft_ext_ipc::{Cancel, Fault};

const USER_CANCELED: i16 = -128;

#[derive(Clone, Copy)]
enum Selector {
    Parameters = 1,
    Prepare = 2,
    Start = 3,
    Continue = 4,
    Finish = 5,
}

impl Selector {
    fn name(self) -> &'static str {
        match self {
            Self::Parameters => "parameters",
            Self::Prepare => "prepare",
            Self::Start => "start",
            Self::Continue => "continue",
            Self::Finish => "finish",
        }
    }
}

pub struct Outcome {
    pub image: Image,
    pub parameters: Option<Vec<u8>>,
    pub descriptor: Option<Descriptor>,
}

pub struct Filter {
    plugin: Plugin,
    data: isize,
    parameters: Handle,
}

impl Filter {
    pub fn new(plugin: Plugin) -> Filter {
        Filter { plugin, data: 0, parameters: std::ptr::null_mut() }
    }

    pub fn run(
        &mut self,
        image: Image,
        parameters: Option<Vec<u8>>,
        script: &Script,
        cancel: Cancel,
        progress: &mut dyn FnMut(i32, i32),
    ) -> Result<Outcome, Fault> {
        let ask = parameters.is_none();
        if script.play == Play::Dialog {
            dialog::surface();
        }
        if let Some(bytes) = parameters {
            record::dispose_handle(self.parameters);
            self.parameters = record::new_handle_with(bytes);
        }
        let mut host = Host::new(Tiles::new(image), self.parameters, script, cancel, progress);
        let outcome = self.lifecycle(&mut host, ask);
        self.parameters = host.parameters();
        outcome?;
        let descriptor = host.suites().descriptor();
        Ok(Outcome { image: host.into_tiles().into_output(), parameters: record::handle_bytes(self.parameters), descriptor })
    }

    fn lifecycle(&mut self, host: &mut Host<'_>, ask: bool) -> Result<(), Fault> {
        if ask {
            self.select(host, Selector::Parameters)?;
        }
        self.select(host, Selector::Prepare)?;
        self.select(host, Selector::Start)?;
        loop {
            if host.advance().is_err() {
                return Err(self.fault(host, Selector::Continue, BAD_PARAMETERS));
            }
            if host.is_done() {
                break;
            }
            if host.cancelled() {
                return Err(self.fault(host, Selector::Continue, USER_CANCELED));
            }
            self.select(host, Selector::Continue)?;
        }
        self.select(host, Selector::Finish)
    }

    fn select(&mut self, host: &mut Host<'_>, selector: Selector) -> Result<(), Fault> {
        let entry = self.plugin.entry;
        let data: *mut isize = &mut self.data;
        let mut result = NO_ERR;
        host.enter(|filter_record| unsafe { entry(selector as i16, filter_record.cast(), data, &mut result) });
        if result == NO_ERR { Ok(()) } else { Err(self.fault(host, selector, result)) }
    }

    fn fault(&self, host: &Host<'_>, selector: Selector, result: i16) -> Fault {
        let name = &self.plugin.pipl.name;
        let message = match (host.refusal(), host.suites().error_text()) {
            (Some(reason), _) => format!("{name}: {reason}"),
            (None, Some(text)) if result == REPORT_STRING => format!("{name} reported from {}: {text}", selector.name()),
            _ => format!("{name} returned {result} from {}", selector.name()),
        };
        Fault { code: result.into(), message }
    }
}
