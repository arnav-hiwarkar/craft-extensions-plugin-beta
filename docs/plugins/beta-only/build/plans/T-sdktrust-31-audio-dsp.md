# T-sdktrust-31-audio-dsp: craft-audio-dsp
Dep T-cmd-F1 is merged (f38c8e7f6). New crate craft-libs `crates/audio-dsp` (`craft-audio-dsp`). SoundCraft keeps
`soundcraft-dsp` until it switches in its own task; nothing is deleted here.

## Design

- One crate, one module per block, ported from `soundcraft/crates/dsp/src/{biquad,meter,osc,pan,spectrum,util}.rs`
  and `plugins/synth.rs` (Adsr, Svf). Behaviour and sanitising (`sane_sr`, `flush`, NaN/inf clamps) carry over
  unchanged, so SoundCraft's switch is a rename. Doc comments are dropped (no comments in craft-libs).
- `#![cfg_attr(not(test), no_std)]` + `extern crate alloc`. Constructors may allocate (bounded: channels
  1..=64, delay <= 1<<26, FFT order <= 18); every `process`/`next`/`analyze`/read method is allocation-free.
  This makes wasm32 and the craft-guest re-export trivial, and the counting-allocator test proves the RT rule.
- Math through `libm` 0.2.16 (MIT, already in Cargo.lock), f64 forms for coefficient design; no `std` float
  methods in non-test code (the no_std build refuses them).
- FFT: rustfft is std-only and allocates; replace with an in-crate iterative radix-2 complex FFT with
  precomputed twiddles and bit-reverse table (power-of-two only, chosen by `order`, so no invalid sizes exist).
  `Spectrum` owns window and buffers and returns a borrowed dB slice: same scaling as soundcraft's
  `magnitude_db` (Hann, `2/(n*0.5)`, floor -144).
- Oversampling (new): cascaded linear-phase half-band FIR stages (M = 24, 49-tap Kaiser beta 8 windowed sinc,
  centre 0.5, even offsets zero) for 2x/4x/8x. Stage k adds M*2^(1-k) base samples, so latency is 24, 36, 42.
  FIR over IIR allpass because latency must be exact and reported for CLAP `latency`.
- SVF: Simper TPT form for all modes; the bilinear twin of the RBJ biquad, which gives a literal reference.
- `LoudnessMeter` gains EBU R128 loudness range (Tech 3342): a second 1800-bin histogram of short-term
  loudness filled per 100 ms sub-block once 3 s exist; LRA = p95 - p10 above -70 LUFS and the -20 LU relative gate.
- Allocation test: dev-dep `allocation-counter = "0.8.1"` (MIT/Apache-2.0, no deps, thread-local counts) installs
  the global allocator itself, so the crate keeps `unsafe_code = "forbid"` and needs no unsafe.toml row.
- `serde` feature (optional `serde = { workspace = true, optional = true }`) derives Serialize/Deserialize on
  `FilterType`, `SvfMode`, `Waveform`, `PanLaw`, `Factor` as soundcraft does today.

## Files (all under craft-libs/crates/audio-dsp)

`Cargo.toml`: workspace package fields, `[lints] workspace = true`, `[features] serde = ["dep:serde"]`,
`libm = "0.2.16"`, optional serde, dev-dep `allocation-counter = "0.8.1"`; description lists the blocks.

`src/lib.rs`: the deny line from crates/audio/src/lib.rs (`unwrap_used, expect_used, panic, unimplemented,
todo, unreachable`), `pub mod biquad, svf, smooth, delay, oversample, envelope, meter, osc, pan, fft;`,
`mod util; #[cfg(test)] mod tests;`, and
`pub const MIN_DB: f32 = -144.0; pub fn db_to_gain(db: f32) -> f32; pub fn gain_to_db(g: f32) -> f32;`
(bodies from soundcraft lib.rs). Indexing via `get`/`zip` as in soundcraft (never-crash rule).

