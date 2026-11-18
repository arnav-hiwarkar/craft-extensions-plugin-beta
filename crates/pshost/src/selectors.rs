use crate::load::Plugin;
use crate::pixels::{Image, Tiles};
use crate::record::{self, BAD_PARAMETERS, Handle, Host, NO_ERR};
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
        cancel: Cancel,
        progress: &mut dyn FnMut(i32, i32),
    ) -> Result<(Image, Option<Vec<u8>>), Fault> {
        let ask = parameters.is_none();
        if let Some(bytes) = parameters {
            record::dispose_handle(self.parameters);
            self.parameters = record::new_handle_with(bytes);
        }
        let mut host = Host::new(Tiles::new(image), self.parameters, cancel, progress);
        let outcome = self.lifecycle(&mut host, ask);
        self.parameters = host.parameters();
        outcome?;
        Ok((host.into_tiles().into_output(), record::handle_bytes(self.parameters)))
    }

    fn lifecycle(&mut self, host: &mut Host<'_>, ask: bool) -> Result<(), Fault> {
        if ask {
            self.select(host, Selector::Parameters)?;
        }
        self.select(host, Selector::Prepare)?;
        self.select(host, Selector::Start)?;
        loop {
            if host.advance() != NO_ERR {
                return Err(Fault { code: BAD_PARAMETERS.into(), message: format!("{} asked for tiles outside the image", self.plugin.pipl.name) });
            }
            if host.is_done() {
                break;
            }
            if host.cancelled() {
                return Err(self.fault(Selector::Continue, USER_CANCELED));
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
        self.check(selector, result)
    }

    fn check(&self, selector: Selector, result: i16) -> Result<(), Fault> {
        if result == NO_ERR { Ok(()) } else { Err(self.fault(selector, result)) }
    }

    fn fault(&self, selector: Selector, result: i16) -> Fault {
        Fault { code: result.into(), message: format!("{} returned {result} from {}", self.plugin.pipl.name, selector.name()) }
    }
}
