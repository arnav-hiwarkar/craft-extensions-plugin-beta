use craft_ext_ipc::{Access, Buffer, Channel, Fault, Format, Layout, Message};
use serde::{Deserialize, Serialize};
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
typedef struct { int32_t id, ui_flags; int16_t ui_w, ui_h; int32_t type; char name[32]; int32_t flags, unused; union { Layer ld; Slider sd; } u; } Param;
typedef struct { uint8_t a, r, g, b; } Px8;
typedef struct { uint16_t a, r, g, b; } Px16;
typedef struct { float a, r, g, b; } PxF;
typedef struct In In;
typedef int32_t (*Generic)(void *, int32_t, int32_t, int32_t);
typedef struct {
    void *begin_sampling, *subpixel_sample, *area_sample, *batch, *end_sampling, *composite_rect, *blend, *convolve, *copy;
    int32_t (*fill)(void *, const Px8 *, const LRect *, Layer *);
    void *gaussian;
    int32_t (*iterate)(In *, int32_t, int32_t, Layer *, const LRect *, void *, int32_t (*)(void *, int32_t, int32_t, Px8 *, Px8 *), Layer *);
    void *premultiply, *premultiply_color;
    int32_t (*new_world)(void *, int32_t, int32_t, int32_t, Layer *);
    int32_t (*dispose_world)(void *, Layer *);
    void *iterate_origin, *iterate_lut, *transfer_rect, *transform_world;
    void **(*new_handle)(uint64_t);
    void *(*lock_handle)(void **);
    void (*unlock_handle)(void **);
    void (*dispose_handle)(void **);
    void *get_callback_addr, *app;
    struct { double (*f[15])(double); int (*sprintf)(char *, const char *, ...); char *(*strcpy)(char *, const char *); double (*asin)(double), (*acos)(double); int32_t unused[1]; } ansi;
    struct { void *hls, *rgb, *yiq, *rgb2; int32_t (*luminance)(void *, Px8 *, int32_t *); void *hue, *light, *sat; } color;
    void *get_platform_data;
    uint64_t (*handle_size)(void **);
    void *iterate_origin_non_clip_src;
    int32_t (*iterate_generic)(int32_t, void *, Generic);
    int32_t (*resize_handle)(uint64_t, void ***);
    void *subpixel_sample16, *area_sample16;
    int32_t (*fill16)(void *, const Px16 *, const LRect *, Layer *);
    void *premultiply_color16;
    int32_t (*iterate16)(In *, int32_t, int32_t, Layer *, const LRect *, void *, int32_t (*)(void *, int32_t, int32_t, Px16 *, Px16 *), Layer *);
    void *iterate_origin16, *iterate_origin_non_clip_src16, *get_pixel_data8, *get_pixel_data16;
    int32_t reserved[1];
} Utils;
typedef struct { int32_t (*acquire)(const char *, int32_t, const void **); int32_t (*release)(const char *, int32_t); } Basic;
struct In {
    int32_t (*checkout_param)(void *, int32_t, int32_t, int32_t, uint32_t, Param *);
    int32_t (*checkin_param)(void *, Param *);
    int32_t (*add_param)(void *, int32_t, Param *);
    void *abort, *progress;
    int32_t (*register_ui)(void *, void *);
    void *audio[3], *reserved[13];
    Utils *utils;
    void *effect_ref;
    int32_t quality; int16_t major, minor;
    int32_t serial, appl, num_params, reserved2, cpu, fpu, current_time, time_step, total_time, local_time_step;
    uint32_t time_scale;
    int32_t field, shutter_angle, width, height; LRect extent; int32_t ox, oy; Ratio dx, dy, par; int32_t in_flags;
    void *global_data, *sequence_data, *frame_data;
    int32_t start, dur, total; Sound snd; Basic *pica; int32_t pox, poy, shutter_phase;
};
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
typedef struct { int32_t reserved, events, cw, ch, ca, lw, lh, la, pw, ph, pa; } CustomUI;
typedef struct { uint32_t magic; int32_t w_type; void *flt; intptr_t state[4]; void *drawref; void *pane; void *job; } Context;
typedef struct { int32_t h, v; } Pt;
typedef struct { uint32_t when; Pt pt; int32_t clicks, mods; intptr_t refcon[4]; unsigned char send_drag, last_time; } Click;
typedef struct { Context **ctx; int32_t type; union { Click click; char pad[64]; } u; struct { int32_t index, area; LRect frame, title; int32_t hoff; } win; void *cbs[9]; int32_t in_flags, out_flags; } EventExtra;
typedef struct { int32_t (*new_world)(void *, int32_t, int32_t, uint8_t, int32_t, Layer *); int32_t (*dispose)(void *, Layer *); int32_t (*format)(const Layer *, int32_t *); } WorldSuite;
typedef struct { int32_t (*iterate)(In *, int32_t, int32_t, Layer *, const LRect *, void *, void *, Layer *); } IterSuite;
typedef struct { void *iterate, *origin, *lut, *open; int32_t (*generic)(int32_t, void *, Generic); } Iter8Suite;
typedef struct { int32_t (*fill)(void *, const Px8 *, const LRect *, Layer *); int32_t (*fill16)(void *, const Px16 *, const LRect *, Layer *); int32_t (*fill_float)(void *, const PxF *, const LRect *, Layer *); } FillSuite;
typedef struct { void **(*new_handle)(uint64_t); void *(*lock)(void **); void (*unlock)(void **); void (*dispose)(void **); uint64_t (*size)(void **); int32_t (*resize)(uint64_t, void ***); } HandleSuite;
typedef struct { int32_t (*make)(int32_t, const char *, uint32_t, int32_t, void ***); int32_t (*release)(void **); int32_t (*lock)(void **, void **); int32_t (*unlock)(void **); int32_t (*size)(void **, uint32_t *); } MemorySuite;
typedef struct { void *f[33]; } Table;
typedef struct { float r, g, b, a; } DColor;
typedef struct { float l, t, w, h; } DRect;
typedef struct { int32_t (*drawing_reference)(Context **, void **); } CustomUISuite;
typedef struct { int32_t (*supplier)(void *, void **); int32_t (*surface)(void *, void **); } DrawSuite;
typedef struct { void *new_pen; int32_t (*new_brush)(void *, const DColor *, void **); int32_t (*supports_text)(void *, unsigned char *); void *f[3]; int32_t (*new_path)(void *, void **); void *g[4]; int32_t (*retain)(void *); int32_t (*release)(void *); } SupplierSuite;
typedef struct { int32_t (*push)(void *); int32_t (*pop)(void *); int32_t (*paint_rect)(void *, const DColor *, const DRect *); int32_t (*fill_path)(void *, void *, void *, int32_t); void *f[5]; int32_t (*draw_string)(void *, void *, void *, const uint16_t *, const void *, int32_t, int32_t, float); } SurfaceSuite;
typedef struct { void *move_to, *line_to, *bezier; int32_t (*add_rect)(void *, const DRect *); } PathSuite;