`src/util.rs` (pub(crate)): `sane_sr`, `MAX_CHANNELS = 64`, `ms_to_samples`, `time_coef`, `flush` (verbatim).

`src/biquad.rs`: `pub enum FilterType {LowPass, HighPass, BandPass, Notch, Peak, LowShelf, HighShelf, AllPass,
LowPass1, HighPass1}`; `pub struct Coeffs {pub b0,b1,b2,a1,a2: f32}` with `IDENTITY`,
`design(kind, freq, q, gain_db, sample_rate) -> Coeffs`, `magnitude_db(&self, freq, sample_rate) -> f32`;
`pub struct Biquad {pub coeffs}` with `new, design, set, reset, process_sample(&mut self, f32) -> f32,
process_block(&mut self, &mut [f32]), magnitude_db`; `pub fn butterworth_qs(order: usize) -> &'static [f32]`;
`pub struct DcBlocker` with `new(cutoff_hz, sr), set_cutoff, reset, process(f32) -> f32`.

`src/svf.rs`: `pub enum SvfMode {LowPass, HighPass, BandPass, Notch, AllPass, Peak, LowShelf, HighShelf}`;
`pub struct SvfCoeffs` with `design(mode, freq, q, gain_db, sample_rate) -> SvfCoeffs` (same clamps as
biquad); `pub struct Svf` with `new(SvfCoeffs), set(...same args), reset, process_sample, process_block`.
Set per-sample is cheap (no state reset), for modulated cutoffs.

`src/smooth.rs`: `pub struct Smoother` (soundcraft util::Smoother made public): `new(v), set_time(ms, sr),
set(v), snap, value, settling, next() -> f32, advance(n: usize) -> f32`; `powi` via `libm::powf`.

`src/delay.rs`: `pub struct DelayLine` with `new(max_delay: usize) -> DelayLine` (replaces `allocate`),
`clear, max_delay() -> f32, push(f32), tap(usize) -> f32, read(f32) -> f32, read_cubic(f32) -> f32`.

`src/oversample.rs`: `pub enum Factor {X2, X4, X8}`; `pub struct Oversampler` with
`new(factor: Factor, max_block: usize) -> Oversampler` (max_block clamped 1..=8192, buffers sized
max_block*8), `factor() -> usize, latency() -> usize, reset(),
process(&mut self, block: &mut [f32], f: impl FnMut(&mut [f32]))` (blocks longer than max_block run in
max_block chunks). Private `HalfBand` per stage holds the 25 non-zero taps (computed once in `new`) and
fixed `[f32; 64]` up and down history rings.

`src/envelope.rs`: `pub enum Stage {Idle, Attack, Decay, Sustain, Release}`, `pub struct AdsrRates` with
`new(a_ms, d_ms, sustain, r_ms, sr)`, `pub struct Adsr` with `new, gate_on, gate_off, stage(), level(),
next(&mut self, &AdsrRates) -> f32` (synth.rs verbatim, SILENT 1e-5); `pub struct Follower` with
`new(attack_ms, release_ms, sr), set_times, reset, process(x: f32) -> f32` (peak, one-pole attack/release
via `time_coef`, `flush`).

`src/meter.rs`: `PeakMeter`, `RmsMeter` verbatim; `LoudnessMeter` verbatim except
`process(&mut self, channels: &[&[f32]])` (frames = shortest slice) and new `loudness_range_lu() -> f32`.

`src/osc.rs`: `pub enum Waveform` (+ `ALL`, `from_index`); `pub struct Osc` with `new(seed: u32), reset,
phase() -> f32, set_phase(f32), next(wave, inc) -> f32`; `pub struct Rng` (`new, next_u32, bipolar`);
`pub struct PinkNoise` (`new, next`); `pub fn note_hz(note: f32) -> f32`.

