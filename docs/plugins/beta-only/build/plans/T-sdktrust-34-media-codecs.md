# T-sdktrust-34-media-codecs plan

## Retarget: the facade is its own crate, `craft-media-codec`

`craft-media::codec` cannot exist. craft-audio depends on craft-media, and craft-image-codecs,
craft-webp and craft-pdf reach it through craft-video and craft-svg. Cargo rejects cycles even
through optional deps: a toy workspace (`a` with optional `b`, `b` depending on `a`) makes
`cargo metadata` fail with "cyclic package dependency". A dev-dependency builds a second copy of
craft-media, so unit tests cannot type-check against it. The repo already settled this case:
`craft-media-source` lives in its own crate "so it can depend on `craft-audio` without a cycle".

The decision:
- New crate `crates/media-codec`, package `craft-media-codec`. craft-media stays unchanged (no `codec` feature).
- The accept tests become `tests::{decode_each_format_fixture, encode_round_trip, pool_caps_at_8,
  remote_references_refused}` under `lcargo test -p craft-media-codec`.
- T-sdktrust-35 (`crates/media/src/codec/video/**`) and T-rt-39 retarget to
  `crates/media-codec/src/video/**` and depend on `craft-media-codec`.

## Design
One entry point, `DecoderPool`; every decode and every encode holds one of its 8 slots. Each call
runs `sniff::identify`, then `open::admit` (which refuses references), then dispatches to the
existing crate that owns the format. The facade parses no format itself, and its only global state is
the pool `OnceLock`. Input is `&[u8]` only, as every underlying crate takes, so no decoder sees a
path or URL. Every external reference is refused (fail closed); no resolver is offered, because no
codec crate could use one.

## Files (all new, `crates/media-codec/`)

**`Cargo.toml`**: workspace package fields and `[lints] workspace = true`.
- deps: `craft-media` (`isobmff`), `craft-sniff`, `craft-psd`, `craft-raw`, `craft-gif`,
  `craft-image-codecs` (`heif`, `avif-decode`), `craft-webp` (`vp8`),
  `craft-audio` (`decode`, `pcm-encode`, `aac-encode`), `craft-pdf` (`raster`), `thiserror`,
  `image = { version = "0.25", default-features = false, features = ["png"] }` (APNG frames, same version as image-codecs).
- dev-deps: `craft-heif` (`testdata`), `craft-audio` (`flac-encode`, `mp3-encode`, `opus-encode`),
  `craft-media` (`ogg`), `flate2 = { version = "1.1.10", default-features = false, features = ["zlib-rs"] }`.

**`src/lib.rs`**: `#![forbid(unsafe_code)]` and the house `#![deny(clippy::unwrap_used, ...)]` line. Modules:
`pool sniff open media still animation audio pdf encode error`, plus `#[cfg(test)] fixtures tests`.
It re-exports `DecoderPool`, `MAX_DECODES`, `Format`, `identify`, `media::*`, `Encode`,
`StillFormat`, `AnimationFormat`, `AudioFormat` and `CodecError`.

**`src/media.rs`** (`Image` = `craft_image_codecs::Image`):
- `pub enum Media { Still(Image), Animation(Animation), Raw(Raw), Audio(Audio), Page(Page) }`
- `Animation { width, height, frames: Vec<craft_image_codecs::AnimationFrame> }`,
  `Raw { sensor: craft_raw::RawImage, preview: Option<Image> }`,
  `Audio { info: craft_audio::AudioInfo, buffer: craft_audio::AudioBuffer }`,
  `Page { index, count, width, height, premultiplied_rgba: Vec<u8> }`
- `Limits { image: craft_image_codecs::Limits, raw: craft_raw::Limits, max_frames: usize, max_audio_samples: u64 }`
  (default: the crate defaults, 4096 frames, `1 << 28` samples) and
  `DecodeOptions { limits, page: usize, page_scale: f32 }` (default: page 0, scale 1.0).

**`src/error.rs`**: `#[non_exhaustive] pub enum CodecError` (thiserror): `UnknownFormat`, `Playlist`,
`RemoteReference(String)`, `Unsupported(&'static str)`, `PageOutOfRange { page, count }`,
`TooManyFrames(usize)`, `#[from]` for the image-codecs, raw, psd and audio errors, and
`Pdf(String)` / `Animation(String)` for the Display text of errors that have no `From`.

**`src/sniff.rs`**: `pub enum Format { Png, Apng, Jpeg, Tiff, WebP, Gif, Avif, Heic, Exr, Psd, Raw, Wav, Mp3, Flac, Ogg, Aac, M4a, Pdf }`.
`pub fn identify(bytes: &[u8]) -> Result<Format, CodecError>` checks in order:
1. Playlists, in the first 512 bytes after a BOM and whitespace: `#EXTM3U`, `[playlist]`, `<asx`,
   `<smil`, `<MPD`, or `<?xml` then `<playlist`/`<smil`/`<MPD` → `Err(Playlist)`.