#define NOT_FOUND 0x53214664
#define CHECK(cond) do { if (!(cond)) return 516; } while (0)
#define TRY(expr) do { int32_t e_ = (expr); if (e_) return e_; } while (0)

static int pre_render_marker;
static int32_t generic_slots[64];
static int32_t generic_total;

static void forget(void *data) { (void)data; }

static const void *suite(In *in, const char *name, int32_t version) {
    const void *s = 0;
    return in->pica->acquire(name, version, &s) ? 0 : s;
}

static int32_t inv8(void *r, int32_t x, int32_t y, Px8 *i, Px8 *o) { (void)r; (void)x; (void)y; o->a = i->a; o->r = 255 - i->r; o->g = 255 - i->g; o->b = 255 - i->b; return 0; }
static int32_t inv16(void *r, int32_t x, int32_t y, Px16 *i, Px16 *o) { (void)r; (void)x; (void)y; o->a = i->a; o->r = 32768 - i->r; o->g = 32768 - i->g; o->b = 32768 - i->b; return 0; }
static int32_t invf(void *r, int32_t x, int32_t y, PxF *i, PxF *o) { (void)r; (void)x; (void)y; o->a = i->a; o->r = 1.0f - i->r; o->g = 1.0f - i->g; o->b = 1.0f - i->b; return 0; }

static int32_t mark(void *refcon, int32_t thread, int32_t i, int32_t n) {
    int32_t *slots = refcon;
    if (thread < 0 || i < 0 || i >= n || n > 64) return 516;
    __sync_fetch_and_add(&slots[i], 1);
    generic_total = n;
    return 0;
}

