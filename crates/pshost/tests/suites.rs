use craft_ext_ipc::{Access, Buffer, Channel, Error, Fault, Format, Layout, Message};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

const FIXTURE: &str = r#"
#include <stdint.h>
#include <string.h>
#include <CoreGraphics/CoreGraphics.h>

typedef unsigned char Boolean;
typedef char **Handle;
typedef void *BufferID;
typedef void *Token;
typedef uint32_t Key;
typedef struct { int32_t v, h; } VPoint;
typedef struct { int32_t top, left, bottom, right; } VRect;
typedef struct { uint16_t red, green, blue; } RGBColor;

typedef struct {
  int16_t version, count;
  void *allocate, *lock, *unlock, *release, *space;
} BufferProcs;

typedef struct {
  int16_t version, count;
  Handle (*make)(int32_t);
  void (*dispose)(Handle);
  int32_t (*size)(Handle);
  void *resize;
  char *(*lock)(Handle, Boolean);
  void (*unlock)(Handle);
  void *recover, *disposeRegular;
} HandleProcs;

typedef struct {
  int16_t version, count;
  Token (*open)(void);
  int16_t (*close)(Token, Handle *);
  int16_t (*integer)(Token, Key, int32_t);
  int16_t (*real)(Token, Key, const double *);
  int16_t (*unitFloat)(Token, Key, Key, const double *);
  int16_t (*boolean)(Token, Key, Boolean);
  int16_t (*text)(Token, Key, Handle);
  void *alias;
  int16_t (*enumerated)(Token, Key, Key, Key);
  void *cls, *reference, *object, *counted, *string, *scopedClass, *scopedObject;
} WriteProcs;

typedef struct {
  int16_t version, count;
  Token (*open)(Handle, Key *);
  int16_t (*close)(Token);
  Boolean (*key)(Token, Key *, Key *, int32_t *);
  void *integer, *real, *unitFloat, *boolean, *text, *alias, *enumerated, *cls, *reference, *object, *counted, *string;
  int16_t (*pinnedInteger)(Token, int32_t, int32_t, int32_t *);
  void *pinnedFloat, *pinnedUnitFloat;
} ReadProcs;

typedef struct {
  int16_t version, playInfo, recordInfo;
  Handle descriptor;
  WriteProcs *writeProcs;
  ReadProcs *readProcs;
} DescriptorParameters;

typedef struct {
  int32_t infoSize;
  int16_t selector, sourceSpace, resultSpace;
  Boolean gamutValid, inGamut;
  void *reservedSource, *reservedResult;
  int16_t components[4];
  void *reserved;
  union { unsigned char *prompt; Point *point; int32_t special; } parameter;
} ColorServicesInfo;

typedef struct {
  int16_t version, count;
  int16_t (*get)(uint32_t, uint32_t, int32_t, intptr_t *, Handle *);
  void *set;
} PropertyProcs;

typedef struct { void *data; int32_t rowBits, colBits, bitOffset, depth; } PixelMemoryDesc;
typedef struct { VRect source, destination; } PSScaling;
typedef struct {
  int16_t version, count;
  int16_t (*read)(void *, const PSScaling *, const VRect *, const PixelMemoryDesc *, VRect *);
  void *write, *readPortForWritePort;
} ChannelPortProcs;
typedef struct ReadChannelDesc {
  int32_t minVersion, maxVersion;
  struct ReadChannelDesc *next;
  void *port;
  VRect bounds;
  int32_t depth;
  VPoint tileSize, tileOrigin;
  Boolean target, shown;
  int16_t channelType;
  void *contextInfo;
  const char *name;
} ReadChannelDesc;
typedef struct {
  int32_t minVersion, maxVersion, imageMode, depth;
  VRect bounds;
  int32_t hRes, vRes;
  unsigned char luts[768];
  ReadChannelDesc *targetCompositeChannels, *targetTransparency;
} ReadImageDocumentDesc;

