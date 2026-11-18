use craft_ext_ipc::{Access, Buffer, Channel, Error, Fault, Format, Layout, Message};
use serde::{Deserialize, Serialize};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

const FIXTURE: &str = r#"
#include <stdint.h>
#include <string.h>

typedef unsigned char Boolean;
typedef char **Handle;
typedef void *BufferID;
typedef struct { int16_t v, h; } Point;
typedef struct { int16_t top, left, bottom, right; } Rect;
typedef struct { uint16_t red, green, blue; } RGBColor;

typedef struct {
  int16_t version, count;
  int16_t (*allocate)(int32_t, BufferID *);
  char *(*lock)(BufferID, Boolean);
  void (*unlock)(BufferID);
  void (*release)(BufferID);
  int32_t (*space)(void);
} BufferProcs;

typedef struct {
  int16_t version, count;
  Handle (*make)(int32_t);
  void (*dispose)(Handle);
  int32_t (*size)(Handle);
  int16_t (*resize)(Handle, int32_t);
  char *(*lock)(Handle, Boolean);
  void (*unlock)(Handle);
  void (*recover)(int32_t);
  void (*disposeRegular)(Handle);
} HandleProcs;

typedef struct {
  int32_t serialNumber;
  Boolean (*abortProc)(void);
  void (*progressProc)(int32_t, int32_t);
  Handle parameters;
  Point imageSize;
  int16_t planes;
  Rect filterRect;
  RGBColor background, foreground;
  int32_t maxSpace, bufferSpace;
  Rect inRect;
  int16_t inLoPlane, inHiPlane;
  Rect outRect;
  int16_t outLoPlane, outHiPlane;
  void *inData;
  int32_t inRowBytes;
  void *outData;
  int32_t outRowBytes;
  Boolean isFloating, haveMask, autoMask;
  Rect maskRect;
  void *maskData;
  int32_t maskRowBytes;
  unsigned char backColor[4], foreColor[4];
  uint32_t hostSig;
  void *hostProc;
  int16_t imageMode;
  int32_t imageHRes, imageVRes;
  Point floatCoord, wholeSize;
  int32_t monitor[10];
  void *platformData;
  BufferProcs *bufferProcs;
  void *resourceProcs, *processEvent, *displayPixels;
  HandleProcs *handleProcs;
  Boolean supportsDummyChannels, supportsAlternateLayouts;
  int16_t wantLayout, filterCase, dummyPlaneValue;
  void *premiereHook;
  int16_t (*advanceState)(void);
  Boolean supportsAbsolute, wantsAbsolute;
  void *getPropertyObsolete;
  Boolean cannotUndo, supportsPadding;
  int16_t inputPadding, outputPadding, maskPadding;
  char samplingSupport, reservedByte;
  int32_t inputRate, maskRate;
  void *colorServices;
  int16_t layerPlanes[19];
  int32_t inColumnBytes, inPlaneBytes, outColumnBytes, outPlaneBytes;
  void *imageServicesProcs, *propertyProcs;
  int16_t inTileHeight, inTileWidth;
  Point inTileOrigin;
  int16_t absTileHeight, absTileWidth;
  Point absTileOrigin;
  int16_t outTileHeight, outTileWidth;
  Point outTileOrigin;
  int16_t maskTileHeight, maskTileWidth;
  Point maskTileOrigin;
  void *descriptorParameters, *errorString, *channelPortProcs, *documentInfo, *sSPBasic, *plugInRef;
  int32_t depth;
} FilterRecord;

static void band(FilterRecord *r, int16_t top) {
  Rect none = {0, 0, 0, 0};
  int16_t height = r->filterRect.bottom;
  if (top >= height) {
    r->inRect = none;
    r->outRect = none;
    return;
  }
  Rect next = {top, 0, (int16_t)(top + 5 > height ? height : top + 5), r->filterRect.right};
  r->inRect = next;
  r->outRect = next;
  r->inLoPlane = r->outLoPlane = 0;
  r->inHiPlane = r->outHiPlane = 3;
}