static int32_t every_slot_once(int32_t n) {
    for (int32_t i = 0; i < 64; i++) if (generic_slots[i] != (i < n ? 1 : 0)) return 516;
    memset(generic_slots, 0, sizeof generic_slots);
    return 0;
}

static int32_t memory(void **(*make)(uint64_t), void *(*lock)(void **), uint64_t (*size)(void **), int32_t (*resize)(uint64_t, void ***), void (*dispose)(void **)) {
    void **h = make(16);
    CHECK(h && size(h) == 16);
    memcpy(lock(h), "craft", 6);
    TRY(resize(32, &h));
    char *p = lock(h);
    CHECK(size(h) == 32 && !strcmp(p, "craft") && p[31] == 0);
    dispose(h);
    CHECK(size(h) == 0);
    return 0;
}

static void first_pixel(Layer *from, Layer *to, int bytes) {
    memcpy(to->data, from->data, bytes);
}

static int32_t smart(In *in, SmartExtra *e) {
    int bits = e->input->bitdepth;
    Layer *src = 0, *dst = 0, temp;
    const WorldSuite *world = suite(in, "PF World Suite", 2);
    const FillSuite *fill = suite(in, "PF Fill Matte Suite", 2);
    const Iter8Suite *iter8 = suite(in, "PF Iterate8 Suite", 2);
    const IterSuite *iter = suite(in, bits == 8 ? "PF Iterate8 Suite" : bits == 16 ? "PF iterate16 Suite" : "PF iterateFloat Suite", 2);
    const HandleSuite *handles = suite(in, "PF Handle Suite", 1);
    const MemorySuite *mem = suite(in, "AEGP Memory Suite", 1);
    const Table *ansi = suite(in, "PF ANSI Suite", 1);
    const Table *color = suite(in, "PF Color Suite", 1);
    const Table *utility = suite(in, "AEGP Utility Suite", 13);
    const Table *settings = suite(in, "PF Color Settings Suite", 7);
    CHECK(world && fill && iter8 && iter && handles && mem && ansi && color && utility && settings);
    TRY(e->cb->pixels(in->effect_ref, 7, &src));
    TRY(e->cb->output(in->effect_ref, &dst));
    int32_t format = 0, expected = bits == 8 ? 0x62677261 : bits == 16 ? 0x36316561 : 0x32336561;
    TRY(world->format(dst, &format));
    CHECK(format == expected);
    TRY(world->new_world(in->effect_ref, dst->width, dst->height, 1, expected, &temp));
    Px8 c8 = {255, 1, 2, 3};
    Px16 c16 = {32768, 100, 200, 300};
    PxF cf = {1.0f, 0.25f, 0.5f, 0.75f};
    TRY(bits == 8 ? fill->fill(in->effect_ref, &c8, 0, &temp) : bits == 16 ? fill->fill16(in->effect_ref, &c16, 0, &temp) : fill->fill_float(in->effect_ref, &cf, 0, &temp));
    void *pix = bits == 8 ? (void *)inv8 : bits == 16 ? (void *)inv16 : (void *)invf;
    TRY(iter->iterate(in, 0, dst->height, src, 0, 0, pix, dst));
    first_pixel(&temp, dst, bits / 2);
    TRY(world->dispose(in->effect_ref, &temp));
    CHECK(world->dispose(in->effect_ref, &temp) != 0);
    TRY(iter8->generic(5, generic_slots, mark));
    TRY(every_slot_once(5));
    TRY(iter8->generic(-1, generic_slots, mark));
    TRY(every_slot_once(generic_total));
    TRY(memory(handles->new_handle, handles->lock, handles->size, handles->resize, handles->dispose));
    void **m = 0, *p = 0;
    uint32_t msize = 0;
    TRY(mem->make(0, "test", 24, 0, &m));
    TRY(mem->lock(m, &p));
    TRY(mem->size(m, &msize));
    CHECK(p && msize == 24);
    TRY(mem->unlock(m));
    TRY(mem->release(m));
    CHECK(mem->release(m) != 0);
    CHECK(((double (*)(double))ansi->f[13])(16.0) == 4.0);
    Px8 white = {255, 255, 255, 255};
    int32_t lum = 0;
    TRY(((int32_t (*)(void *, Px8 *, int32_t *))color->f[4])(in->effect_ref, &white, &lum));
    CHECK(lum == 25500);
    unsigned char flag = 9;
    TRY(((int32_t (*)(unsigned char *))utility->f[24])(&flag));
    CHECK(flag == 1);
    TRY(((int32_t (*)(const char *))utility->f[25])("craft utility 13"));
    const Table *utility11 = suite(in, "AEGP Utility Suite", 11);
    const Table *utility7 = suite(in, "AEGP Utility Suite", 7);
    CHECK(utility11 && utility7);
    flag = 9;
    TRY(((int32_t (*)(unsigned char *))utility11->f[23])(&flag));
    CHECK(flag == 1);
    TRY(((int32_t (*)(const char *))utility11->f[24])("craft utility 11"));
    TRY(((int32_t (*)(unsigned char *))utility11->f[26])(&flag));
    CHECK(flag == 0);
    TRY(((int32_t (*)(unsigned char *))utility11->f[28])(&flag));
    CHECK(flag == 1);
    flag = 9;
    TRY(((int32_t (*)(unsigned char *))utility7->f[22])(&flag));
    CHECK(flag == 1);
    TRY(((int32_t (*)(const char *))utility7->f[23])("craft utility 7"));
    CHECK(suite(in, "AEGP Utility Suite", 12) == 0);
    TRY(((int32_t (*)(int32_t, unsigned char *))settings->f[11])(0, &flag));
    CHECK(flag == 0);
    e->cb->checkin(in->effect_ref, 7);
    return 0;
}

