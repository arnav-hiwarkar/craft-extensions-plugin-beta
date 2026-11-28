use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

macro_rules! counters {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        /// Process-wide counts of the work on the plugin path, taken at the host's few choke points.
        /// The scalar counts are always on (relaxed atomics); the per-kind call counts are kept only
        /// with the `testing` feature, because naming a call costs a parse of its request.
        #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(default)]
        pub struct Counters {
            /// Calls from the app into a plugin, by kind (`render`, `pass`, `layout`, `describe`, ...).
            pub plugin_calls: BTreeMap<String, u64>,
            /// Calls from a plugin back into the host, by kind (`cache_has`, `log`, `frame`, ...).
            pub host_calls: BTreeMap<String, u64>,
            $($(#[$doc])* pub $name: u64,)*
        }

        pub(crate) struct Live {
            $(pub(crate) $name: AtomicU64,)*
        }

        static LIVE: Live = Live { $($name: AtomicU64::new(0),)* };

        impl Counters {
            /// The counts since the last [`Counters::reset`].
            pub fn snapshot() -> Counters {
                let [plugin_calls, host_calls] = KINDS.lock().map(|kinds| kinds.clone()).unwrap_or_default();
                Counters { plugin_calls, host_calls, $($name: LIVE.$name.load(Ordering::Relaxed),)* }
            }

            /// Sets every count to zero.
            pub fn reset() {
                if let Ok(mut kinds) = KINDS.lock() {
                    *kinds = Default::default();
                }
                $(LIVE.$name.store(0, Ordering::Relaxed);)*
            }
        }
    };
}

counters! {
    /// Pixels staged from the host into plugin memory (inputs, and targets the plugin reads).
    pixels_to_plugin,
    /// Pixels copied back from plugin memory into the host's frame.
    pixels_from_plugin,
    /// Bytes copied into plugin memory: call requests, staged pixels, host-call replies and their data.
    bytes_to_plugin,
    /// Bytes copied out of plugin memory: call replies, returned pixels, host-call requests and their data.
    bytes_from_plugin,
    /// Plan steps the CPU plan runner executed (a fused group counts once).
    plan_steps,
    /// Plan passes that ran inside a fused pointwise step.
    fused_passes,
    /// Plan passes that ran as one host kernel.
    host_kernel_passes,
    /// Plan passes that called the plugin's own kernel.
    plugin_passes,
    /// Host GPU steps produced by lowering plans for the GPU.
    gpu_steps,
    /// WGSL sources generated while lowering plans.
    wgsl_builds,
    /// Plugin instances created (WebAssembly stores instantiated).
    instantiations,
    /// WebAssembly modules loaded, from the compiled cache or by compiling.
    module_loads,
    /// WebAssembly modules compiled because the compiled cache had no entry.
    module_compiles,
    /// Native helper processes started.
    helper_spawns,
    /// Messages sent or received over native helper sockets (calls, replies, host calls, host replies, startup).
    helper_messages,
    /// Bytes sent or received over native helper sockets, headers included.
    helper_bytes,
}

static KINDS: Mutex<[BTreeMap<String, u64>; 2]> = Mutex::new([BTreeMap::new(), BTreeMap::new()]);

pub(crate) fn add(field: fn(&Live) -> &AtomicU64, by: u64) {
    field(&LIVE).fetch_add(by, Ordering::Relaxed);
}

pub(crate) fn pixels_to_plugin(pixels: usize) {
    add(|live| &live.pixels_to_plugin, pixels as u64);
    add(|live| &live.bytes_to_plugin, (pixels * size_of::<craft_plugin::Pixel>()) as u64);
}

pub(crate) fn pixels_from_plugin(pixels: usize) {
    add(|live| &live.pixels_from_plugin, pixels as u64);
    add(|live| &live.bytes_from_plugin, (pixels * size_of::<craft_plugin::Pixel>()) as u64);
}

pub(crate) fn plugin_call(request: &[u8]) {
    add(|live| &live.bytes_to_plugin, request.len() as u64);
    kind(0, request);
}

pub(crate) fn host_call(request: &[u8], bulk: usize) {
    add(|live| &live.bytes_from_plugin, (request.len() + bulk) as u64);
    kind(1, request);
}

fn kind(table: usize, request: &[u8]) {
    if !cfg!(feature = "testing") {
        return;
    }
    #[derive(Deserialize)]
    struct Tagged<'a> {
        #[serde(borrow)]
        call: Cow<'a, str>,
    }
    let name = serde_json::from_slice::<Tagged>(request).map_or(Cow::Borrowed("malformed"), |tagged| tagged.call);
    if let Ok(mut kinds) = KINDS.lock() {
        match kinds[table].get_mut(name.as_ref()) {
            Some(count) => *count += 1,
            None => {
                kinds[table].insert(name.into_owned(), 1);
            }
        }
    }
}
