use crate::Word;
use craft_ext_core::{id::ExtensionId, version::Version};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Process {
    Running { pid: u32 },
    Idle,
    Stopped,
    Crashed,
}

impl Process {
    pub fn word(self) -> Word {
        match self {
            Process::Running { .. } => Word::ProcessRunning,
            Process::Idle => Word::ProcessIdle,
            Process::Stopped => Word::ProcessStopped,
            Process::Crashed => Word::ProcessCrashed,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crash {
    pub id: ExtensionId,
    pub version: Version,
    pub reason: String,
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    pub id: ExtensionId,
    pub op: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCommand {
    StopAll,
    Resume,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Runtime {
    pub halted: bool,
    pub running: Vec<(ExtensionId, u32)>,
    pub activity: Vec<Activity>,
    pub crashes: Vec<Crash>,
}

impl Runtime {
    pub const RECENT: usize = 20;

    pub fn process(&self, id: &ExtensionId) -> Process {
        if self.halted {
            Process::Stopped
        } else if let Some((_, pid)) = self.running.iter().find(|(r, _)| r == id) {
            Process::Running { pid: *pid }
        } else if self.crashes.iter().any(|c| &c.id == id) {
            Process::Crashed
        } else {
            Process::Idle
        }
    }

    pub fn recent_activity(&self, id: &ExtensionId) -> Vec<String> {
        self.activity.iter().rev().filter(|a| &a.id == id).take(Self::RECENT).map(|a| a.op.clone()).collect()
    }

    pub fn recent_crashes(&self, id: &ExtensionId) -> Vec<Crash> {
        let mut crashes: Vec<Crash> = self.crashes.iter().filter(|c| &c.id == id).cloned().collect();
        crashes.sort_by_key(|c| std::cmp::Reverse(c.at));
        crashes.truncate(Self::RECENT);
        crashes
    }
}