static int32_t classic(In *in, Layer *src, Layer *dst) {
    Utils *u = in->utils;
    int deep = dst->flags & 1;
    Layer temp;
    TRY(u->new_world(in->effect_ref, dst->width, dst->height, deep ? 2 : 0, &temp));
    Px8 c8 = {255, 1, 2, 3};
    Px16 c16 = {32768, 100, 200, 300};
    TRY(deep ? u->fill16(in->effect_ref, &c16, 0, &temp) : u->fill(in->effect_ref, &c8, 0, &temp));
    TRY(deep ? u->iterate16(in, 0, dst->height, src, 0, 0, inv16, dst) : u->iterate(in, 0, dst->height, src, 0, 0, inv8, dst));
    first_pixel(&temp, dst, deep ? 8 : 4);
    TRY(u->dispose_world(in->effect_ref, &temp));
    TRY(u->iterate_generic(3, generic_slots, mark));
    TRY(every_slot_once(3));
    TRY(memory(u->new_handle, u->lock_handle, u->handle_size, u->resize_handle, u->dispose_handle));
    CHECK(u->ansi.f[13](16.0) == 4.0);
    Px8 white = {255, 255, 255, 255};
    int32_t lum = 0;
    TRY(u->color.luminance(in->effect_ref, &white, &lum));
    CHECK(lum == 25500);
    return 0;
}

static int32_t draw(In *in, EventExtra *e) {
    const CustomUISuite *ui = suite(in, "PF Effect Custom UI Suite", 1);
    const DrawSuite *db = suite(in, "DRAWBOT Draw Suite", 1);
    const SupplierSuite *sp = suite(in, "DRAWBOT Supplier Suite", 1);
    const SurfaceSuite *sf = suite(in, "DRAWBOT Surface Suite", 2);
    const PathSuite *ps = suite(in, "DRAWBOT Path Suite", 1);
    CHECK(ui && db && sp && sf && ps);
    void *ref = 0, *supplier = 0, *surface = 0, *brush = 0, *path = 0;
    TRY(ui->drawing_reference(e->ctx, &ref));
    TRY(db->supplier(ref, &supplier));
    TRY(db->surface(ref, &surface));
    unsigned char text = 9;
    TRY(sp->supports_text(supplier, &text));
    CHECK(text == 0);
    DColor green = {0, 1, 0, 1}, red = {1, 0, 0, 0.5f};
    DRect left = {0, 0, 2, 2}, right = {2, 0, 2, 2};
    TRY(sf->paint_rect(surface, &green, &left));
    TRY(sp->new_brush(supplier, &red, &brush));
    TRY(sp->new_path(supplier, &path));
    TRY(ps->add_rect(path, &right));
    TRY(sf->fill_path(surface, brush, path, 1));
    CHECK(sf->draw_string(surface, brush, 0, 0, 0, 0, 0, 0) == 0x21494d50);
    TRY(sp->release(brush));
    TRY(sp->release(path));
    CHECK(sp->release(path) != 0);
    CHECK(sf->fill_path(supplier, brush, path, 1) != 0);
    e->out_flags = 1;
    return 0;
}

