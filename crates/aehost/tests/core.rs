use craft_ext_ipc::{Access, Buffer, Channel, Error, Fault, Format, Layout, Message};
use serde::{Deserialize, Serialize};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::OnceLock;

const EFFECT: &str = r#"
#include <stdint.h>
#include <string.h>

typedef struct { int32_t left, top, right, bottom; } LRect;
typedef struct { int32_t num; uint32_t den; } Ratio;
typedef struct { double rate; int16_t channels, format, size; int32_t samples; void *data; } Sound;
typedef struct { void *r0, *r1; int32_t flags; void *data; int32_t rowbytes, width, height; LRect extent; void *platform; int32_t l1; void *l4; Ratio par; void *l2; int32_t ox, oy, l3, dephault; } Layer;
typedef struct { int32_t value; char str[32], desc[32]; int32_t vmin, vmax, smin, smax, dephault; } Slider;
typedef struct { int32_t value; int16_t count, dephault; const char *names; } Popup;
typedef struct { int32_t id, ui_flags; int16_t ui_w, ui_h; int32_t type; char name[32]; int32_t flags, unused; union { Layer ld; Slider sd; Popup pd; } u; } Param;
typedef struct {
    int32_t (*checkout_param)(void *, int32_t, int32_t, int32_t, uint32_t, Param *);
    int32_t (*checkin_param)(void *, Param *);
    int32_t (*add_param)(void *, int32_t, Param *);
    void *abort, *progress, *register_ui, *audio[3], *reserved[13];
    void *utils, *effect_ref;
    int32_t quality; int16_t major, minor;
    int32_t serial, appl, num_params, reserved2, cpu, fpu, current_time, time_step, total_time, local_time_step;
    uint32_t time_scale;
    int32_t field, shutter_angle, width, height; LRect extent; int32_t ox, oy; Ratio dx, dy, par; int32_t in_flags;
    void *global_data, *sequence_data, *frame_data;
    int32_t start, dur, total; Sound snd; void *pica; int32_t pox, poy, shutter_phase;
} In;
typedef struct { uint32_t my_version; char name[32]; void *global_data; int32_t num_params; void *sequence_data; int32_t flat; void *frame_data; int32_t width, height, oh, ov; uint32_t out_flags; char msg[256]; int32_t start, dur; Sound snd; uint32_t out_flags2; } Out;
typedef struct { LRect rect; int32_t field, mask; unsigned char preserve; char unused[3]; int32_t reserved[4]; } Request;
typedef struct { LRect result, max; Ratio par; int32_t solid; unsigned char rb[3]; int32_t rw, rh, reserved[6]; } Checkout;
typedef struct { Request req; int16_t bitdepth; const void *gpu; int32_t what_gpu; uint32_t device; } PreIn;
typedef struct { LRect result, max; unsigned char solid, reserved; int16_t flags; void *data; void (*forget)(void *); } PreOut;
typedef struct { int32_t (*checkout_layer)(void *, int32_t, int32_t, const Request *, int32_t, int32_t, uint32_t, Checkout *); void *mix; } PreCb;
typedef struct { PreIn *input; PreOut *output; PreCb *cb; } PreExtra;
typedef struct { Request req; int16_t bitdepth; void *data; const void *gpu; int32_t what_gpu; uint32_t device; } SmartIn;
typedef struct { int32_t (*pixels)(void *, int32_t, Layer **); int32_t (*checkin)(void *, int32_t); int32_t (*output)(void *, Layer **); } SmartCb;
typedef struct { SmartIn *input; SmartCb *cb; } SmartExtra;

static int sequence_marker, pre_render_marker;

static void forget(void *data) { (void)data; }

static int32_t invert(const Layer *src, Layer *dst, int bits, int32_t mode) {
    for (int32_t y = 0; y < dst->height; y++) {
        const char *s = (const char *)src->data + y * src->rowbytes;
        char *d = (char *)dst->data + y * dst->rowbytes;
        for (int32_t i = 0; i < dst->width * 4; i++) {
            int keep = mode == 2 || i % 4 == 0;
            if (bits == 8) ((uint8_t *)d)[i] = keep ? ((const uint8_t *)s)[i] : 255 - ((const uint8_t *)s)[i];
            if (bits == 16) ((uint16_t *)d)[i] = keep ? ((const uint16_t *)s)[i] : 32768 - ((const uint16_t *)s)[i];
            if (bits == 32) ((float *)d)[i] = keep ? ((const float *)s)[i] : 1.0f - ((const float *)s)[i];
        }
    }
    return 0;
}