`src/pan.rs`: whole soundcraft pan.rs (PanLaw, gains, MAX_SPEAKERS, SpeakerPos, SurroundParams,
puck_azimuth, azimuth_to_puck, direction_gains, surround_gains, ambisonic_encode, ambisonic_decode),
`rem_euclid`/`atan2`/`to_degrees` replaced by libm/core forms.

`src/fft.rs`: `pub struct Complex {pub re: f32, pub im: f32}`; `pub const MAX_ORDER: u32 = 18`;
`pub struct Fft` with `new(order: u32) -> Fft` (order clamped 1..=18), `len()`, `forward(&self, &mut [Complex])`,
`inverse(&self, &mut [Complex])` (scaled 1/n; a slice of the wrong length is left untouched);
`pub struct Spectrum` with `new(order: u32)`, `bins() -> usize` (= len/2+1),
`analyze(&mut self, samples: &[f32]) -> &[f32]` (zero-pad/truncate, non-finite -> 0); `pub fn bin_hz(k, len, sr) -> f32`.

## Registration and commit (extra paths)

- `craft-libs/Cargo.toml`: add `craft-audio-dsp = { path = "crates/audio-dsp" }` to `[workspace.dependencies]`.
- `craft-libs/Cargo.lock`: cargo adds `craft-audio-dsp` and `allocation-counter`. Other agents edit both files,
  so stage only our hunks (`git diff` -> patch of our hunks -> `git apply --cached`), plus `git add crates/audio-dsp`;
  commit `T-sdktrust-31-audio-dsp: craft-audio-dsp no_std real-time DSP building blocks [skip ci]` + trailer.

## Tests (literal assertions; module `tests` in each file, cross-block in src/tests.rs)

- `biquad::tests::rbj_lowpass_reference_coefficients`: LowPass 1000 Hz, Q 0.70710677, 48 kHz ->
  b0 0.0039161267, b1 0.0078322533, b2 0.0039161267, a1 -1.8153411, a2 0.8310056 (each within 1e-6).
- `peak_gain_at_center` (+6.0 dB +-0.01 at 1 kHz, |20 Hz| < 0.1), `lowpass_minus3_at_cutoff` (-3.01 +-0.05 for
  LowPass and HighPass1), `measured_sine_matches_magnitude_db`: 1 kHz and 5 kHz sines through Peak +6/Q1/1 kHz
  and LowShelf -9/200 Hz; steady-state RMS ratio in dB within 0.05 of `magnitude_db`; `hostile_inputs` (ported).
- `svf::tests::svf_matches_biquad_impulse`: for all 8 modes at (1 kHz, Q 0.7, +-6 dB, 48 kHz) the 512-sample
  impulse responses of Svf and the matching Biquad differ by < 1e-4 per sample; `svf_hostile_inputs` -> finite, NaN in -> 0.0.
- `smooth::tests::one_pole_time_constant`: 0 -> 1 at 10 ms/48 kHz, after 480 `next()` value in 0.632..0.633;
  `advance(480)` from the same start equals the 480 `next()` result within 1e-5; `set(NaN)` keeps the target.
- `delay::tests::integer_and_fractional_taps`: push 0..10 -> `tap(1) == 9.0`, `read(2.5) == 7.5`,
  `read_cubic(3.0) == 7.0`, `read(f32::NAN) == 9.0`; `new(usize::MAX).max_delay() == (1<<26) as f32 - 3.0`.
- `oversample::tests::latency_is_exact`: latency X2 24, X4 36, X8 42; 0.5-amp 1 kHz sine, 4096 samples in
  128-blocks, identity closure: |out[n] - in[n - latency]| < 1e-3 for n in 1024..4096.
  `up_images_are_70_db_down`: X2, 18 kHz sine at 48 kHz, closure copies the 96 kHz signal; order-14 Spectrum
  at 30 kHz bin <= 18 kHz bin - 70.0. `down_aliases_are_70_db_down`: closure adds a 0.5 sine at 30 kHz (96 kHz
  rate) to silence; output RMS dBFS < -70.0.