static int32_t event(In *in, Param **params, EventExtra *e) {
    CHECK(e->win.index == 1 && (*e->ctx)->magic == 99251998 && e->win.frame.right == 40 && e->win.frame.bottom == 4);
    if (e->type == 4) return draw(in, e);
    void *ref = 0;
    const CustomUISuite *ui = suite(in, "PF Effect Custom UI Suite", 1);
    CHECK(ui && ui->drawing_reference(e->ctx, &ref) != 0);
    if (e->type == 3) CHECK(e->u.click.refcon[0] == 7 && e->u.click.send_drag);
    params[1]->u.sd.value = e->u.click.pt.h * 10;
    params[1]->id = 1;
    e->u.click.send_drag = e->u.click.last_time ? 0 : 1;
    e->u.click.refcon[0] = 7;
    e->out_flags = 1;
    return 0;
}

int32_t EffectMain(int32_t cmd, In *in, Out *out, Param **params, Layer *output, void *extra) {
    if (cmd == 1) {
        out->my_version = 0x10000;
        out->out_flags = (1u << 25) | (1u << 15);
        out->out_flags2 = CLASSIC ? 0 : (1u << 10) | (1u << 12);
    } else if (cmd == 4) {
        const void *s = (const void *)1;
        CHECK(in->pica->acquire("PF Bogus Suite", 1, &s) == NOT_FOUND && s == 0);
        CHECK(in->pica->acquire("PF World Suite", 1, &s) == NOT_FOUND);
        Param def;
        memset(&def, 0, sizeof def);
        def.id = 1; def.type = 1; strcpy(def.name, "Gain");
        def.ui_flags = 2; def.ui_w = 40; def.ui_h = 4;
        def.u.sd.vmax = 100; def.u.sd.smax = 100; def.u.sd.dephault = 50; def.u.sd.value = 50;
        TRY(in->add_param(in->effect_ref, -1, &def));
        CustomUI ui;
        memset(&ui, 0, sizeof ui);
        ui.events = 4;
        TRY(in->register_ui(in->effect_ref, &ui));
        out->num_params = 2;
    } else if (cmd == 11) {
        return classic(in, &params[0]->u.ld, output);
    } else if (cmd == 15) {
        return event(in, params, extra);
    } else if (cmd == 23) {
        PreExtra *e = extra;
        Checkout r;
        TRY(e->cb->checkout_layer(in->effect_ref, 0, 7, &e->input->req, in->current_time, in->time_step, in->time_scale, &r));
        e->output->result = r.result;
        e->output->max = r.max;
        e->output->data = &pre_render_marker;
        e->output->forget = forget;
    } else if (cmd == 24) {
        return smart(in, extra);
    }
    return 0;
}
"#;

#[derive(Serialize)]
struct Load<'a> {
    bundle: &'a Path,
}

#[derive(Debug, Deserialize)]
struct Info {
    name: String,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, PartialEq, Deserialize)]
struct Control {
    param: u16,
    width: i16,
    height: i16,
}

#[derive(Serialize)]
enum Event {
    Draw { surface: u64 },
    Down { x: i32, y: i32, clicks: i32, modifiers: i32 },
    Drag { x: i32, y: i32, modifiers: i32 },
    Up { x: i32, y: i32, modifiers: i32 },
}

#[derive(Serialize)]
struct UiRequest {
    param: u16,
    event: Event,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Reply {
    handled: bool,
    redraw: bool,
    drag: bool,
    values: Vec<(u16, Value)>,
}

struct Fixtures {
    _dir: tempfile::TempDir,
    smart: PathBuf,
    classic: PathBuf,
}

fn fixtures() -> &'static Fixtures {
    static FIXTURES: OnceLock<Fixtures> = OnceLock::new();
    FIXTURES.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("effect.c");
        std::fs::write(&source, EFFECT).unwrap();
        Fixtures { smart: bundle(dir.path(), &source, "Suites", 0), classic: bundle(dir.path(), &source, "Utils", 1), _dir: dir }
    })
}