int32_t EffectMain(int32_t cmd, In *in, Out *out, Param **params, Layer *output, void *extra) {
    if (cmd == 1) {
        out->my_version = 0x10000;
        out->out_flags = 1u << 25;
        out->out_flags2 = SMART ? (1u << 10) | (1u << 12) : 0;
    } else if (cmd == 4) {
        Param def;
        memset(&def, 0, sizeof def);
        def.id = 1; def.type = 1; strcpy(def.name, "Amount");
        def.u.sd.vmax = 100; def.u.sd.smax = 100; def.u.sd.dephault = 50; def.u.sd.value = 50;
        int32_t err = in->add_param(in->effect_ref, -1, &def);
        if (err) return err;
        memset(&def, 0, sizeof def);
        def.id = 2; def.type = 7; strcpy(def.name, "Mode");
        def.u.pd.count = 2; def.u.pd.dephault = 1; def.u.pd.value = 1; def.u.pd.names = "Invert|Keep";
        err = in->add_param(in->effect_ref, -1, &def);
        out->num_params = 3;
        return err;
    } else if (cmd == 5) {
        out->sequence_data = &sequence_marker;
    } else if (cmd == 11) {
        if (CRASH) *(volatile int *)0 = 1;
        if (in->sequence_data != &sequence_marker) return 513;
        if (params[1]->u.sd.value != 75) return 516;
        return invert(&params[0]->u.ld, output, output->flags & 1 ? 16 : 8, params[2]->u.pd.value);
    } else if (cmd == 23) {
        PreExtra *e = extra;
        Checkout r;
        int32_t err = e->cb->checkout_layer(in->effect_ref, 0, 7, &e->input->req, in->current_time, in->time_step, in->time_scale, &r);
        if (err) return err;
        e->output->result = r.result;
        e->output->max = r.max;
        e->output->data = &pre_render_marker;
        e->output->forget = forget;
    } else if (cmd == 24) {
        SmartExtra *e = extra;
        Layer *src = 0, *dst = 0;
        Param mode;
        if (e->input->data != &pre_render_marker || in->sequence_data != &sequence_marker) return 516;
        int32_t err = e->cb->pixels(in->effect_ref, 7, &src);
        if (!err) err = e->cb->output(in->effect_ref, &dst);
        if (!err) err = in->checkout_param(in->effect_ref, 2, in->current_time, in->time_step, in->time_scale, &mode);
        if (err) return err;
        err = invert(src, dst, e->input->bitdepth, mode.u.pd.value);
        in->checkin_param(in->effect_ref, &mode);
        e->cb->checkin(in->effect_ref, 7);
        return err;
    }
    return 0;
}
"#;

#[derive(Serialize)]
struct Load<'a> {
    bundle: &'a Path,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Info {
    name: String,
    match_name: String,
    category: String,
    version: u32,
    out_flags: u32,
    out_flags2: u32,
    params: Vec<Param>,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Param {
    name: String,
    id: i32,
    kind: Kind,
}

#[derive(Debug, PartialEq, Deserialize)]
enum Kind {
    Layer,
    Slider { min: i32, max: i32, default: i32 },
    FixedSlider { min: f64, max: f64, default: f64, precision: i16 },
    Angle { default: f64 },
    Checkbox { label: String, default: bool },
    Color { default: [u8; 4] },
    Point { default: [f64; 2] },
    Popup { choices: Vec<String>, default: i32 },
}

#[derive(Serialize)]
enum Value {
    Int(i32),
}

#[derive(Serialize)]
struct Render {
    input: u64,
    output: u64,
    frame: (i32, i32, u32),
    values: Vec<(u16, Value)>,
}

struct Fixtures {
    _dir: tempfile::TempDir,
    classic: PathBuf,
    smart: PathBuf,
    crash: PathBuf,
}

fn fixtures() -> &'static Fixtures {
    static FIXTURES: OnceLock<Fixtures> = OnceLock::new();
    FIXTURES.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("effect.c");
        std::fs::write(&source, EFFECT).unwrap();
        let build = |name: &str, smart: u8, crash: u8| bundle(dir.path(), &source, name, smart, crash);
        Fixtures { classic: build("Classic", 0, 0), smart: build("Smart", 1, 0), crash: build("Crash", 0, 1), _dir: dir }
    })
}

fn bundle(dir: &Path, source: &Path, name: &str, smart: u8, crash: u8) -> PathBuf {
    let bundle = dir.join(format!("{name}.plugin"));
    let macos = bundle.join("Contents/MacOS");
    let resources = bundle.join("Contents/Resources");
    std::fs::create_dir_all(&macos).unwrap();
    std::fs::create_dir_all(&resources).unwrap();
    let triple = format!("{}-apple-darwin", std::env::consts::ARCH);
    let compiler = cc::Build::new().target(&triple).host(&triple).opt_level(0).cargo_metadata(false).try_get_compiler().unwrap();
    let status = compiler
        .to_command()
        .args(["-shared", "-fPIC", &format!("-DSMART={smart}"), &format!("-DCRASH={crash}"), "-o"])
        .arg(macos.join(name))
        .arg(source)
        .status()
        .unwrap();
    assert!(status.success());
    std::fs::write(resources.join(format!("{name}.rsrc")), fork(&pipl(name))).unwrap();
    bundle
}

