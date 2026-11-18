use crate::host::{AppEvent, AppHost, Command, HookPoint, OpError, OpSpec, PixelRegion};
use craft_ext_core::classes::ClassTable;
use craft_ext_core::contract::Provided;
use craft_ext_core::id::ExtensionId;
use craft_ext_core::permission::Permission;
use craft_ext_core::ui::Node;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub plugin: ExtensionId,
    pub name: String,
    pub contribution: Option<String>,
    pub contributions: Vec<String>,
    pub granted: Vec<Permission>,
}

pub(crate) struct Acting<'a, H> {
    pub(crate) host: &'a mut H,
    pub(crate) caller: &'a Identity,
}

impl<H: AppHost> AppHost for Acting<'_, H> {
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
        self.host.op_as(self.caller, id, args)
    }

    fn begin(&mut self, label: &str) -> Result<(), OpError> {
        self.host.begin(label)
    }

    fn commit(&mut self) {
        self.host.commit();
    }

    fn abort(&mut self) {
        self.host.abort();
    }

    fn read_pixels(&self, region: &PixelRegion, into: &mut [u8]) -> Result<(), OpError> {
        self.host.read_pixels(region, into)
    }

    fn write_pixels(&mut self, region: &PixelRegion, from: &[u8]) -> Result<(), OpError> {
        self.host.write_pixels(region, from)
    }

    fn present(&mut self, plugin: &ExtensionId, surface: &str, tree: Node) -> Result<(), OpError> {
        self.host.present(plugin, surface, tree)
    }

    fn poll_events(&mut self, into: &mut Vec<AppEvent>) {
        self.host.poll_events(into);
    }

    fn hook_points(&self) -> &[HookPoint] {
        self.host.hook_points()
    }

    fn gpu(&self) -> Option<&Self::Gpu> {
        self.host.gpu()
    }

    fn provided(&self) -> Provided {
        self.host.provided()
    }
}