fn bundle(dir: &Path, source: &Path, name: &str, classic: u8) -> PathBuf {
    let bundle = dir.join(format!("{name}.plugin"));
    let macos = bundle.join("Contents/MacOS");
    let resources = bundle.join("Contents/Resources");
    std::fs::create_dir_all(&macos).unwrap();
    std::fs::create_dir_all(&resources).unwrap();
    let triple = format!("{}-apple-darwin", std::env::consts::ARCH);
    let compiler = cc::Build::new().target(&triple).host(&triple).opt_level(0).cargo_metadata(false).try_get_compiler().unwrap();
    let status = compiler
        .to_command()
        .args(["-shared", "-fPIC", "-Wall", "-Werror", &format!("-DCLASSIC={classic}"), "-o"])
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
        (b"name", pstring(name)),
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

    fn call<T: for<'de> Deserialize<'de>>(&mut self, method: &str, args: &impl Serialize) -> Result<T, Fault> {
        self.next += 1;
        let id = self.next;
        self.channel.send(&Message::Call { id, method: method.to_owned(), args: cbor(&postcard::to_stdvec(args).unwrap()) }).unwrap();
        loop {
            match self.channel.recv().unwrap() {
                Message::Reply { id: got, result } if got == id => return result.map(|bytes| postcard::from_bytes(uncbor(&bytes)).unwrap()),
                Message::Log { .. } | Message::Progress { .. } => {}
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    fn load(&mut self, bundle: &Path) -> Result<Info, Fault> {
        self.call("load", &Load { bundle })
    }

    fn lease(&mut self, format: Format, width: u32, height: u32, pixels: &[u8], access: Access) -> u64 {
        let mut buffer = Buffer::create(Layout::packed(format, width, height).unwrap()).unwrap();
        buffer.pixels_mut().unwrap().copy_from_slice(pixels);
        let id = self.buffers.len() as u64;
        self.channel.send(&Message::Lease(buffer.lease(id, access))).unwrap();
        self.buffers.push(buffer);
        id
    }

    fn render(&mut self, format: Format, width: u32, height: u32, pixels: &[u8]) -> Result<Vec<u8>, Fault> {
        let input = self.lease(format, width, height, pixels, Access::Read);
        let output = self.lease(format, width, height, &vec![0; pixels.len()], Access::ReadWrite);
        self.call::<()>("render", &Render { input, output, frame: (0, 1, 30), values: vec![] })?;
        Ok(self.buffers[output as usize].pixels().to_vec())
    }

    fn ui(&mut self, param: u16, event: Event) -> Result<Reply, Fault> {
        self.call("ui.event", &UiRequest { param, event })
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
        0x5a => &bytes[5..][..u32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]) as usize],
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
fn smart_render_uses_world_fill_iterate_handle_memory_and_aegp_suites_at_8_16_and_32_bpc() {
    let mut host = Host::spawn();
    host.load(&fixtures().smart).unwrap();
    assert_eq!(host.render(Format::Rgba8, 2, 1, &[10, 20, 30, 255, 0, 128, 255, 64]), Ok(vec![1, 2, 3, 255, 255, 127, 0, 64]));
    assert_eq!(
        host.render(Format::Rgba16, 2, 1, &bytes16([0, 0, 0, 0, 0, 65535, 0, 65535])),
        Ok(bytes16([200, 400, 600, 65535, 65535, 0, 65535, 65535]))
    );
    assert_eq!(
        host.render(Format::Rgba32F, 2, 1, &bytes32([0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 1.0, 1.0])),
        Ok(bytes32([0.25, 0.5, 0.75, 1.0, 0.75, 0.5, 0.0, 1.0]))
    );
    host.shutdown();
}

#[test]
fn classic_render_uses_the_utility_callbacks_at_8_and_16_bpc() {
    let mut host = Host::spawn();
    host.load(&fixtures().classic).unwrap();
    assert_eq!(host.render(Format::Rgba8, 2, 1, &[10, 20, 30, 255, 0, 128, 255, 64]), Ok(vec![1, 2, 3, 255, 255, 127, 0, 64]));
    assert_eq!(
        host.render(Format::Rgba16, 2, 1, &bytes16([0, 0, 0, 0, 0, 65535, 0, 65535])),
        Ok(bytes16([200, 400, 600, 65535, 65535, 0, 65535, 65535]))
    );
    host.shutdown();
}

#[test]
fn iterate_runs_every_row_once_across_threads_on_a_tall_world() {
    let mut host = Host::spawn();
    host.load(&fixtures().smart).unwrap();
    let rows = 257u32;
    let input: Vec<u8> = (0..rows).flat_map(|y| [y as u8, 0, 0, 255, 0, y as u8, 0, 255]).collect();
    let expected: Vec<u8> = (0..rows)
        .flat_map(|y| if y == 0 { [1, 2, 3, 255, 255, 255, 255, 255] } else { [255 - y as u8, 255, 255, 255, 255, 255 - y as u8, 255, 255] })
        .collect();
    assert_eq!(host.render(Format::Rgba8, 2, rows, &input), Ok(expected));
    host.shutdown();
}

#[test]
fn custom_ui_draws_into_the_leased_surface_and_forwards_mouse_events() {
    let mut host = Host::spawn();
    host.load(&fixtures().smart).unwrap();
    assert_eq!(host.call::<Vec<Control>>("ui.controls", &()), Ok(vec![Control { param: 1, width: 40, height: 4 }]));
    let blue = [0, 0, 255, 255].repeat(8);
    let surface = host.lease(Format::Rgba8, 4, 2, &blue, Access::ReadWrite);
    assert_eq!(host.ui(1, Event::Draw { surface }), Ok(Reply { handled: true, redraw: false, drag: false, values: vec![] }));
    let row = [[0, 255, 0, 255], [0, 255, 0, 255], [128, 0, 128, 255], [128, 0, 128, 255]].concat();
    assert_eq!(host.buffers[surface as usize].pixels(), [row.clone(), row].concat());
    assert_eq!(
        host.ui(1, Event::Down { x: 2, y: 1, clicks: 1, modifiers: 0 }),
        Ok(Reply { handled: true, redraw: true, drag: true, values: vec![(1, Value::Int(20))] })
    );
    assert_eq!(
        host.ui(1, Event::Drag { x: 3, y: 1, modifiers: 0 }),
        Ok(Reply { handled: true, redraw: true, drag: true, values: vec![(1, Value::Int(30))] })
    );
    assert_eq!(
        host.ui(1, Event::Up { x: 4, y: 1, modifiers: 0 }),
        Ok(Reply { handled: true, redraw: true, drag: false, values: vec![(1, Value::Int(40))] })
    );
    assert_eq!(
        host.ui(1, Event::Drag { x: 5, y: 1, modifiers: 0 }),
        Err(Fault { code: -1, message: "parameter 1 did not ask for drag events".to_owned() })
    );
    assert_eq!(host.ui(0, Event::Draw { surface }), Err(Fault { code: -6, message: "parameter 0 has no custom effect control".to_owned() }));
    host.shutdown();
}

#[test]
#[ignore = "needs free third-party AE effects in CRAFT_TEST_AE_PLUGINS"]
fn free_third_party_effects_render() {
    let dir = PathBuf::from(std::env::var_os("CRAFT_TEST_AE_PLUGINS").expect("set CRAFT_TEST_AE_PLUGINS to a folder of .plugin bundles"));
    let mut bundles: Vec<PathBuf> =
        std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "plugin")).collect();
    bundles.sort();
    assert!(!bundles.is_empty(), "{} holds no .plugin bundles", dir.display());
    let (width, height) = (64u32, 48u32);
    let input: Vec<u8> = (0..width * height).flat_map(|i| [(i % 256) as u8, (i / 256) as u8, 128, 255]).collect();
    for bundle in bundles {
        let mut host = Host::spawn();
        let info = host.load(&bundle).unwrap_or_else(|f| panic!("{}: {f:?}", bundle.display()));
        let output = host.render(Format::Rgba8, width, height, &input).unwrap_or_else(|f| panic!("{}: {f:?}", info.name));
        assert_eq!(output.len(), input.len(), "{}", info.name);
        eprintln!("rendered {} from {}", info.name, bundle.display());
        host.shutdown();
    }
}