fn pipl(name: &str) -> Vec<u8> {
    let entry = if cfg!(target_arch = "aarch64") { b"ma64" } else { b"mi64" };
    let pstring = |text: &str| [&[text.len() as u8], text.as_bytes()].concat();
    let props: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"kind", b"eFKT".to_vec()),
        (b"name", pstring(&format!("{name} Invert"))),
        (b"catg", pstring("Craft Tests")),
        (b"eMNA", pstring(&format!("CRAFT {name}"))),
        (b"eVER", 0x10000u32.to_be_bytes().to_vec()),
        (entry, b"EffectMain\0".to_vec()),
    ];
    let mut out = [1u16.to_be_bytes().as_slice(), &0u32.to_be_bytes(), &(props.len() as u32).to_be_bytes()].concat();
    for (key, mut data) in props {
        out.extend([b"8BIM".as_slice(), key, &0u32.to_be_bytes(), &(data.len() as u32).to_be_bytes()].concat());
        data.resize(data.len().next_multiple_of(4), 0);
        out.extend(data);
    }
    out
}

fn fork(pipl: &[u8]) -> Vec<u8> {
    let data = [(pipl.len() as u32).to_be_bytes().as_slice(), pipl].concat();
    let map_at = 256 + data.len() as u32;
    let mut map = vec![0u8; 24];
    map.extend(28u16.to_be_bytes());
    map.extend(50u16.to_be_bytes());
    map.extend(0u16.to_be_bytes());
    map.extend(b"PiPL");
    map.extend(0u16.to_be_bytes());
    map.extend(10u16.to_be_bytes());
    map.extend(16000u16.to_be_bytes());
    map.extend(0xffffu16.to_be_bytes());
    map.extend([0, 0, 0, 0, 0, 0, 0, 0]);
    let header = [256u32, map_at, data.len() as u32, map.len() as u32].map(u32::to_be_bytes).concat();
    let mut out = header;
    out.resize(256, 0);
    out.extend(data);
    out.extend(map);
    out
}

struct Host {
    channel: Channel,
    child: Child,
    next: u64,
    buffers: Vec<Buffer>,
}

impl Host {
    fn spawn() -> Host {
        let (mut channel, child) = Channel::spawn(&mut Command::new(env!("CARGO_BIN_EXE_craft-aehost"))).unwrap();
        channel.hello().unwrap();
        Host { channel, child, next: 0, buffers: Vec::new() }
    }