2. `craft_raw::probe(bytes).is_some()` → `Raw`. This comes before TIFF because CR2, NEF and DNG are TIFF.
3. `craft_sniff::identify`: PNG with `acTL` before `IDAT` → `Apng` (bounded chunk walk); Opus/Ogg →
   `Ogg`; video kinds → `Err(Unsupported("video"))` until T-sdktrust-35; anything else → `Err(UnknownFormat)`.

**`src/open.rs`**: `pub(crate) fn admit(bytes, format) -> Result<(), CodecError>`. For Avif, Heic and
M4a it walks `craft_media::isobmff::boxes` through `moov/trak/mdia/minf/dinf/dref` and
`meta` (FullBox: skip 4 bytes) `/dinf/dref`, at most 8 levels deep.
- A `url ` or `urn ` entry with flags bit 0 clear → `RemoteReference(location)`, the NUL-terminated
  UTF-8 after the flags (`"(unnamed)"` when empty).
- `alis` with that bit clear → `RemoteReference("alis")`; `moov/rmra` → `RemoteReference("rmra")`. No other format has a reference its decoder would follow, and the PDF backend never fetches.

**`src/pool.rs`**: `pub const MAX_DECODES: usize = 8` and `pub struct DecoderPool { busy: Mutex<usize>, freed: Condvar }`:
- `pub fn get() -> &'static DecoderPool` (static `OnceLock`), `pub(crate) fn new()`, `pub fn in_flight(&self) -> usize`,
  `pub fn decode(&self, bytes: &[u8], options: &DecodeOptions) -> Result<Media, CodecError>`, `pub fn encode(&self, request: &Encode<'_>) -> Result<Vec<u8>, CodecError>`
- `pub(crate) fn slot(&self) -> Slot<'_>` waits while `busy == MAX_DECODES`. `Slot::drop` decrements
  and calls `notify_one`. A poisoned lock is recovered with `PoisonError::into_inner`.

**Decoders** (`pub(crate) fn decode(bytes, format, &DecodeOptions) -> Result<Media, CodecError>` in each module):
- `still.rs`: Png, Jpeg, Tiff, Avif, Heic and Exr → `craft_image_codecs::decode_as_with`.
  Psd → `PsdFile::from_bytes(b)?.composite_rgba8()?` → `Image::from_raw(w, h, Rgba, U8, data)`.
  Raw → `craft_raw::decode_with(b, &limits.raw)?`, preview = `craft_raw::embedded_preview(b)` decoded by image-codecs.
- `animation.rs`:
  - Gif → `decode_gif_frames`; WebP → `decode_webp_frames`; a single frame returns `Media::Still`. Apng → `image::codecs::png::PngDecoder::with_limits(Cursor, limits)?.apng()?.into_frames()`, each
    frame → `AnimationFrame { image: Image::from_raw(..Rgba, U8..), delay_ms: numer / denom }`.
  - Over `max_frames` → `TooManyFrames`; total bytes over `limits.image.max_alloc` → an `Image` error.
- `audio.rs`: Wav, Mp3, Flac, Ogg, Aac and M4a → `craft_audio::decode_with(b, None, &DecodeOptions { track: None, max_samples })`.
- `pdf.rs`: `craft_pdf::open_slice(b, None)`; `page >= count` → `PageOutOfRange`; then
  `raster::render(&pages[page], &RenderCache::new(), &InterpreterSettings::default(), &Options { scale: [s, s], background: [255; 4], .. })`.

**`src/encode.rs`**: `StillFormat { Png, Jpeg, Tiff, Exr, WebP, Gif }`, `AnimationFormat { Gif, WebP }`,
`AudioFormat { Aac, Wav }`, `pub enum Encode<'a>`:
- `Still { image: &'a Image, format, options: &'a craft_image_codecs::EncodeOptions }` → `craft_image_codecs::encode`.
- `Animation { animation: &'a Animation, format, loop_count: u16, quality: u8 }`. Frames must be
  canvas-size Rgba/U8, otherwise `Unsupported`.
  - Gif → `craft_gif::write::animation` with `RgbaFrame { pixels, delay_cs: delay_ms / 10 }` and `loop_forever: loop_count == 0`.
  - WebP → `craft_webp::anim::lossy_animation(w, h, &[(pixels, delay_ms)], quality, &AnimOptions { loop_count, .. })`.
- `Audio { buffer: &'a AudioBuffer, format }` → `craft_audio::encode(buffer, &EncodeOptions::new(EncodeFormat::Aac | Wav))`.

