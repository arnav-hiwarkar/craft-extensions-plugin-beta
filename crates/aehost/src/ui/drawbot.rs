#![allow(unsafe_code)]

use super::canvas::{Canvas, Clip, Matrix, Path, Point};
use std::cell::RefCell;
use std::ffi::c_void;

pub const ERR_NONE: i32 = 0;
pub const BAD_PARAMETER: i32 = i32::from_be_bytes(*b"Parm");
pub const UNIMPLEMENTED: i32 = i32::from_be_bytes(*b"!IMP");
pub const MAX_OBJECTS: usize = 1 << 16;
pub const MAX_PATH_POINTS: usize = 1 << 16;
pub const MAX_IMAGE_SIDE: i32 = 4096;
pub const DEFAULT_FONT_SIZE: f32 = 11.0;
pub const FILL_EVEN_ODD: i32 = 0;

const LAYOUT_ARGB_STRAIGHT: i32 = 4;
const LAYOUT_ARGB_PREMUL: i32 = 5;
const LAYOUT_BGRA_STRAIGHT: i32 = 6;
const LAYOUT_BGRA_PREMUL: i32 = 7;

pub type Ref = *mut c_void;

static DRAW_TOKEN: u8 = 0;
static SUPPLIER_TOKEN: u8 = 0;
static SURFACE_TOKEN: u8 = 0;

fn token(of: &'static u8) -> Ref {
    (of as *const u8).cast_mut().cast()
}