typedef struct { int32_t version; VRect bounds; int32_t imageMode, rowBytes, colBytes, planeBytes; void *baseAddr; } PSPixelMap;

typedef struct {
  int32_t (*acquire)(const char *, int32_t, const void **);
  int32_t (*release)(const char *, int32_t);
  void *isEqual, *allocate, *free, *reallocate, *undefined;
} SPBasicSuite;
typedef struct {
  Handle (*make)(int32_t);
  void (*dispose)(Handle);
  void (*setLock)(Handle, Boolean, char **, Boolean *);
  int32_t (*size)(Handle);
  void *resize, *recover, *disposeRegular;
} PSHandleSuite2;
typedef struct {
  char *(*make)(uint32_t *, uint32_t);
  void (*dispose)(char **);
  uint32_t (*size)(char *);
  uint32_t (*space)(void);
} PSBufferSuite1;

typedef struct {
  int32_t using32;
  VPoint imageSize32;
  VRect filterRect32, inRect32, outRect32, maskRect32;
  VPoint floatCoord32, wholeSize32;
} BigDocumentStruct;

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
  void *resourceProcs, *processEvent;
  int16_t (*displayPixels)(const PSPixelMap *, const VRect *, int32_t, int32_t, void *);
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
  int16_t (*colorServices)(ColorServicesInfo *);
  int16_t layerPlanes[19];
  int32_t inColumnBytes, inPlaneBytes, outColumnBytes, outPlaneBytes;
  void *imageServicesProcs;
  PropertyProcs *propertyProcs;
  int16_t inTileHeight, inTileWidth;
  Point inTileOrigin;
  int16_t absTileHeight, absTileWidth;
  Point absTileOrigin;
  int16_t outTileHeight, outTileWidth;
  Point outTileOrigin;
  int16_t maskTileHeight, maskTileWidth;
  Point maskTileOrigin;
  DescriptorParameters *descriptorParameters;
  unsigned char *errorString;
  ChannelPortProcs *channelPortProcs;
  ReadImageDocumentDesc *documentInfo;
  SPBasicSuite *sSPBasic;
  void *plugInRef;
  int32_t depth;
  Handle iCCprofileData;
  int32_t iCCprofileSize, canUseICCProfiles, hasImageScrap;
  BigDocumentStruct *bigDocumentData;
} FilterRecord;

static int32_t packed(const unsigned char *p) { return (p[0] << 16) | (p[1] << 8) | p[2]; }

static Handle text(FilterRecord *r, const char *bytes, int32_t len) {
  Handle h = r->handleProcs->make(len);
  memcpy(r->handleProcs->lock(h, 0), bytes, len);
  return h;
}