    fn call(&mut self, method: &str, args: &impl Serialize) -> Result<Result<Vec<u8>, Fault>, Error> {
        self.next += 1;
        let id = self.next;
        self.channel.send(&Message::Call { id, method: method.to_owned(), args: cbor(&postcard::to_stdvec(args).unwrap()) })?;
        loop {
            match self.channel.recv()? {
                Message::Reply { id: got, result } if got == id => return Ok(result),
                Message::Log { .. } | Message::Progress { .. } => {}
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    fn load(&mut self, bundle: &Path) -> Result<Info, Fault> {
        self.call("load", &Load { bundle }).unwrap().map(|bytes| postcard::from_bytes(uncbor(&bytes)).unwrap())
    }

    fn render(&mut self, format: Format, pixels: &[u8], mode: i32) -> Result<Vec<u8>, Fault> {
        self.try_render(format, pixels, vec![(1, Value::Int(75)), (2, Value::Int(mode))]).unwrap()
    }

    fn try_render(&mut self, format: Format, pixels: &[u8], values: Vec<(u16, Value)>) -> Result<Result<Vec<u8>, Fault>, Error> {
        let layout = Layout::packed(format, 2, 1).unwrap();
        let mut input = Buffer::create(layout).unwrap();
        input.pixels_mut().unwrap().copy_from_slice(pixels);
        let output = Buffer::create(layout).unwrap();
        let base = self.buffers.len() as u64;
        self.channel.send(&Message::Lease(input.lease(base, Access::Read)))?;
        self.channel.send(&Message::Lease(output.lease(base + 1, Access::ReadWrite)))?;
        let result = self.call("render", &Render { input: base, output: base + 1, frame: (0, 1, 30), values })?;
        let out = output.pixels().to_vec();
        self.buffers.extend([input, output]);
        Ok(result.map(|_| out))
    }

    fn shutdown(mut self) {
        self.channel.send(&Message::Shutdown).unwrap();
        assert!(self.child.wait().unwrap().success());
    }
}

fn cbor(body: &[u8]) -> Vec<u8> {
    let len = u16::try_from(body.len()).unwrap();
    [&[0x59][..], &len.to_be_bytes(), body].concat()
}

fn uncbor(bytes: &[u8]) -> &[u8] {
    match bytes[0] {
        head @ 0x40..0x58 => &bytes[1..][..usize::from(head - 0x40)],
        0x58 => &bytes[2..][..usize::from(bytes[1])],
        0x59 => &bytes[3..][..usize::from(u16::from_be_bytes([bytes[1], bytes[2]]))],
        head => panic!("unexpected CBOR head {head:#x}"),
    }
}

fn bytes16(values: [u16; 8]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

fn bytes32(values: [f32; 8]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

#[test]
fn load_reads_the_pipl_and_maps_parameters_to_the_portable_schema() {
    let mut host = Host::spawn();
    let info = host.load(&fixtures().smart).unwrap();
    assert_eq!(
        info,
        Info {
            name: "Smart Invert".to_owned(),
            match_name: "CRAFT Smart".to_owned(),
            category: "Craft Tests".to_owned(),
            version: 0x10000,
            out_flags: 1 << 25,
            out_flags2: (1 << 10) | (1 << 12),
            params: vec![
                Param { name: String::new(), id: 0, kind: Kind::Layer },
                Param { name: "Amount".to_owned(), id: 1, kind: Kind::Slider { min: 0, max: 100, default: 50 } },
                Param { name: "Mode".to_owned(), id: 2, kind: Kind::Popup { choices: vec!["Invert".to_owned(), "Keep".to_owned()], default: 1 } },
            ],
        }
    );
    host.shutdown();
}

#[test]
fn smart_render_drives_8_16_and_32_bpc_worlds_over_leases() {
    let mut host = Host::spawn();
    host.load(&fixtures().smart).unwrap();
    assert_eq!(host.render(Format::Rgba8, &[10, 20, 30, 255, 0, 128, 255, 64], 1), Ok(vec![245, 235, 225, 255, 255, 127, 0, 64]));
    assert_eq!(host.render(Format::Rgba8, &[10, 20, 30, 255, 0, 128, 255, 64], 2), Ok(vec![10, 20, 30, 255, 0, 128, 255, 64]));
    assert_eq!(
        host.render(Format::Rgba16, &bytes16([0, 65535, 0, 65535, 32768, 32768, 32768, 32768]), 1),
        Ok(bytes16([65535, 0, 65535, 65535, 32768, 32768, 32768, 32768]))
    );
    assert_eq!(
        host.render(Format::Rgba32F, &bytes32([0.25, 0.5, 1.0, 1.0, 0.0, 0.75, 0.125, 0.5]), 1),
        Ok(bytes32([0.75, 0.5, 0.0, 1.0, 1.0, 0.25, 0.875, 0.5]))
    );
    host.shutdown();
}

#[test]
fn classic_render_runs_frame_setup_render_and_setdown_and_refuses_float() {
    let mut host = Host::spawn();
    host.load(&fixtures().classic).unwrap();
    assert_eq!(
        host.try_render(Format::Rgba8, &[0; 8], vec![]).unwrap(),
        Err(Fault { code: 516, message: "PF_Cmd_RENDER returned PF_Err 516".to_owned() })
    );
    assert_eq!(host.render(Format::Rgba8, &[10, 20, 30, 255, 0, 128, 255, 64], 1), Ok(vec![245, 235, 225, 255, 255, 127, 0, 64]));
    assert_eq!(
        host.render(Format::Rgba16, &bytes16([0, 65535, 0, 65535, 32768, 32768, 32768, 32768]), 1),
        Ok(bytes16([65535, 0, 65535, 65535, 32768, 32768, 32768, 32768]))
    );
    assert_eq!(host.render(Format::Rgba32F, &bytes32([0.0; 8]), 1), Err(Fault { code: -6, message: "the effect does not render 32 bpc".to_owned() }));
    assert_eq!(
        host.try_render(Format::Rgba8, &[0; 8], vec![(1, Value::Int(200))]).unwrap(),
        Err(Fault { code: -1, message: "parameter 1 does not take Int(200)".to_owned() })
    );
    host.shutdown();
}

#[test]
fn a_crashing_effect_takes_down_only_its_helper() {
    let mut host = Host::spawn();
    host.load(&fixtures().crash).unwrap();
    assert!(matches!(host.try_render(Format::Rgba8, &[0; 8], vec![]), Err(Error::Closed)));
    let status = host.child.wait().unwrap();
    assert!(matches!(status.signal(), Some(libc::SIGSEGV | libc::SIGBUS)), "{status:?}");
    let mut fresh = Host::spawn();
    fresh.load(&fixtures().classic).unwrap();
    assert_eq!(fresh.render(Format::Rgba8, &[10, 20, 30, 255, 0, 128, 255, 64], 1), Ok(vec![245, 235, 225, 255, 255, 127, 0, 64]));
    fresh.shutdown();
}