static void invert(FilterRecord *r) {
  unsigned char mask = (unsigned char)r->handleProcs->lock(r->parameters, 0)[0];
  int rows = r->outRect.bottom - r->outRect.top, cols = r->outRect.right - r->outRect.left;
  unsigned char *in = r->inData, *out = r->outData;
  for (int y = 0; y < rows; y++)
    for (int x = 0; x < cols; x++)
      for (int p = 0; p < 4; p++) {
        unsigned char v = in[y * r->inRowBytes + x * 4 + p];
        out[y * r->outRowBytes + x * 4 + p] = p < 3 ? v ^ mask : v;
      }
}

void PluginMain(int16_t selector, FilterRecord *r, intptr_t *data, int16_t *result) {
  (void)data;
  *result = 0;
  switch (selector) {
  case 1: {
    Handle h = r->handleProcs->make(4);
    char *p = r->handleProcs->lock(h, 0);
    p[0] = (char)0xff;
    p[1] = p[2] = p[3] = 0;
    r->handleProcs->unlock(h);
    r->parameters = h;
    break;
  }
  case 2: {
    if (r->imageMode != 3 || r->depth != 8 || r->planes != 4 || r->hostSig != '8BIM' || r->handleProcs->size(r->parameters) != 4) {
      *result = -30101;
      break;
    }
    BufferID id;
    if (r->bufferProcs->allocate(64, &id)) {
      *result = -108;
      break;
    }
    memset(r->bufferProcs->lock(id, 0), 1, 64);
    r->bufferProcs->unlock(id);
    r->bufferProcs->release(id);
    r->bufferSpace = 0;
    break;
  }
  case 3:
#ifdef CRASH
    *(volatile int *)*data = 1;
#endif
    band(r, 0);
    if (r->advanceState()) {
      *result = -30100;
      break;
    }
    invert(r);
    band(r, 5);
    r->progressProc(1, 3);
    break;
  case 4:
    if (r->abortProc()) {
      *result = -128;
      break;
    }
    invert(r);
    band(r, r->outRect.bottom);
    break;
  }
}
"#;

#[derive(Serialize)]
enum Play {
    Dialog,
}