static void probe(FilterRecord *r, Token w) {
  WriteProcs *put = r->descriptorParameters->writeProcs;
  const PSHandleSuite2 *handles;
  const PSBufferSuite1 *buffers;
  const void *none;
  int32_t found = r->sSPBasic->acquire("Photoshop Handle Suite for Plug-ins", 2, (const void **)&handles);
  found |= r->sSPBasic->acquire("Photoshop Buffer Suite for Plug-ins", 1, (const void **)&buffers);
  int32_t missing = r->sSPBasic->acquire("Photoshop Imaginary Suite", 1, &none);
  Handle h = handles->make(5);
  char *p;
  Boolean old;
  handles->setLock(h, 1, &p, &old);
  memcpy(p, "probe", 5);
  uint32_t want = 128;
  char *b = buffers->make(&want, 16);
  uint32_t size = buffers->size(b);
  buffers->dispose(&b);

  intptr_t channels = 0, mode = 0, nothing = 0;
  Handle green = NULL;
  r->propertyProcs->get('8BIM', 'nuch', 0, &channels, NULL);
  r->propertyProcs->get('8BIM', 'mode', 0, &mode, NULL);
  r->propertyProcs->get('8BIM', 'nmch', 1, NULL, &green);
  int16_t undefined = r->propertyProcs->get('8BIM', 'zzzz', 0, &nothing, NULL);

  ColorServicesInfo hsb = {sizeof hsb, 1, 0, 1};
  hsb.components[0] = 255;
  r->colorServices(&hsb);
  ColorServicesInfo back = {sizeof back, 3, 0, 0};
  back.parameter.special = 1;
  r->colorServices(&back);
  Point at = {1, 2};
  ColorServicesInfo sample = {sizeof sample, 2, 0, 0};
  sample.parameter.point = &at;
  r->colorServices(&sample);
  unsigned char back_rgb[3] = {back.components[0], back.components[1], back.components[2]};
  unsigned char sample_rgb[3] = {sample.components[0], sample.components[1], sample.components[2]};

  unsigned char px[4] = {9, 9, 9, 9};
  PixelMemoryDesc memory = {px, 16, 8, 0, 8};
  PSScaling scaling = {{0, 0, 4, 4}, {0, 0, 2, 2}};
  VRect area = {0, 0, 2, 2}, wrote;
  ReadChannelDesc *channel = r->documentInfo->targetCompositeChannels->next;
  r->channelPortProcs->read(channel->port, &scaling, &area, &memory, &wrote);

  unsigned char canvas[4 * 4 * 4] = {0};
  CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
  CGContextRef context = CGBitmapContextCreate(canvas, 4, 4, 8, 16, space, kCGImageAlphaPremultipliedLast);
  unsigned char source[12] = {10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120};
  PSPixelMap map = {1, {0, 0, 2, 2}, 3, 6, 3, 1, source};
  VRect shown_area = {0, 0, 2, 2};
  int16_t shown = r->displayPixels(&map, &shown_area, 0, 0, context);
  CGContextRelease(context);
  CGColorSpaceRelease(space);

  double angle = 45.5, ratio = 0.25;
  put->integer(w, 'suit', found);
  put->integer(w, 'miss', missing);
  put->integer(w, 'bufs', (int32_t)size);
  put->integer(w, 'want', (int32_t)want);
  put->text(w, 'hndl', h);
  put->integer(w, 'nuch', (int32_t)channels);
  put->integer(w, 'mode', (int32_t)mode);
  put->text(w, 'grn ', green);
  put->integer(w, 'undf', undefined);
  put->integer(w, 'hsbH', hsb.components[0]);
  put->integer(w, 'hsbS', hsb.components[1]);
  put->integer(w, 'hsbB', hsb.components[2]);
  put->integer(w, 'back', packed(back_rgb));
  put->integer(w, 'smpl', packed(sample_rgb));
  put->text(w, 'port', text(r, (const char *)px, 4));
  put->integer(w, 'wrot', wrote.right * 10 + wrote.bottom);
  put->integer(w, 'shwn', shown);
  put->integer(w, 'disp', packed(&canvas[(2 * 4 + 0) * 4]));
  put->integer(w, 'dsp2', packed(&canvas[(3 * 4 + 1) * 4]));
  put->boolean(w, 'Flag', 1);
  put->enumerated(w, 'Mode', 'Md  ', 'Fast');
  put->unitFloat(w, 'Angl', '#Ang', &angle);
  put->real(w, 'Rato', &ratio);
}

static void rects(FilterRecord *r, int32_t bottom, int32_t right) {
  r->inLoPlane = r->outLoPlane = 0;
  r->inHiPlane = r->outHiPlane = 3;
#ifdef NO_BIG
  Rect small = {0, 0, (int16_t)bottom, (int16_t)right};
  r->inRect = r->outRect = small;
#else
  VRect big = {0, 0, bottom, right};
  r->bigDocumentData->inRect32 = r->bigDocumentData->outRect32 = big;
#endif
}