**`src/fixtures.rs`** (test-only; built in memory by the suite's own encoders):
- `quad()`: 16×8 RGBA8 in red/green/blue/white quadrants. Its PNG, JPEG, TIFF, EXR, GIF and
  lossless-WebP stills come from `craft_image_codecs::encode`.
- `heic()`: `craft_heif::testdata::build`, 64×64. `avif()`: `include_bytes!("../../image-codecs/tests/fixtures/avif/quad-444-gbr-lossless.avif")`, 33×17.
  `psd()`: `PsdBuilder::new(16, 8).composite(..).to_bytes()`. `dng()`: `write_dng_view` of a 16×16, 3-sample LinearRaw `DngImage`.
- 3-frame, 16×8, 100 ms animations: GIF (`craft_gif::write::animation`), WebP (`lossy_animation`),
  APNG (`craft_image_codecs::apng::encode` over filter-0 rows, zlib'd with flate2).
- `tone()`: 0.5 s of 440 Hz stereo at 48 kHz, written as WAV, FLAC, MP3 and AAC/M4A by
  `craft_audio::encode`. Ogg Opus: `opus::encoder::Encoder::new(2, 96_000)` packets plus `opus_head`/`opus_tags` into `ogg::PageWriter`.
- `pdf()`: a 40×20 pt page, content `1 0 0 rg 0 0 40 20 re f`. `mp4_with_dref(flags, location)`, `heif_with_dref(flags, location)` and `mov_with_rmra()`: hand-built box trees.

Nothing is deleted. craft-media-source stays the compositor opener hub, and its openers can call this pool later.

## Tests (`src/tests.rs`)

**`decode_each_format_fixture`**:
- `identify` names every fixture correctly. Png, Jpeg, Tiff, Exr, WebP, Gif and Psd decode to `Media::Still` at (16,8); Avif at (33,17); Heic at (64,64).
  The Png, Tiff, WebP and Psd bytes equal `quad()`'s.
- Raw: `sensor.width == 16 && sensor.height == 16 && sensor.cpp == 3`. Animations: `frames.len() == 3`, `frames[1].delay_ms == 100`.
- Audio: `sample_rate == 48_000`, `channels == 2`; WAV and FLAC also have `buffer.channels[0].len() == 24_000`.
- PDF: `Page { index: 0, count: 1, width: 40, height: 20 }` with `premultiplied_rgba[0..4] == [255, 0, 0, 255]`.
  `page: 1` → `Err(PageOutOfRange { page: 1, count: 1 })`.

**`encode_round_trip`**:
- Every `StillFormat` re-decodes at (16,8); Png, Tiff and lossless WebP give back `quad()`'s bytes.
- The Gif and WebP animations re-decode to 3 frames. WAV samples come back within `1e-4`; AAC comes back at 48 kHz stereo. A Gray animation frame → `Err(Unsupported(_))`.

**`remote_references_refused`**:
- `b"#EXTM3U\nhttps://example.invalid/seg0.ts\n"` and `b"[playlist]\nFile1=http://example.invalid/a.mp3\n"` → `Err(Playlist)`.
- `mp4_with_dref(0, "https://example.invalid/a.m4a")` → `Err(RemoteReference("https://example.invalid/a.m4a".into()))`.
- `heif_with_dref(0, "file:///etc/passwd")` and `mov_with_rmra()` → `RemoteReference` with that location and with `"rmra"`.
  The self-contained AAC fixture (flags 1) → `Ok(Media::Audio(_))`.

**`pool_caps_at_8`**:
- `std::ptr::eq(DecoderPool::get(), DecoderPool::get())`. Hold 8 `slot()`s, then `in_flight() == 8`.
- A scoped thread's `pool.decode(png)` result goes into an mpsc channel. `recv_timeout(300 ms)` is an `Err`
  and `in_flight()` is still 8. Drop one slot: `recv_timeout(10 s)` returns `Still` (16,8).
  After dropping the rest, `in_flight() == 0`.
- 32 threads decoding through one pool all return `Ok`, with a recorded peak `in_flight() <= 8`.

## Extra paths

`crates/media-codec/**`; root `Cargo.toml` (one `[workspace.dependencies]` line,
`craft-media-codec = { path = "crates/media-codec" }`; the `crates/*` glob already makes it a member); `Cargo.lock`.

## Checks

```
B=/Users/ash/Projects/plugin-beta/craft-extensions/docs/plugins/beta-only/build/bin/lcargo; cd /Users/ash/Projects/plugin-beta/craft-libs
$B test -p craft-media-codec && $B clippy -p craft-media-codec --all-targets -- -D warnings
rustfmt --edition 2024 crates/media-codec/src/*.rs; rg -n '//' crates/media-codec/src --glob '*.rs' | rg -v '://'  # expect no output
```