- `envelope::tests::adsr_stages`: rates (10, 100, 0.5, 100 ms, 48 kHz): after 481 `next` stage Decay and
  level > 0.99; after 48_000 more stage Sustain, level 0.5; gate_off then 4_800 `next` level within 2e-5 of
  0.0005; after 48_000 more stage Idle, level 0.0. `follower_attack_and_release`: step 1.0, attack 10 ms:
  after 480 samples 0.632..0.633; then zeros, release 100 ms: after 4_800 samples 0.632*0.3679 +-0.002.
- `meter::tests`: ported `true_peak_matches_the_shifted_history`, `peak_meter_ballistics`,
  `true_peak_catches_intersample_overs` (> -0.5 dBTP), `loudness_stays_bounded_at_low_sample_rates`,
  `loudness_gating_ignores_silence`, `loudness_997hz_minus20_stereo_reads_minus20`.
  `ebu_tech_3341_cases`: stereo 1 kHz sine segments, 48 kHz: [(-23 dBFS, 20 s)] and [(-33, 20 s)] give M, S
  and I = level +-0.1; [(-36,10),(-23,20),(-36,10)], [(-72,10),(-36,10),(-23,20),(-36,10),(-72,10)] and
  [(-26,20),(-20,20.1),(-26,20)] give I = -23.0 +-0.1. `ebu_tech_3342_cases`: [(-20,20),(-30,20)] LRA 10 +-1,
  [(-20,20),(-15,20)] 5 +-1, [(-40,20),(-20,20)] 20 +-1, [(-50,20),(-35,20),(-20,20),(-35,20),(-50,20)] 15 +-1.
- `osc::tests`: Sine with inc 0.25 gives 0, 1, 0, -1 (within 1e-6); every waveform at inc 440/48000 over
  48_000 samples stays within |x| <= 1.05 and is finite; `Osc::new(7)` twice gives bit-identical white noise;
  48_000 white samples mean within 0.02 of 0; `note_hz(69.0) == 440.0`.
- `pan::tests`: ported `center_levels`, `surround_energy_is_constant`, `surround_point_positions`.
- `fft::tests::forward_matches_naive_dft`: order 10, xorshift +-1 input, max |X - DFT_f64| < 0.01;
  `inverse_restores_input` within 1e-5; `sine_peak_near_zero_db` (order 12, bin 100 within 0.1 dB of 0,
  `bins() == 2049`); `Fft::new(99).len() == 1 << 18`.
- `tests::process_allocates_nothing`: build one of every block outside, then
  `allocation_counter::measure(|| ...)` runs 4 x 128-frame blocks through Biquad, Svf (set per sample),
  Smoother, DcBlocker, DelayLine push/read/read_cubic, Oversampler X8, Adsr, Follower, PeakMeter, RmsMeter,
  LoudnessMeter (stereo `&[&l, &r]`) plus all its getters, Osc for every Waveform, pan::gains,
  surround_gains, ambisonic_encode, Fft forward/inverse and Spectrum::analyze; `assert_eq!(info.count_total, 0)`.
- `tests::block_cuts_do_not_change_output`: Biquad, Svf, Oversampler X4 over 4096 samples in blocks of 1, 7, 128
  and 4096 give bit-identical output (`to_bits`).

## Checks (run in /Users/ash/Projects/plugin-beta/craft-libs)

```
L=/Users/ash/Projects/plugin-beta/craft-extensions/docs/plugins/beta-only/build/bin/lcargo
$L test -p craft-audio-dsp
$L check -p craft-audio-dsp --target wasm32-unknown-unknown
$L clippy -p craft-audio-dsp --all-targets --features serde -- -D warnings
rustfmt --edition 2024 crates/audio-dsp/src/*.rs
```