static void apply(FilterRecord *r, int32_t amount, int32_t rows, int32_t cols) {
  unsigned char *in = r->inData, *out = r->outData;
  for (int32_t y = 0; y < rows; y++)
    for (int32_t x = 0; x < cols; x++)
      for (int p = 0; p < 3; p++) {
        int32_t at = y * r->inRowBytes + x * r->inColumnBytes + p * r->inPlaneBytes;
        int32_t to = y * r->outRowBytes + x * r->outColumnBytes + p * r->outPlaneBytes;
        if (r->depth == 8) {
          int32_t v = in[at] + amount;
          out[to] = v > 255 ? 255 : v;
        } else if (r->depth == 16) {
          int32_t v = *(uint16_t *)(in + at) + amount * 128;
          *(uint16_t *)(out + to) = v > 32768 ? 32768 : v;
        } else {
          *(float *)(out + to) = *(float *)(in + at) + (float)amount / 255.0f;
        }
      }
}

static void start(FilterRecord *r, int16_t *result) {
  DescriptorParameters *d = r->descriptorParameters;
  int32_t amount = 7;
  if (d->descriptor) {
    Key wanted[] = {'Amnt', 0};
    Token t = d->readProcs->open(d->descriptor, wanted);
    Key key, type;
    int32_t flags;
    while (d->readProcs->key(t, &key, &type, &flags))
      if (key == 'Amnt') d->readProcs->pinnedInteger(t, 0, 100, &amount);
    int16_t closed = d->readProcs->close(t);
    r->handleProcs->dispose(d->descriptor);
    d->descriptor = NULL;
    if (closed) {
      *result = closed;
      return;
    }
  }
  if (amount == 100) {
    memcpy(r->errorString, "\x0f" "amount too high", 16);
    *result = -30904;
    return;
  }
  Token w = d->writeProcs->open();
  d->writeProcs->integer(w, 'Amnt', amount);
  d->writeProcs->integer(w, 'play', d->playInfo);
  int32_t rows = r->filterRect.bottom, cols = r->filterRect.right;
#ifndef NO_BIG
  rows = r->bigDocumentData->filterRect32.bottom;
  cols = r->bigDocumentData->filterRect32.right;
#endif
  if (cols <= 64) probe(r, w);
  d->writeProcs->close(w, &d->descriptor);
  rects(r, rows, cols);
  if (r->advanceState()) {
    *result = -30100;
    return;
  }
  apply(r, amount, rows, cols);
  rects(r, 0, 0);
}