#[derive(Serialize)]
struct Run {
    source: u64,
    target: u64,
    parameters: Option<Vec<u8>>,
    descriptor: Option<Vec<u8>>,
    play: Play,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Loaded {
    name: String,
    category: String,
    entry: String,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Done {
    parameters: Option<Vec<u8>>,
}

fn property(big: bool, key: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let word = |bytes: [u8; 4]| if big { bytes } else { u32::from_be_bytes(bytes).to_le_bytes() };
    let mut padded = data.to_vec();
    padded.resize(data.len().next_multiple_of(4), 0);
    let length = u32::try_from(padded.len()).unwrap().to_be_bytes();
    [word(*b"8BIM").as_slice(), &word(*key), &[0; 4], &word(length), &padded].concat()
}

fn pascal(text: &str) -> Vec<u8> {
    [&[u8::try_from(text.len()).unwrap()], text.as_bytes()].concat()
}

fn pipl(big: bool) -> Vec<u8> {
    let code = if cfg!(target_arch = "aarch64") { b"ma64" } else { b"mi64" };
    let properties = [
        property(big, b"kind", &if big { *b"8BFM" } else { *b"MFB8" }),
        property(big, b"name", &pascal("Craft Invert")),
        property(big, b"catg", &pascal("Craft Fixtures")),
        property(big, code, b"PluginMain\0"),
    ];
    let count = if big { 4u32.to_be_bytes() } else { 4u32.to_le_bytes() };
    [&[0, 0], count.as_slice(), &properties.concat()].concat()
}

fn resource_file(pipl: &[u8]) -> Vec<u8> {
    let data = [&u32::try_from(pipl.len()).unwrap().to_be_bytes(), pipl].concat();
    let map_offset = 256 + data.len();
    let types = [&0u16.to_be_bytes()[..], b"PiPL", &0u16.to_be_bytes(), &10u16.to_be_bytes()].concat();
    let reference = [&16000i16.to_be_bytes()[..], &0xffffu16.to_be_bytes(), &[0, 0, 0, 0], &[0; 4]].concat();
    let map =
        [&[0; 24][..], &28u16.to_be_bytes(), &u16::try_from(28 + types.len() + reference.len()).unwrap().to_be_bytes(), &types, &reference].concat();
    let header = [256u32, u32::try_from(map_offset).unwrap(), u32::try_from(data.len()).unwrap(), u32::try_from(map.len()).unwrap()]
        .map(u32::to_be_bytes)
        .concat();
    let mut file = header;
    file.resize(256, 0);
    [file, data, map].concat()
}

fn bundle(dir: &Path, define: Option<&str>, big: bool) -> PathBuf {
    let bundle = dir.join("Invert.plugin");
    std::fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
    std::fs::create_dir_all(bundle.join("Contents/Resources")).unwrap();
    let source = dir.join("invert.c");
    std::fs::write(&source, FIXTURE).unwrap();
    let target = format!("{}-apple-darwin", std::env::consts::ARCH);
    let compiler = cc::Build::new().cargo_metadata(false).target(&target).host(&target).opt_level(0).get_compiler();
    let mut command = compiler.to_command();
    command.args(define.map(|d| format!("-D{d}"))).arg("-bundle").arg("-o").arg(bundle.join("Contents/MacOS/Invert")).arg(&source);
    assert!(command.status().unwrap().success());
    std::fs::write(bundle.join("Contents/Resources/Invert.rsrc"), resource_file(&pipl(big))).unwrap();
    bundle
}

fn helper() -> (Channel, Child) {
    let (mut channel, child) = Channel::spawn(&mut Command::new(env!("CARGO_BIN_EXE_craft-pshost"))).unwrap();
    channel.hello().unwrap();
    (channel, child)
}

fn bstr(body: Vec<u8>) -> Vec<u8> {
    let len = u16::try_from(body.len()).unwrap();
    [&[0x59][..], &len.to_be_bytes(), &body].concat()
}

fn open(reply: Vec<u8>) -> Vec<u8> {
    match reply[0] {
        n @ 0x40..=0x57 => reply[1..1 + usize::from(n - 0x40)].to_vec(),
        0x58 => reply[2..].to_vec(),
        _ => reply[3..].to_vec(),
    }
}

fn call(channel: &mut Channel, id: u64, method: &str, body: Vec<u8>) -> Result<Result<Vec<u8>, Fault>, Error> {
    channel.send(&Message::Call { id, method: method.into(), args: bstr(body) })?;
    loop {
        match channel.recv()? {
            Message::Reply { id: got, result } if got == id => return Ok(result.map(open)),
            Message::Progress { .. } | Message::Log { .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    }
}

fn load(channel: &mut Channel, bundle: &Path) -> Loaded {
    let path = postcard::to_stdvec(&bundle.to_str().unwrap()).unwrap();
    postcard::from_bytes(&call(channel, 1, "load", path).unwrap().unwrap()).unwrap()
}

fn image() -> (Buffer, Buffer) {
    let layout = Layout::strided(Format::Rgba8, 7, 12, 32).unwrap();
    let mut source = Buffer::create(layout).unwrap();
    for y in 0..12 {
        let row = source.row_mut(y).unwrap();
        for x in 0..7 {
            row[x as usize * 4..][..4].copy_from_slice(&[x as u8 * 30, y as u8 * 20, 200, 100 + y as u8]);
        }
    }
    (source, Buffer::create(layout).unwrap())
}

fn filter(channel: &mut Channel, id: u64, parameters: Option<Vec<u8>>) -> Result<Result<Vec<u8>, Fault>, Error> {
    call(channel, id, "filter", postcard::to_stdvec(&Run { source: 10, target: 11, parameters, descriptor: None, play: Play::Dialog }).unwrap())
}

#[test]
fn a_fixture_8bf_runs_parameters_prepare_start_continue_and_finish_over_leased_tiles() {
    let dir = tempfile::tempdir().unwrap();
    let plugin = bundle(dir.path(), None, true);
    let (mut channel, mut child) = helper();
    assert_eq!(load(&mut channel, &plugin), Loaded { name: "Craft Invert".into(), category: "Craft Fixtures".into(), entry: "PluginMain".into() });
    let (source, target) = image();
    channel.send(&Message::Lease(source.lease(10, Access::Read))).unwrap();
    channel.send(&Message::Lease(target.lease(11, Access::ReadWrite))).unwrap();

    let done: Done = postcard::from_bytes(&filter(&mut channel, 2, None).unwrap().unwrap()).unwrap();
    assert_eq!(done, Done { parameters: Some(vec![0xff, 0, 0, 0]) });
    for y in 0..12 {
        let row = target.row(y).unwrap();
        for x in 0..7 {
            assert_eq!(row[x as usize * 4..][..4], [!(x as u8 * 30), !(y as u8 * 20), 55, 100 + y as u8]);
        }
    }

    let done: Done = postcard::from_bytes(&filter(&mut channel, 3, Some(vec![0x0f, 0, 0, 0])).unwrap().unwrap()).unwrap();
    assert_eq!(done, Done { parameters: Some(vec![0x0f, 0, 0, 0]) });
    assert_eq!(target.row(11).unwrap()[24..28], [180 ^ 0x0f, 220 ^ 0x0f, 200 ^ 0x0f, 111]);

    assert_eq!(
        filter(&mut channel, 4, Some(Vec::new())).unwrap(),
        Err(Fault { code: -30101, message: "Craft Invert returned -30101 from prepare".into() })
    );
    channel.send(&Message::Shutdown).unwrap();
    assert!(child.wait().unwrap().success());
}

#[test]
fn a_crashing_fixture_8bf_takes_down_only_the_helper() {
    let dir = tempfile::tempdir().unwrap();
    let plugin = bundle(dir.path(), Some("CRASH"), false);
    let (mut channel, mut child) = helper();
    assert_eq!(load(&mut channel, &plugin).entry, "PluginMain");
    let (source, target) = image();
    channel.send(&Message::Lease(source.lease(10, Access::Read))).unwrap();
    channel.send(&Message::Lease(target.lease(11, Access::ReadWrite))).unwrap();
    assert!(matches!(filter(&mut channel, 2, None), Err(Error::Closed)));
    let signal = child.wait().unwrap().signal();
    assert!(matches!(signal, Some(libc::SIGSEGV | libc::SIGBUS)), "{signal:?}");
    assert_eq!(target.row(0).unwrap(), [0; 28]);
}

#[test]
fn a_bundle_that_is_not_a_filter_is_refused_before_its_code_loads() {
    let dir = tempfile::tempdir().unwrap();
    let plugin = bundle(dir.path(), None, true);
    let mut wrong = pipl(true);
    let at = wrong.windows(4).position(|w| w == b"8BFM").unwrap();
    wrong[at..at + 4].copy_from_slice(b"8BIF");
    std::fs::write(plugin.join("Contents/Resources/Invert.rsrc"), resource_file(&wrong)).unwrap();
    let (mut channel, mut child) = helper();
    let path = postcard::to_stdvec(&plugin.to_str().unwrap()).unwrap();
    assert_eq!(
        call(&mut channel, 1, "load", path).unwrap(),
        Err(Fault { code: -1, message: "Invert.plugin is a 8BIF plug-in, not a filter (8BFM)".into() })
    );
    channel.send(&Message::Shutdown).unwrap();
    assert!(child.wait().unwrap().success());
}
