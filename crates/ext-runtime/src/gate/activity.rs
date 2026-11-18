use craft_ext_core::id::ExtensionId;
use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub plugin: ExtensionId,
    pub op: String,
}

#[derive(Debug)]
pub struct Activity {
    entries: VecDeque<Entry>,
    capacity: usize,
}

impl Activity {
    pub const CAPACITY: usize = 256;

    pub fn with_capacity(capacity: usize) -> Self {
        Self { entries: VecDeque::with_capacity(capacity.max(1)), capacity: capacity.max(1) }
    }

    pub(crate) fn record(&mut self, plugin: &ExtensionId, op: String) {
        if self.entries.len() == self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back(Entry { plugin: plugin.clone(), op });
    }

    pub fn entries(&self) -> impl DoubleEndedIterator<Item = &Entry> {
        self.entries.iter()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl Default for Activity {
    fn default() -> Self {
        Self::with_capacity(Self::CAPACITY)
    }
}