void PluginMain(int16_t selector, FilterRecord *r, intptr_t *data, int16_t *result) {
  (void)data;
  *result = 0;
  switch (selector) {
  case 1:
    r->parameters = text(r, "prm", 3);
    break;
  case 2:
#ifndef NO_BIG
    r->bigDocumentData->using32 = 1;
#endif
    break;
  case 3:
    start(r, result);
    break;
  }
}
"#;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Reference {
    class: [u8; 4],
    form: [u8; 4],
    name: Vec<u8>,
    index: i32,
    kind: [u8; 4],
    value: [u8; 4],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum Value {
    Integer(i32),
    Float(f64),
    UnitFloat { unit: [u8; 4], value: f64 },
    Boolean(bool),
    Text(Vec<u8>),
    Alias(Vec<u8>),
    Enumerated { kind: [u8; 4], value: [u8; 4] },
    Class([u8; 4]),
    Object { class: [u8; 4], descriptor: Descriptor },
    Count(u32),
    Reference(Reference),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Descriptor(Vec<([u8; 4], Value)>);

impl Descriptor {
    fn get(&self, key: &[u8; 4]) -> Option<&Value> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

#[derive(Clone, Copy, Serialize)]
enum Play {
    Dialog,
    Repeat,
    Silent,
}

#[derive(Serialize)]
struct Run {
    source: u64,
    target: u64,
    parameters: Option<Vec<u8>>,
    descriptor: Option<Descriptor>,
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
    descriptor: Option<Descriptor>,
}

fn property(key: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut padded = data.to_vec();
    padded.resize(data.len().next_multiple_of(4), 0);
    [b"8BIM".as_slice(), key, &[0; 4], &u32::try_from(padded.len()).unwrap().to_be_bytes(), &padded].concat()
}

fn pascal(text: &str) -> Vec<u8> {
    [&[u8::try_from(text.len()).unwrap()], text.as_bytes()].concat()
}

fn pipl(code: &[u8; 4]) -> Vec<u8> {
    let properties = [
        property(b"kind", b"8BFM"),
        property(b"name", &pascal("Craft Probe")),
        property(b"catg", &pascal("Craft Fixtures")),
        property(code, b"PluginMain\0"),
    ];
    [&[0, 0], 4u32.to_be_bytes().as_slice(), &properties.concat()].concat()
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

fn native_code() -> &'static [u8; 4] {
    if cfg!(target_arch = "aarch64") { b"ma64" } else { b"mi64" }
}

fn bundle(dir: &Path, define: Option<&str>, arch: &str, code: &[u8; 4]) -> PathBuf {
    let bundle = dir.join("Probe.plugin");
    std::fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
    std::fs::create_dir_all(bundle.join("Contents/Resources")).unwrap();
    let source = dir.join("probe.c");
    std::fs::write(&source, FIXTURE).unwrap();
    let target = format!("{arch}-apple-darwin");
    let host = format!("{}-apple-darwin", std::env::consts::ARCH);
    let compiler = cc::Build::new().cargo_metadata(false).target(&target).host(&host).opt_level(0).get_compiler();
    let mut command = compiler.to_command();
    command
        .args(define.map(|d| format!("-D{d}")))
        .args([
            "-arch",
            if arch == "aarch64" { "arm64" } else { arch },
            "-Wno-multichar",
            "-Wno-four-char-constants",
            "-Wno-missing-field-initializers",
            "-bundle",
        ])
        .args(["-framework", "CoreGraphics", "-o"])
        .arg(bundle.join("Contents/MacOS/Probe"))
        .arg(&source);
    assert!(command.status().unwrap().success());
    std::fs::write(bundle.join("Contents/Resources/Probe.rsrc"), resource_file(&pipl(code))).unwrap();
    bundle
}

fn native_bundle(dir: &Path, define: Option<&str>) -> PathBuf {
    bundle(dir, define, std::env::consts::ARCH, native_code())
}

fn helper_at(program: &Path) -> (Channel, Child) {
    let (mut channel, child) = Channel::spawn(&mut Command::new(program)).unwrap();
    channel.hello().unwrap();
    (channel, child)
}

fn helper() -> (Channel, Child) {
    helper_at(Path::new(env!("CARGO_BIN_EXE_craft-pshost")))
}

fn bstr(body: Vec<u8>) -> Vec<u8> {
    let len = u32::try_from(body.len()).unwrap();
    [&[0x5a][..], &len.to_be_bytes(), &body].concat()
}

fn open(reply: Vec<u8>) -> Vec<u8> {
    match reply[0] {
        n @ 0x40..=0x57 => reply[1..1 + usize::from(n - 0x40)].to_vec(),
        0x58 => reply[2..].to_vec(),
        0x59 => reply[3..].to_vec(),
        _ => reply[5..].to_vec(),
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

fn load(channel: &mut Channel, bundle: &Path) -> Result<Loaded, Fault> {
    let path = postcard::to_stdvec(&bundle.to_str().unwrap()).unwrap();
    call(channel, 1, "load", path).unwrap().map(|reply| postcard::from_bytes(&reply).unwrap())
}

fn lease(channel: &mut Channel, layout: Layout, fill: impl Fn(u32, u32) -> Vec<u8>) -> (Buffer, Buffer) {
    let mut source = Buffer::create(layout).unwrap();
    for y in 0..layout.height {
        let row = source.row_mut(y).unwrap();
        for x in 0..layout.width {
            let pixel = fill(x, y);
            row[x as usize * pixel.len()..][..pixel.len()].copy_from_slice(&pixel);
        }
    }
    let target = Buffer::create(layout).unwrap();
    channel.send(&Message::Lease(source.lease(10, Access::Read))).unwrap();
    channel.send(&Message::Lease(target.lease(11, Access::ReadWrite))).unwrap();
    (source, target)
}

fn filter(channel: &mut Channel, id: u64, parameters: Option<Vec<u8>>, descriptor: Option<Descriptor>, play: Play) -> Result<Done, Fault> {
    let run = Run { source: 10, target: 11, parameters, descriptor, play };
    call(channel, id, "filter", postcard::to_stdvec(&run).unwrap()).unwrap().map(|reply| postcard::from_bytes(&reply).unwrap())
}

fn amount(value: i32) -> Descriptor {
    Descriptor(vec![(*b"Amnt", Value::Integer(value))])
}

fn shut(mut channel: Channel, mut child: Child) {
    channel.send(&Message::Shutdown).unwrap();
    assert!(child.wait().unwrap().success());
}

fn gradient(x: u32, y: u32) -> Vec<u8> {
    vec![x as u8 * 40, y as u8 * 50, 100, 200]
}

#[test]
fn suites_answer_a_fixture_filter_and_its_descriptor_replays_as_repeat_and_silent_runs() {
    let dir = tempfile::tempdir().unwrap();
    let plugin = native_bundle(dir.path(), None);
    let (mut channel, child) = helper();
    assert_eq!(load(&mut channel, &plugin).unwrap().name, "Craft Probe");
    let (_source, target) = lease(&mut channel, Layout::packed(Format::Rgba8, 6, 5).unwrap(), gradient);

    let done = filter(&mut channel, 2, None, None, Play::Dialog).unwrap();
    let int = |v: i32| Value::Integer(v);
    let expected = Descriptor(vec![
        (*b"Amnt", int(7)),
        (*b"play", int(1)),
        (*b"suit", int(0)),
        (*b"miss", int(i32::from_be_bytes(*b"S!Fd"))),
        (*b"bufs", int(128)),
        (*b"want", int(128)),
        (*b"hndl", Value::Text(b"probe".to_vec())),
        (*b"nuch", int(3)),
        (*b"mode", int(3)),
        (*b"grn ", Value::Text(b"Green".to_vec())),
        (*b"undf", int(-30901)),
        (*b"hsbH", int(0)),
        (*b"hsbS", int(255)),
        (*b"hsbB", int(255)),
        (*b"back", int(0xff_ffff)),
        (*b"smpl", int(80 << 16 | 50 << 8 | 100)),
        (*b"port", Value::Text(vec![0, 0, 100, 100])),
        (*b"wrot", int(22)),
        (*b"shwn", int(0)),
        (*b"disp", int(10 << 16 | 20 << 8 | 30)),
        (*b"dsp2", int(100 << 16 | 110 << 8 | 120)),
        (*b"Flag", Value::Boolean(true)),
        (*b"Mode", Value::Enumerated { kind: *b"Md  ", value: *b"Fast" }),
        (*b"Angl", Value::UnitFloat { unit: *b"#Ang", value: 45.5 }),
        (*b"Rato", Value::Float(0.25)),
    ]);
    assert_eq!(done, Done { parameters: Some(b"prm".to_vec()), descriptor: Some(expected) });
    assert_eq!(target.row(4).unwrap()[20..24], [207, 207, 107, 200]);

    let repeat = filter(&mut channel, 3, done.parameters.clone(), Some(amount(20)), Play::Repeat).unwrap();
    assert_eq!(repeat.descriptor.as_ref().unwrap().0[..2], [(*b"Amnt", int(20)), (*b"play", int(0))]);
    assert_eq!(target.row(1).unwrap()[8..12], [100, 70, 120, 200]);

    assert_eq!(
        filter(&mut channel, 4, done.parameters.clone(), Some(amount(150)), Play::Silent),
        Err(Fault { code: -30904, message: "Craft Probe reported from start: amount too high".into() })
    );
    assert_eq!(
        filter(&mut channel, 5, done.parameters, Some(Descriptor(vec![(*b"Rato", Value::Float(0.5))])), Play::Silent),
        Err(Fault { code: -1715, message: "Craft Probe returned -1715 from start".into() })
    );
    shut(channel, child);
}

#[test]
fn sixteen_and_thirty_two_bit_leases_tile_through_photoshop_depths() {
    let dir = tempfile::tempdir().unwrap();
    let plugin = native_bundle(dir.path(), None);
    let (mut channel, child) = helper();
    load(&mut channel, &plugin).unwrap();

    let words = |values: [u16; 4]| values.iter().flat_map(|v| v.to_ne_bytes()).collect::<Vec<u8>>();
    let (_source, target) = lease(&mut channel, Layout::packed(Format::Rgba16, 3, 2).unwrap(), |_, _| words([0, 32768, 65535, 65535]));
    let done = filter(&mut channel, 2, None, None, Play::Silent).unwrap();
    assert_eq!(done.descriptor.unwrap().get(b"mode"), Some(&Value::Integer(11)));
    assert_eq!(target.row(1).unwrap()[16..24], words([1792, 34559, 65535, 65535]));

    let (_source, target) = lease(&mut channel, Layout::packed(Format::Rgba16F, 3, 2).unwrap(), |_, _| words([0x3800, 0x3c00, 0, 0x3c00]));
    let done = filter(&mut channel, 3, None, None, Play::Silent).unwrap();
    assert_eq!(done.descriptor.unwrap().get(b"mode"), Some(&Value::Integer(16)));
    assert_eq!(target.row(0).unwrap()[..8], words([0x3838, 0x3c1c, 0x2707, 0x3c00]));

    let floats = |values: [f32; 4]| values.iter().flat_map(|v| v.to_ne_bytes()).collect::<Vec<u8>>();
    let (_source, target) = lease(&mut channel, Layout::packed(Format::Rgba32F, 3, 2).unwrap(), |_, _| floats([0.25, 1.5, -0.5, 1.0]));
    filter(&mut channel, 4, None, None, Play::Silent).unwrap();
    let step = 7.0f32 / 255.0;
    assert_eq!(target.row(1).unwrap()[32..48], floats([0.25 + step, 1.5 + step, -0.5 + step, 1.0]));
    shut(channel, child);
}

#[test]
fn images_wider_than_32767_pixels_need_32_bit_coordinates() {
    let dir = tempfile::tempdir().unwrap();
    let layout = Layout::packed(Format::Rgba8, 40_000, 2).unwrap();

    let plugin = native_bundle(&dir.path().join("big"), None);
    let (mut channel, child) = helper();
    load(&mut channel, &plugin).unwrap();
    let (_source, target) = lease(&mut channel, layout, |_, _| vec![1, 2, 3, 4]);
    filter(&mut channel, 2, None, None, Play::Silent).unwrap();
    assert_eq!(target.row(1).unwrap()[39_999 * 4..], [8, 9, 10, 4]);
    shut(channel, child);

    let plugin = native_bundle(&dir.path().join("small"), Some("NO_BIG"));
    let (mut channel, child) = helper();
    load(&mut channel, &plugin).unwrap();
    let (_source, target) = lease(&mut channel, layout, |_, _| vec![1, 2, 3, 4]);
    assert_eq!(
        filter(&mut channel, 2, None, None, Play::Silent).map(|_| ()),
        Err(Fault {
            code: -30100,
            message: "Craft Probe: the image is larger than 32767 pixels and the filter does not use 32-bit coordinates".into()
        })
    );
    assert_eq!(target.row(0).unwrap()[..4], [0, 0, 0, 0]);
    shut(channel, child);
}

#[cfg(target_arch = "aarch64")]
#[test]
fn an_intel_only_filter_is_sent_to_the_x86_64_helper() {
    let dir = tempfile::tempdir().unwrap();
    let plugin = bundle(dir.path(), None, "x86_64", b"mi64");
    let (mut channel, child) = helper();
    assert_eq!(
        load(&mut channel, &plugin),
        Err(Fault { code: -2, message: "Probe.plugin has only mi64 code; run it in the x86_64 (Rosetta) craft-pshost helper".into() })
    );
    shut(channel, child);
}

#[test]
#[ignore = "needs an x86_64 craft-pshost build in CRAFT_PSHOST_X86_64 and Rosetta"]
fn the_x86_64_helper_runs_an_intel_only_filter_under_rosetta() {
    let program = PathBuf::from(std::env::var_os("CRAFT_PSHOST_X86_64").expect("CRAFT_PSHOST_X86_64 names the x86_64 helper"));
    let dir = tempfile::tempdir().unwrap();
    let plugin = bundle(dir.path(), None, "x86_64", b"mi64");
    let (mut channel, child) = helper_at(&program);
    assert_eq!(load(&mut channel, &plugin).unwrap().entry, "PluginMain");
    let (_source, target) = lease(&mut channel, Layout::packed(Format::Rgba8, 6, 5).unwrap(), gradient);
    let done = filter(&mut channel, 2, None, None, Play::Silent).unwrap();
    assert_eq!(done.descriptor.unwrap().get(b"nuch"), Some(&Value::Integer(3)));
    assert_eq!(target.row(4).unwrap()[20..24], [207, 207, 107, 200]);
    shut(channel, child);
}

#[test]
#[ignore = "runs the real .8bf filters in CRAFT_TEST_8BF with their dialogs; needs a person at the Mac"]
fn third_party_filters_run_with_their_dialogs() {
    let folder = PathBuf::from(std::env::var_os("CRAFT_TEST_8BF").expect("CRAFT_TEST_8BF names a folder of .8bf bundles"));
    let intel = std::env::var_os("CRAFT_PSHOST_X86_64").map(PathBuf::from);
    let mut bundles: Vec<PathBuf> = std::fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "plugin" || e == "8bf"))
        .collect();
    bundles.sort();
    let mut ran = 0;
    for plugin in bundles {
        let (mut channel, mut child) = helper();
        let loaded = match load(&mut channel, &plugin) {
            Err(Fault { code: -2, .. }) if intel.is_some() => {
                shut(channel, child);
                (channel, child) = helper_at(intel.as_deref().unwrap());
                load(&mut channel, &plugin)
            }
            other => other,
        };
        let Ok(loaded) = loaded else {
            eprintln!("{}: {loaded:?}", plugin.display());
            shut(channel, child);
            continue;
        };
        let (_source, _target) = lease(&mut channel, Layout::packed(Format::Rgba8, 256, 256).unwrap(), |x, y| vec![x as u8, y as u8, 128, 255]);
        let outcome = filter(&mut channel, 2, None, None, Play::Dialog);
        eprintln!("{} ({}): {:?}", loaded.name, loaded.category, outcome.as_ref().map(|d| &d.descriptor));
        assert!(matches!(&outcome, Ok(_) | Err(Fault { code: -128, .. })), "{}: {outcome:?}", loaded.name);
        if let Ok(done) = outcome {
            let replay = filter(&mut channel, 3, done.parameters, done.descriptor, Play::Repeat);
            assert!(replay.is_ok(), "{} repeat: {replay:?}", loaded.name);
        }
        ran += 1;
        shut(channel, child);
    }
    assert!(ran > 0, "no filter in {} ran", folder.display());
}