pub fn draw_ref() -> Ref {
    token(&DRAW_TOKEN)
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Color {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub alpha: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RectF32 {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Rect32 {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PointF32 {
    pub x: f32,
    pub y: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MatrixF32 {
    pub mat: [[f32; 3]; 3],
}

enum Kind {
    Pen { color: [f32; 4], size: f32, dashes: Vec<f32> },
    Brush { color: [f32; 4] },
    Font,
    Path(Path),
    Image { width: usize, height: usize, pixels: Vec<[f32; 4]>, scale: f32 },
}

struct Object {
    refs: u32,
    kind: Kind,
}

struct Board {
    canvas: Canvas,
    objects: Vec<Option<Object>>,
    interpolation: i32,
    antialias: i32,
}

thread_local! {
    static BOARD: RefCell<Option<Board>> = const { RefCell::new(None) };
}

pub fn drawing<R>(canvas: Canvas, run: impl FnOnce() -> R) -> (R, Option<Canvas>) {
    BOARD.with(|b| b.replace(Some(Board { canvas, objects: Vec::new(), interpolation: 0, antialias: 0 })));
    let result = run();
    (result, BOARD.with(|b| b.take()).map(|board| board.canvas))
}

fn with(target: Ref, expected: &'static u8, f: impl FnOnce(&mut Board) -> i32) -> i32 {
    if target != token(expected) {
        return BAD_PARAMETER;
    }
    BOARD.with(|b| match b.try_borrow_mut() {
        Ok(mut guard) => guard.as_mut().map_or(BAD_PARAMETER, f),
        Err(_) => BAD_PARAMETER,
    })
}

fn supplier(target: Ref, f: impl FnOnce(&mut Board) -> i32) -> i32 {
    with(target, &SUPPLIER_TOKEN, f)
}

fn surface(target: Ref, f: impl FnOnce(&mut Board) -> i32) -> i32 {
    with(target, &SURFACE_TOKEN, f)
}

fn object(target: Ref, f: impl FnOnce(&mut Board, usize) -> i32) -> i32 {
    let index = (target as usize).wrapping_sub(1);
    BOARD.with(|b| match b.try_borrow_mut() {
        Ok(mut guard) => match guard.as_mut() {
            Some(board) if board.objects.get(index).is_some_and(Option::is_some) => f(board, index),
            _ => BAD_PARAMETER,
        },
        Err(_) => BAD_PARAMETER,
    })
}

fn kind_mut(board: &mut Board, index: usize) -> Option<&mut Kind> {
    board.objects.get_mut(index).and_then(Option::as_mut).map(|o| &mut o.kind)
}

fn kind(objects: &[Option<Object>], target: Ref) -> Option<&Kind> {
    objects.get((target as usize).wrapping_sub(1)).and_then(Option::as_ref).map(|o| &o.kind)
}

unsafe fn put<T>(out: *mut T, value: T) -> i32 {
    match unsafe { out.as_mut() } {
        Some(out) => {
            *out = value;
            ERR_NONE
        }
        None => BAD_PARAMETER,
    }
}

fn create(board: &mut Board, kind: Kind, out: *mut Ref) -> i32 {
    if out.is_null() {
        return BAD_PARAMETER;
    }
    let slot = board.objects.iter().position(Option::is_none);
    let index = match slot {
        Some(index) => index,
        None if board.objects.len() < MAX_OBJECTS => {
            board.objects.push(None);
            board.objects.len() - 1
        }
        None => return BAD_PARAMETER,
    };
    board.objects[index] = Some(Object { refs: 1, kind });
    unsafe { put(out, std::ptr::without_provenance_mut(index + 1)) }
}

fn rgba(color: *const Color) -> Option<[f32; 4]> {
    unsafe { color.as_ref() }.map(|c| [c.red, c.green, c.blue, c.alpha].map(|v| v.clamp(0.0, 1.0)))
}

unsafe extern "C" fn get_supplier(draw: Ref, out: *mut Ref) -> i32 {
    with(draw, &DRAW_TOKEN, |_| unsafe { put(out, token(&SUPPLIER_TOKEN)) })
}

unsafe extern "C" fn get_surface(draw: Ref, out: *mut Ref) -> i32 {
    with(draw, &DRAW_TOKEN, |_| unsafe { put(out, token(&SURFACE_TOKEN)) })
}

#[repr(C)]
pub struct DrawSuite {
    pub get_supplier: unsafe extern "C" fn(Ref, *mut Ref) -> i32,
    pub get_surface: unsafe extern "C" fn(Ref, *mut Ref) -> i32,
}

pub static DRAW: DrawSuite = DrawSuite { get_supplier, get_surface };

unsafe extern "C" fn new_pen(target: Ref, color: *const Color, size: f32, out: *mut Ref) -> i32 {
    supplier(target, |board| match rgba(color) {
        Some(color) if size.is_finite() => create(board, Kind::Pen { color, size, dashes: Vec::new() }, out),
        _ => BAD_PARAMETER,
    })
}

unsafe extern "C" fn new_brush(target: Ref, color: *const Color, out: *mut Ref) -> i32 {
    supplier(target, |board| match rgba(color) {
        Some(color) => create(board, Kind::Brush { color }, out),
        None => BAD_PARAMETER,
    })
}

unsafe extern "C" fn supports_text(target: Ref, out: *mut u8) -> i32 {
    supplier(target, |_| unsafe { put(out, 0) })
}

unsafe extern "C" fn get_default_font_size(target: Ref, out: *mut f32) -> i32 {
    supplier(target, |_| unsafe { put(out, DEFAULT_FONT_SIZE) })
}

unsafe extern "C" fn new_default_font(target: Ref, _size: f32, out: *mut Ref) -> i32 {
    supplier(target, |board| create(board, Kind::Font, out))
}

unsafe extern "C" fn new_image_from_buffer(
    target: Ref,
    width: i32,
    height: i32,
    row_bytes: i32,
    layout: i32,
    data: *const c_void,
    out: *mut Ref,
) -> i32 {
    supplier(target, |board| {
        let sized = (1..=MAX_IMAGE_SIDE).contains(&width) && (1..=MAX_IMAGE_SIDE).contains(&height) && row_bytes >= width * 4;
        let order = match layout {
            LAYOUT_ARGB_STRAIGHT | LAYOUT_ARGB_PREMUL => [1, 2, 3, 0],
            LAYOUT_BGRA_STRAIGHT | LAYOUT_BGRA_PREMUL => [2, 1, 0, 3],
            _ => return BAD_PARAMETER,
        };
        if !sized || data.is_null() {
            return BAD_PARAMETER;
        }
        let premultiplied = matches!(layout, LAYOUT_ARGB_PREMUL | LAYOUT_BGRA_PREMUL);
        let (w, h) = (width as usize, height as usize);
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            let row = unsafe { std::slice::from_raw_parts(data.cast::<u8>().add(y * row_bytes as usize), w * 4) };
            pixels.extend(row.chunks_exact(4).map(|p| {
                let [r, g, b, a] = order.map(|i| f32::from(p[i]) / 255.0);
                if premultiplied { [r, g, b, a] } else { [r * a, g * a, b * a, a] }
            }));
        }
        create(board, Kind::Image { width: w, height: h, pixels, scale: 1.0 }, out)
    })
}

unsafe extern "C" fn new_path(target: Ref, out: *mut Ref) -> i32 {
    supplier(target, |board| create(board, Kind::Path(Path::default()), out))
}

unsafe extern "C" fn answer_yes(target: Ref, out: *mut u8) -> i32 {
    supplier(target, |_| unsafe { put(out, 1) })
}

unsafe extern "C" fn answer_no(target: Ref, out: *mut u8) -> i32 {
    supplier(target, |_| unsafe { put(out, 0) })
}

unsafe extern "C" fn retain_object(target: Ref) -> i32 {
    object(target, |board, index| {
        if let Some(Some(o)) = board.objects.get_mut(index) {
            o.refs = o.refs.saturating_add(1);
        }
        ERR_NONE
    })
}

unsafe extern "C" fn release_object(target: Ref) -> i32 {
    object(target, |board, index| {
        if let Some(slot) = board.objects.get_mut(index) {
            let gone = slot.as_mut().is_some_and(|o| {
                o.refs -= 1;
                o.refs == 0
            });
            if gone {
                *slot = None;
            }
        }
        ERR_NONE
    })
}

#[repr(C)]
pub struct SupplierSuite {
    pub new_pen: unsafe extern "C" fn(Ref, *const Color, f32, *mut Ref) -> i32,
    pub new_brush: unsafe extern "C" fn(Ref, *const Color, *mut Ref) -> i32,
    pub supports_text: unsafe extern "C" fn(Ref, *mut u8) -> i32,
    pub get_default_font_size: unsafe extern "C" fn(Ref, *mut f32) -> i32,
    pub new_default_font: unsafe extern "C" fn(Ref, f32, *mut Ref) -> i32,
    pub new_image_from_buffer: unsafe extern "C" fn(Ref, i32, i32, i32, i32, *const c_void, *mut Ref) -> i32,
    pub new_path: unsafe extern "C" fn(Ref, *mut Ref) -> i32,
    pub supports_pixel_layout_bgra: unsafe extern "C" fn(Ref, *mut u8) -> i32,
    pub prefers_pixel_layout_bgra: unsafe extern "C" fn(Ref, *mut u8) -> i32,
    pub supports_pixel_layout_argb: unsafe extern "C" fn(Ref, *mut u8) -> i32,
    pub prefers_pixel_layout_argb: unsafe extern "C" fn(Ref, *mut u8) -> i32,
    pub retain_object: unsafe extern "C" fn(Ref) -> i32,
    pub release_object: unsafe extern "C" fn(Ref) -> i32,
}

pub static SUPPLIER: SupplierSuite = SupplierSuite {
    new_pen,
    new_brush,
    supports_text,
    get_default_font_size,
    new_default_font,
    new_image_from_buffer,
    new_path,
    supports_pixel_layout_bgra: answer_yes,
    prefers_pixel_layout_bgra: answer_yes,
    supports_pixel_layout_argb: answer_yes,
    prefers_pixel_layout_argb: answer_no,
    retain_object,
    release_object,
};

unsafe extern "C" fn push_state_stack(target: Ref) -> i32 {
    surface(target, |board| {
        board.canvas.push();
        ERR_NONE
    })
}

unsafe extern "C" fn pop_state_stack(target: Ref) -> i32 {
    surface(target, |board| if board.canvas.pop() { ERR_NONE } else { BAD_PARAMETER })
}

unsafe extern "C" fn paint_rect(target: Ref, color: *const Color, rect: *const RectF32) -> i32 {
    surface(target, |board| match (rgba(color), unsafe { rect.as_ref() }) {
        (Some(color), Some(r)) => {
            let mut path = Path::default();
            path.rect(r.left, r.top, r.width, r.height);
            board.canvas.fill(&path, false, color);
            ERR_NONE
        }
        _ => BAD_PARAMETER,
    })
}

unsafe extern "C" fn fill_path(target: Ref, brush: Ref, path: Ref, fill_type: i32) -> i32 {
    surface(target, |board| {
        let Board { canvas, objects, .. } = board;
        let (Some(Kind::Brush { color }), Some(Kind::Path(path))) = (kind(objects, brush), kind(objects, path)) else { return BAD_PARAMETER };
        canvas.fill(path, fill_type == FILL_EVEN_ODD, *color);
        ERR_NONE
    })
}

unsafe extern "C" fn stroke_path(target: Ref, pen: Ref, path: Ref) -> i32 {
    surface(target, |board| {
        let Board { canvas, objects, .. } = board;
        let (Some(Kind::Pen { color, size, dashes }), Some(Kind::Path(path))) = (kind(objects, pen), kind(objects, path)) else {
            return BAD_PARAMETER;
        };
        canvas.stroke(path, *size, dashes, *color);
        ERR_NONE
    })
}

unsafe extern "C" fn clip(target: Ref, owner: Ref, rect: *const Rect32) -> i32 {
    if owner != token(&SUPPLIER_TOKEN) {
        return BAD_PARAMETER;
    }
    surface(target, |board| match unsafe { rect.as_ref() } {
        Some(r) => {
            board.canvas.clip(r.left as f32, r.top as f32, r.width as f32, r.height as f32);
            ERR_NONE
        }
        None => BAD_PARAMETER,
    })
}

fn rect32(c: Clip) -> Rect32 {
    Rect32 { left: c.left, top: c.top, width: c.right - c.left, height: c.bottom - c.top }
}

unsafe extern "C" fn get_clip_bounds(target: Ref, out: *mut Rect32) -> i32 {
    surface(target, |board| unsafe { put(out, rect32(board.canvas.clip_bounds())) })
}

unsafe extern "C" fn is_within_clip_bounds(target: Ref, rect: *const Rect32, out: *mut u8) -> i32 {
    surface(target, |board| {
        let Some(r) = (unsafe { rect.as_ref() }) else { return BAD_PARAMETER };
        let (d, c) = (board.canvas.device_bounds(r.left as f32, r.top as f32, r.width as f32, r.height as f32), board.canvas.clip_bounds());
        let within = d.left >= c.left && d.top >= c.top && d.right <= c.right && d.bottom <= c.bottom;
        unsafe { put(out, u8::from(within)) }
    })
}

unsafe extern "C" fn transform(target: Ref, matrix: *const MatrixF32) -> i32 {
    surface(target, |board| match unsafe { matrix.as_ref() } {
        Some(MatrixF32 { mat }) if mat.iter().flatten().all(|v| v.is_finite()) => {
            board.canvas.transform(Matrix { a: mat[0][0], b: mat[0][1], c: mat[1][0], d: mat[1][1], tx: mat[2][0], ty: mat[2][1] });
            ERR_NONE
        }
        _ => BAD_PARAMETER,
    })
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn draw_string(_: Ref, _: Ref, _: Ref, _: *const u16, _: *const PointF32, _: i32, _: i32, _: f32) -> i32 {
    UNIMPLEMENTED
}

unsafe extern "C" fn draw_image(target: Ref, image: Ref, origin: *const PointF32, alpha: f32) -> i32 {
    surface(target, |board| {
        let Board { canvas, objects, .. } = board;
        let (Some(Kind::Image { width, height, pixels, scale }), Some(o)) = (kind(objects, image), unsafe { origin.as_ref() }) else {
            return BAD_PARAMETER;
        };
        canvas.image(*width, *height, pixels, (o.x, o.y), *scale, alpha.clamp(0.0, 1.0));
        ERR_NONE
    })
}

unsafe extern "C" fn set_interpolation_policy(target: Ref, policy: i32) -> i32 {
    surface(target, |board| {
        board.interpolation = policy;
        ERR_NONE
    })
}

unsafe extern "C" fn get_interpolation_policy(target: Ref, out: *mut i32) -> i32 {
    surface(target, |board| unsafe { put(out, board.interpolation) })
}

unsafe extern "C" fn set_anti_alias_policy(target: Ref, policy: i32) -> i32 {
    surface(target, |board| {
        board.antialias = policy;
        ERR_NONE
    })
}

unsafe extern "C" fn get_anti_alias_policy(target: Ref, out: *mut i32) -> i32 {
    surface(target, |board| unsafe { put(out, board.antialias) })
}

unsafe extern "C" fn flush(target: Ref) -> i32 {
    surface(target, |_| ERR_NONE)
}

unsafe extern "C" fn get_transform_to_screen_scale(target: Ref, out: *mut f32) -> i32 {
    surface(target, |_| unsafe { put(out, 1.0) })
}

#[repr(C)]
pub struct SurfaceSuite {
    pub push_state_stack: unsafe extern "C" fn(Ref) -> i32,
    pub pop_state_stack: unsafe extern "C" fn(Ref) -> i32,
    pub paint_rect: unsafe extern "C" fn(Ref, *const Color, *const RectF32) -> i32,
    pub fill_path: unsafe extern "C" fn(Ref, Ref, Ref, i32) -> i32,
    pub stroke_path: unsafe extern "C" fn(Ref, Ref, Ref) -> i32,
    pub clip: unsafe extern "C" fn(Ref, Ref, *const Rect32) -> i32,
    pub get_clip_bounds: unsafe extern "C" fn(Ref, *mut Rect32) -> i32,
    pub is_within_clip_bounds: unsafe extern "C" fn(Ref, *const Rect32, *mut u8) -> i32,
    pub transform: unsafe extern "C" fn(Ref, *const MatrixF32) -> i32,
    pub draw_string: unsafe extern "C" fn(Ref, Ref, Ref, *const u16, *const PointF32, i32, i32, f32) -> i32,
    pub draw_image: unsafe extern "C" fn(Ref, Ref, *const PointF32, f32) -> i32,
    pub set_interpolation_policy: unsafe extern "C" fn(Ref, i32) -> i32,
    pub get_interpolation_policy: unsafe extern "C" fn(Ref, *mut i32) -> i32,
    pub set_anti_alias_policy: unsafe extern "C" fn(Ref, i32) -> i32,
    pub get_anti_alias_policy: unsafe extern "C" fn(Ref, *mut i32) -> i32,
    pub flush: unsafe extern "C" fn(Ref) -> i32,
    pub get_transform_to_screen_scale: unsafe extern "C" fn(Ref, *mut f32) -> i32,
}

pub static SURFACE: SurfaceSuite = SurfaceSuite {
    push_state_stack,
    pop_state_stack,
    paint_rect,
    fill_path,
    stroke_path,
    clip,
    get_clip_bounds,
    is_within_clip_bounds,
    transform,
    draw_string,
    draw_image,
    set_interpolation_policy,
    get_interpolation_policy,
    set_anti_alias_policy,
    get_anti_alias_policy,
    flush,
    get_transform_to_screen_scale,
};

fn edit_path(target: Ref, f: impl FnOnce(&mut Path)) -> i32 {
    object(target, |board, index| match kind_mut(board, index) {
        Some(Kind::Path(path)) if path.points() < MAX_PATH_POINTS => {
            f(path);
            ERR_NONE
        }
        _ => BAD_PARAMETER,
    })
}

fn finite(points: &[f32]) -> bool {
    points.iter().all(|v| v.is_finite())
}

fn point(p: *const PointF32) -> Option<Point> {
    unsafe { p.as_ref() }.filter(|p| finite(&[p.x, p.y])).map(|p| (p.x, p.y))
}

unsafe extern "C" fn move_to(target: Ref, x: f32, y: f32) -> i32 {
    if !finite(&[x, y]) {
        return BAD_PARAMETER;
    }
    edit_path(target, |path| path.move_to((x, y)))
}

unsafe extern "C" fn line_to(target: Ref, x: f32, y: f32) -> i32 {
    if !finite(&[x, y]) {
        return BAD_PARAMETER;
    }
    edit_path(target, |path| path.line_to((x, y)))
}

unsafe extern "C" fn bezier_to(target: Ref, p1: *const PointF32, p2: *const PointF32, p3: *const PointF32) -> i32 {
    let (Some(p1), Some(p2), Some(p3)) = (point(p1), point(p2), point(p3)) else { return BAD_PARAMETER };
    edit_path(target, |path| path.cubic_to(p1, p2, p3))
}

unsafe extern "C" fn add_rect(target: Ref, rect: *const RectF32) -> i32 {
    let Some(r) = (unsafe { rect.as_ref() }).filter(|r| finite(&[r.left, r.top, r.width, r.height])).copied() else { return BAD_PARAMETER };
    edit_path(target, |path| path.rect(r.left, r.top, r.width, r.height))
}

unsafe extern "C" fn add_arc(target: Ref, center: *const PointF32, radius: f32, start: f32, sweep: f32) -> i32 {
    let Some(center) = point(center).filter(|_| finite(&[radius, start, sweep])) else { return BAD_PARAMETER };
    edit_path(target, |path| path.arc(center, radius, start, sweep))
}

unsafe extern "C" fn close(target: Ref) -> i32 {
    edit_path(target, Path::close)
}

#[repr(C)]
pub struct PathSuite {
    pub move_to: unsafe extern "C" fn(Ref, f32, f32) -> i32,
    pub line_to: unsafe extern "C" fn(Ref, f32, f32) -> i32,
    pub bezier_to: unsafe extern "C" fn(Ref, *const PointF32, *const PointF32, *const PointF32) -> i32,
    pub add_rect: unsafe extern "C" fn(Ref, *const RectF32) -> i32,
    pub add_arc: unsafe extern "C" fn(Ref, *const PointF32, f32, f32, f32) -> i32,
    pub close: unsafe extern "C" fn(Ref) -> i32,
}

pub static PATH: PathSuite = PathSuite { move_to, line_to, bezier_to, add_rect, add_arc, close };

unsafe extern "C" fn set_dash_pattern(target: Ref, dashes: *const f32, count: i32) -> i32 {
    let pattern: Vec<f32> = match (dashes.is_null(), usize::try_from(count)) {
        (_, Ok(0)) => Vec::new(),
        (false, Ok(n)) if n <= 64 => unsafe { std::slice::from_raw_parts(dashes, n) }.to_vec(),
        _ => return BAD_PARAMETER,
    };
    if !finite(&pattern) {
        return BAD_PARAMETER;
    }
    object(target, |board, index| match kind_mut(board, index) {
        Some(Kind::Pen { dashes, .. }) => {
            *dashes = pattern;
            ERR_NONE
        }
        _ => BAD_PARAMETER,
    })
}

#[repr(C)]
pub struct PenSuite {
    pub set_dash_pattern: unsafe extern "C" fn(Ref, *const f32, i32) -> i32,
}

pub static PEN: PenSuite = PenSuite { set_dash_pattern };

unsafe extern "C" fn set_scale_factor(target: Ref, factor: f32) -> i32 {
    if !(factor.is_finite() && factor > 0.0) {
        return BAD_PARAMETER;
    }
    object(target, |board, index| match kind_mut(board, index) {
        Some(Kind::Image { scale, .. }) => {
            *scale = factor;
            ERR_NONE
        }
        _ => BAD_PARAMETER,
    })
}

#[repr(C)]
pub struct ImageSuite {
    pub set_scale_factor: unsafe extern "C" fn(Ref, f32) -> i32,
}

pub static IMAGE: ImageSuite = ImageSuite { set_scale_factor };
