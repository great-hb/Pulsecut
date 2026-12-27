//! One triangle batch for the scene and text. Only new glyphs need a GDI raster pass.
pub(crate) mod msaa;
use crate::math::{bounds, corners, Pose, V};
use crate::saber_material::Surface;
use crate::scene::{hologram::Hologram, MenuSurface};
use anyhow::{ensure, Result};
use std::{
    collections::HashMap,
    mem::{size_of, zeroed},
    path::Path,
    ptr::{null, null_mut},
    sync::LazyLock,
};
use winapi::{
    shared::{minwindef::*, ntdef::HANDLE, windef::*},
    um::{libloaderapi::GetModuleHandleW, wingdi::*, winuser::*},
};
#[link(name = "opengl32")]
extern "system" {
    fn glViewport(x: i32, y: i32, w: i32, h: i32);
    pub(crate) fn glEnable(t: u32);
    pub(crate) fn glDisable(t: u32);
    pub(crate) fn glBlendFunc(a: u32, b: u32);
    pub(crate) fn glDepthMask(write: u8);
    fn glClearColor(r: f32, g: f32, b: f32, a: f32);
    fn glClear(mask: u32);
    fn glMatrixMode(t: u32);
    fn glLoadIdentity();
    fn glLoadMatrixf(m: *const f32);
    fn glFrustum(l: f64, r: f64, b: f64, t: f64, n: f64, f: f64);
    fn glOrtho(l: f64, r: f64, b: f64, t: f64, n: f64, f: f64);
    fn glVertexPointer(n: i32, t: u32, stride: i32, ptr: *const u8);
    fn glColorPointer(n: i32, t: u32, stride: i32, ptr: *const u8);
    fn glTexCoordPointer(n: i32, t: u32, stride: i32, ptr: *const u8);
    fn glDrawArrays(mode: u32, first: i32, n: i32);
    fn glEnableClientState(t: u32);
    fn glDisableClientState(t: u32);
    pub(crate) fn glGenTextures(n: i32, t: *mut u32);
    pub(crate) fn glDeleteTextures(n: i32, t: *const u32);
    fn glTexCoord2f(u: f32, v: f32);
    pub(crate) fn glBindTexture(t: u32, name: u32);
    pub(crate) fn glTexParameteri(t: u32, k: u32, v: i32);
    fn glTexParameterf(t: u32, k: u32, v: f32);
    pub(crate) fn glTexImage2D(
        t: u32,
        l: i32,
        internal: i32,
        w: i32,
        h: i32,
        border: i32,
        format: u32,
        ty: u32,
        p: *const u8,
    );
    fn glTexSubImage2D(
        t: u32,
        l: i32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        format: u32,
        ty: u32,
        p: *const u8,
    );
    fn glAlphaFunc(f: u32, v: f32);
    fn glBegin(t: u32);
    fn glEnd();
    fn glColor3f(r: f32, g: f32, b: f32);
    fn glVertex3f(x: f32, y: f32, z: f32);
    fn glPushMatrix();
    fn glPopMatrix();
    fn glMultMatrixf(m: *const f32);
    fn glFlush();
    fn glFinish();
    fn glGetString(name: u32) -> *const i8;
    fn glReadPixels(x: i32, y: i32, w: i32, h: i32, fmt: u32, t: u32, p: *mut u8);
}
pub type C = [f32; 4];
pub const WHITE: C = [0.95, 0.97, 1., 1.];
pub const MUTED: C = [0.67, 0.74, 0.86, 1.];
pub const GREEN: C = [0.35, 0.94, 0.94, 1.];
pub const DARK: C = [0.028, 0.043, 0.102, 1.];
pub const HANDS: [C; 2] = [[1., 0.19, 0.32, 1.], [0.12, 0.68, 1., 1.]];
pub fn shade(mut c: C, k: f32) -> C {
    for v in &mut c[..3] {
        *v *= k;
    }
    c
}
/// The cuts of a corner with radius 1, for every number of steps.
static CUTS: LazyLock<[[(f32, f32); 15]; 15]> = LazyLock::new(|| {
    std::array::from_fn(|steps| {
        std::array::from_fn(|i| {
            let turn = i as f32 / steps.max(1) as f32 * std::f32::consts::FRAC_PI_2;
            (1. - turn.cos(), 1. - turn.sin())
        })
    })
});
/// Vertical cuts through a rounded rectangle, from left to right. Each has its
/// distance from the left edge and its inset from the top and bottom edge.
pub(crate) fn rounded(w: f32, r: f32) -> impl Iterator<Item = (f32, f32)> {
    let steps = if r > 0. {
        (2.1 * r.sqrt()).ceil().clamp(2., 14.) as usize
    } else {
        0
    };
    let corner = &CUTS[steps];
    let cut = move |i: usize| (r * corner[i].0, r * corner[i].1);
    let right = (0..=steps).rev().map(move |i| {
        let (x, inset) = cut(i);
        (w - x, inset)
    });
    (0..=steps).map(cut).chain(right)
}
#[test]
fn rounded_cuts_run_across_the_whole_shape() {
    for (w, r) in [(20., 10.), (58., 7.8), (300., 0.)] {
        let cuts: Vec<_> = rounded(w, r).collect();
        assert_eq!(cuts[0], (0., r));
        assert_eq!(cuts[cuts.len() - 1], (w, r));
        assert!(cuts.windows(2).all(|p| p[0].0 <= p[1].0 + 1e-4));
        assert!(cuts.iter().any(|&(x, inset)| x <= r + 1e-4 && inset < 1e-4));
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_CLOSE {
        PostQuitMessage(0);
        return 0;
    }
    DefWindowProcW(hwnd, msg, w, l)
}
pub struct Window {
    pub hwnd: HWND,
    dc: HDC,
    pub w: i32,
    pub h: i32,
    pub chars: Vec<char>,
    pub mouse: (f32, f32),
    pub click: bool,
    pub wheel: i32,
    pub keys: Vec<i32>,
}
impl Window {
    pub fn new(hidden: bool) -> Result<Self> {
        unsafe {
            let name: Vec<u16> = "Pulsecut\0".encode_utf16().collect();
            let mut wc: WNDCLASSW = zeroed();
            wc.style = CS_OWNDC;
            wc.lpfnWndProc = Some(proc);
            wc.hInstance = GetModuleHandleW(null());
            wc.hIcon = LoadIconW(wc.hInstance, 1usize as *const u16);
            wc.lpszClassName = name.as_ptr();
            wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
            // A second window in the same process finds the class registered.
            const ALREADY_EXISTS: i32 = 1410;
            ensure!(
                RegisterClassW(&wc) != 0
                    || std::io::Error::last_os_error().raw_os_error() == Some(ALREADY_EXISTS),
                "RegisterClass failed"
            );
            let hwnd = CreateWindowExW(
                0,
                name.as_ptr(),
                name.as_ptr(),
                WS_OVERLAPPEDWINDOW | if hidden { 0 } else { WS_VISIBLE },
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                1280,
                800,
                null_mut(),
                null_mut(),
                wc.hInstance,
                null_mut(),
            );
            ensure!(!hwnd.is_null(), "window creation failed");
            let dc = GetDC(hwnd);
            let mut p: PIXELFORMATDESCRIPTOR = zeroed();
            p.nSize = size_of::<PIXELFORMATDESCRIPTOR>() as u16;
            p.nVersion = 1;
            p.dwFlags = PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER;
            p.iPixelType = PFD_TYPE_RGBA;
            p.cColorBits = 32;
            p.cDepthBits = 24;
            p.cAlphaBits = 8;
            let format = ChoosePixelFormat(dc, &p);
            ensure!(
                format != 0 && SetPixelFormat(dc, format, &p) != 0,
                "pixel format unavailable"
            );
            let gl = wglCreateContext(dc);
            ensure!(
                !gl.is_null() && wglMakeCurrent(dc, gl) != 0,
                "OpenGL context failed"
            );
            let func = wglGetProcAddress(b"wglSwapIntervalEXT\0".as_ptr().cast());
            if (func as usize) > 3 && func as usize != usize::MAX {
                let swap: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(func);
                swap(0);
            }
            Ok(Self {
                hwnd,
                dc,
                w: 1280,
                h: 800,
                chars: vec![],
                mouse: (0., 0.),
                click: false,
                wheel: 0,
                keys: vec![],
            })
        }
    }
    pub fn poll(&mut self) -> bool {
        unsafe {
            self.chars.clear();
            self.keys.clear();
            self.click = false;
            self.wheel = 0;
            let mut msg: MSG = zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                match msg.message {
                    WM_QUIT => return false,
                    WM_CHAR => {
                        if let Some(c) = char::from_u32(msg.wParam as u32) {
                            if !c.is_control() {
                                self.chars.push(c)
                            }
                        }
                    }
                    WM_KEYDOWN => {
                        if msg.lParam & (1 << 30) == 0
                            || matches!(
                                msg.wParam as i32,
                                VK_UP | VK_DOWN | VK_BACK | VK_PRIOR | VK_NEXT
                            )
                        {
                            self.keys.push(msg.wParam as i32)
                        }
                    }
                    WM_LBUTTONDOWN => self.click = true,
                    WM_MOUSEWHEEL => self.wheel += (msg.wParam as i32 >> 16).signum(),
                    _ => {}
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let mut r: RECT = zeroed();
            GetClientRect(self.hwnd, &mut r);
            self.w = r.right.max(1);
            self.h = r.bottom.max(1);
            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            ScreenToClient(self.hwnd, &mut pt);
            let scale = (self.w as f32 / 1200.).min(self.h as f32 / 700.);
            self.mouse = (
                (pt.x as f32 - self.w as f32 * 0.5) / scale + 600.,
                (pt.y as f32 - self.h as f32 * 0.5) / scale + 350.,
            );
            true
        }
    }
    pub fn show_spectator(&self, show: bool) {
        unsafe {
            ShowWindow(self.hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
    pub fn swap(&self) {
        unsafe {
            SwapBuffers(self.dc);
        }
    }
    pub fn finish(&self) {
        unsafe {
            glFinish();
        }
    }
    pub fn renderer(&self) -> String {
        unsafe {
            let s = glGetString(0x1f01);
            if s.is_null() {
                return "unknown".into();
            }
            std::ffi::CStr::from_ptr(s).to_string_lossy().into_owned()
        }
    }
    pub(crate) fn pixels(&self) -> Vec<u8> {
        let mut data = vec![0; self.w as usize * self.h as usize * 4];
        unsafe {
            glReadPixels(0, 0, self.w, self.h, 0x1908, 0x1401, data.as_mut_ptr());
        }
        data
    }
    pub fn snapshot(&self, file: &Path) -> Result<()> {
        let data = self.pixels();
        let out = std::io::BufWriter::new(std::fs::File::create(file)?);
        let mut png = png::Encoder::new(out, self.w as u32, self.h as u32);
        png.set_color(png::ColorType::Rgba);
        // OpenGL stores the bottom row first.
        let rows = data.chunks_exact(self.w as usize * 4).rev();
        png.write_header()?
            .write_image_data(&rows.flatten().copied().collect::<Vec<_>>())?;
        Ok(())
    }
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Vertex {
    p: V,
    c: C,
    uv: [f32; 2],
}
// Vertices for one draw pass. Every mutable access bumps `version`, so the
// renderer can tell whether its vertex buffer still holds the same contents.
struct Stream {
    vertices: Vec<Vertex>,
    id: u8,
    version: u64,
}
impl Stream {
    fn new(id: u8, capacity: usize) -> Self {
        Self {
            vertices: Vec::with_capacity(capacity),
            id,
            version: 0,
        }
    }
}
impl std::ops::Deref for Stream {
    type Target = Vec<Vertex>;
    fn deref(&self) -> &Vec<Vertex> {
        &self.vertices
    }
}
impl std::ops::DerefMut for Stream {
    fn deref_mut(&mut self) -> &mut Vec<Vertex> {
        self.version = self.version.wrapping_add(1);
        &mut self.vertices
    }
}
const ARRAY_BUFFER: u32 = 0x8892;
const STREAM_DRAW: u32 = 0x88E0;
const STATIC_DRAW: u32 = 0x88E4;
// One OpenGL buffer holding the five passes of `render_frame` back to back.
// Both eyes and the desktop mirror draw from it, so each frame's vertices are
// copied to the driver once instead of once per view.
struct VertexBuffer {
    bind: unsafe extern "system" fn(u32, u32),
    data: unsafe extern "system" fn(u32, isize, *const std::ffi::c_void, u32),
    sub_data: unsafe extern "system" fn(u32, isize, isize, *const std::ffi::c_void),
    delete: unsafe extern "system" fn(i32, *const u32),
    // The second and third keep the start of the wrapped menu's shapes and
    // letters, the last one both sabers.
    buffers: [u32; 4],
    capacity: usize,
    // Stream ids and versions of the passes the buffer holds.
    contents: Option<[(u8, u64); 5]>,
    // How many vertices the two menu buffers hold.
    held: [usize; 2],
    // How many of them each pass draws before its part of the first buffer.
    still: [usize; 5],
    // First vertex of each pass in the first buffer.
    first: [i32; 5],
}
impl VertexBuffer {
    unsafe fn new() -> Option<Self> {
        let gen: unsafe extern "system" fn(i32, *mut u32) =
            msaa::load_proc(&[b"glGenBuffers\0", b"glGenBuffersARB\0"])?;
        let mut vb = Self {
            bind: msaa::load_proc(&[b"glBindBuffer\0", b"glBindBufferARB\0"])?,
            data: msaa::load_proc(&[b"glBufferData\0", b"glBufferDataARB\0"])?,
            sub_data: msaa::load_proc(&[b"glBufferSubData\0", b"glBufferSubDataARB\0"])?,
            delete: msaa::load_proc(&[b"glDeleteBuffers\0", b"glDeleteBuffersARB\0"])?,
            buffers: [0; 4],
            capacity: 0,
            contents: None,
            held: [0; 2],
            still: [0; 5],
            first: [0; 5],
        };
        gen(4, vb.buffers.as_mut_ptr());
        (!vb.buffers.contains(&0)).then_some(vb)
    }
    // Refill the buffer unless it already holds these passes.
    unsafe fn fill(&mut self, passes: [&Stream; 5], menu: Option<&[Wrapped; 2]>) {
        let contents = passes.map(|s| (s.id, s.version));
        if self.contents == Some(contents) {
            return;
        }
        let stride = size_of::<Vertex>();
        self.still = [0; 5];
        for (i, wrapped) in menu.into_iter().flatten().enumerate() {
            let pass = [0, 4][i];
            // Copy again once enough has settled that copying it every frame
            // costs more.
            let same = wrapped.unchanged();
            self.held[i] = self.held[i].min(same);
            if same > self.held[i] + 1024 {
                self.held[i] = same;
                (self.bind)(ARRAY_BUFFER, self.buffers[i + 1]);
                (self.data)(
                    ARRAY_BUFFER,
                    (same * stride) as isize,
                    passes[pass].as_ptr().cast(),
                    STATIC_DRAW,
                );
            }
            self.still[pass] = self.held[i];
        }
        let parts: [&[Vertex]; 5] = std::array::from_fn(|i| &passes[i][self.still[i]..]);
        let bytes = parts.iter().map(|part| size_of_val(*part)).sum::<usize>();
        if bytes > self.capacity {
            self.capacity = bytes.next_power_of_two().max(1 << 16);
        }
        // Fresh storage each time. Views still queued on the GPU keep reading
        // the previous contents without stalling this upload.
        (self.bind)(ARRAY_BUFFER, self.buffers[0]);
        (self.data)(ARRAY_BUFFER, self.capacity as isize, null(), STREAM_DRAW);
        let mut offset = 0;
        for (first, part) in self.first.iter_mut().zip(parts) {
            *first = (offset / stride) as i32;
            if !part.is_empty() {
                let n = size_of_val(part);
                (self.sub_data)(
                    ARRAY_BUFFER,
                    offset as isize,
                    n as isize,
                    part.as_ptr().cast(),
                );
                offset += n;
            }
        }
        self.contents = Some(contents);
    }
    unsafe fn hold_sabers(&self, vertices: &[Vertex]) {
        (self.bind)(ARRAY_BUFFER, self.buffers[3]);
        (self.data)(
            ARRAY_BUFFER,
            size_of_val(vertices) as isize,
            vertices.as_ptr().cast(),
            STATIC_DRAW,
        );
        (self.bind)(ARRAY_BUFFER, 0);
    }
    // Read vertices from one of the buffers.
    unsafe fn read(&self, buffer: usize) {
        (self.bind)(ARRAY_BUFFER, self.buffers[buffer]);
        point_at(null());
    }
    unsafe fn draw(&self, pass: usize, count: usize) {
        let still = self.still[pass];
        if still > 0 {
            self.read(if pass == 0 { 1 } else { 2 });
            glDrawArrays(4, 0, still as i32);
            self.read(0);
        }
        glDrawArrays(4, self.first[pass], (count - still) as i32);
    }
}
impl Drop for VertexBuffer {
    fn drop(&mut self) {
        unsafe { (self.delete)(4, self.buffers.as_ptr()) }
    }
}
// An address in client memory, or an offset into the bound buffer.
unsafe fn point_at(vertices: *const u8) {
    let stride = size_of::<Vertex>() as i32;
    glVertexPointer(3, 0x1406, stride, vertices);
    glColorPointer(4, 0x1406, stride, vertices.wrapping_add(12));
    glTexCoordPointer(2, 0x1406, stride, vertices.wrapping_add(28));
}
/// The part of a convex shape on one side of a horizontal edge.
fn cut(shape: &[Vertex], edge: f32, side: f32) -> Vec<Vertex> {
    let mut out = Vec::with_capacity(shape.len() + 1);
    for (i, &b) in shape.iter().enumerate() {
        let a = shape[(i + shape.len() - 1) % shape.len()];
        let (from, to) = ((edge - a.p.1) * side, (edge - b.p.1) * side);
        if (from >= 0.) != (to >= 0.) {
            let k = from / (from - to);
            out.push(Vertex {
                p: a.p.mix(b.p, k),
                c: std::array::from_fn(|i| a.c[i] + (b.c[i] - a.c[i]) * k),
                uv: [0.; 2],
            });
        }
        if to >= 0. {
            out.push(b);
        }
    }
    out
}
#[test]
fn rows_are_cut_at_the_list_edge() {
    let corner = |x, y, red| Vertex {
        p: V(x, y, 0.),
        c: [red, 0., 0., 1.],
        uv: [0.; 2],
    };
    let tri = [corner(0., 0., 0.), corner(4., 0., 0.), corner(0., 4., 1.)];
    let top = cut(&tri, 2., 1.);
    assert_eq!(top.len(), 4);
    assert!(top.iter().all(|v| v.p.1 <= 2. && v.c[0] <= 0.5));
    let tip = cut(&tri, 2., -1.);
    assert_eq!(tip.len(), 3);
    assert!(tip.iter().all(|v| v.p.1 >= 2. && v.c[0] >= 0.5));
    assert!(cut(&tri, 5., -1.).is_empty());
    assert!(cut(&cut(&tri, 5., -1.), 9., 1.).is_empty());
}
// Clip broad triangles into vertical strips before projecting them onto
// the cylinder. Without subdivisions a wide backdrop cuts through its text.
fn bend(mut tri: [Vertex; 3], menu: MenuSurface, out: &mut Vec<Vertex>) {
    let project = |v: Vertex| Vertex {
        p: menu.curved(v.p),
        ..v
    };
    tri.sort_unstable_by(|a, b| a.p.0.total_cmp(&b.p.0));
    let [l, m, r] = tri;
    if r.p.0 - l.p.0 <= 0.082 {
        out.extend(tri.map(project));
        return;
    }
    let edge = |a: Vertex, b: Vertex, x: f32| {
        let k = ((x - a.p.0) / (b.p.0 - a.p.0)).clamp(0., 1.);
        project(Vertex {
            p: a.p.mix(b.p, k),
            c: std::array::from_fn(|i| a.c[i] + (b.c[i] - a.c[i]) * k),
            uv: [0.; 2],
        })
    };
    for (a, b) in [(l, m), (m, r)] {
        let n = ((b.p.0 - a.p.0) / 0.082).ceil() as usize;
        if n == 0 {
            continue;
        }
        let mut prev = [edge(l, r, a.p.0), project(a)];
        for i in 1..=n {
            let x = a.p.0 + (b.p.0 - a.p.0) * i as f32 / n as f32;
            let next = [edge(l, r, x), edge(a, b, x)];
            out.extend([prev[0], prev[1], next[0], next[0], prev[1], next[1]]);
            prev = next;
        }
    }
}
/// Shapes or letters of the menu as they were wrapped last time. Little of the
/// menu changes from one frame to the next, so only that part is wrapped again.
#[derive(Default)]
struct Wrapped {
    /// The flat triangles.
    flat: Vec<Vertex>,
    /// Where the wrapped vertices of each flat triangle end.
    ends: Vec<usize>,
    /// What the current update adds to `ends`.
    added: Vec<usize>,
    /// The wrapped vertices the current update replaces.
    old: Vec<Vertex>,
    /// How many wrapped vertices stayed the same since the last upload.
    same: std::cell::Cell<usize>,
}
impl Wrapped {
    /// Where the wrapped vertices of a flat triangle start.
    fn start(&self, triangle: usize) -> usize {
        triangle.checked_sub(1).map_or(0, |i| self.ends[i])
    }
    /// How many vertices from the start an upload may skip.
    fn unchanged(&self) -> usize {
        self.same
            .replace(usize::MAX)
            .min(self.start(self.ends.len()))
    }
    /// Replace what `wrapped` holds by the triangles of `flat`. `wrap` places
    /// one triangle. It treats triangles from `keyboard` on differently.
    fn update(
        &mut self,
        flat: &mut Vec<Vertex>,
        wrapped: &mut Vec<Vertex>,
        keyboard: usize,
        wrap: impl Fn(bool, [Vertex; 3], &mut Vec<Vertex>),
    ) {
        let triangles = |v: &[Vertex], first: usize, count: usize| -> *const [u8] {
            let part = &v[first * 3..][..count * 3];
            std::ptr::slice_from_raw_parts(part.as_ptr().cast(), size_of_val(part))
        };
        // Nine floats without padding, so equal bytes mean equal vertices.
        const { assert!(size_of::<Vertex>() == 9 * size_of::<f32>()) }
        let equal = |a: usize, b: usize, count: usize| unsafe {
            *triangles(flat, a, count) == *triangles(&self.flat, b, count)
        };
        let (count, before) = (flat.len() / 3, self.ends.len());
        // The start that did not change stays where it is.
        let mut kept = 0;
        for block in [32, 1] {
            while kept + block <= count.min(before) && equal(kept, kept, block) {
                kept += block;
            }
        }
        let start = self.start(kept);
        self.same.set(self.same.get().min(start));
        self.old.clear();
        self.old
            .extend_from_slice(&wrapped[start..self.start(before)]);
        wrapped.truncate(start);
        for i in kept..count {
            // Rows that appear or disappear move the triangles after them.
            // Those still have the same distance from the end.
            let last = [i, (i + before).wrapping_sub(count)]
                .into_iter()
                .find(|&j| {
                    (kept..before).contains(&j)
                        && (j < keyboard) == (i < keyboard)
                        && equal(i, j, 1)
                });
            match last {
                Some(j) => wrapped
                    .extend_from_slice(&self.old[self.start(j) - start..self.ends[j] - start]),
                None => {
                    let triangle = std::array::from_fn(|k| flat[i * 3 + k]);
                    wrap(i >= keyboard, triangle, wrapped)
                }
            }
            self.added.push(wrapped.len());
        }
        self.ends.truncate(kept);
        self.ends.append(&mut self.added);
        std::mem::swap(flat, &mut self.flat);
        flat.clear();
    }
}
#[test]
fn a_changed_menu_wraps_like_a_new_one() {
    let menu = MenuSurface::new(1.275, 100, true);
    let plane = crate::scene::KeyboardPlane(1.275);
    let wrap = |keyboard, triangle: [Vertex; 3], out: &mut Vec<Vertex>| {
        if keyboard {
            out.extend(triangle.map(|v| Vertex {
                p: plane.world(v.p),
                ..v
            }));
        } else {
            bend(triangle, menu, out);
        }
    };
    let shape = |x: f32, width: f32| {
        [(x, 0.), (x + width, 0.), (x, 0.3)].map(|(x, y)| Vertex {
            p: V(x, 1.5 + y, -2.35),
            c: [x, width, 0., 1.],
            uv: [0.; 2],
        })
    };
    let bits = |v: &[Vertex]| -> Vec<[u32; 9]> {
        v.iter()
            .map(|v| {
                let [r, g, b, a] = v.c;
                [v.p.0, v.p.1, v.p.2, r, g, b, a, v.uv[0], v.uv[1]].map(f32::to_bits)
            })
            .collect()
    };
    let row = |i: usize| shape(i as f32 * 0.01 - 1., 0.05 + (i % 7) as f32 * 0.1);
    let all: Vec<_> = (0..200).map(row).collect();
    let mut changed = all.clone();
    changed[70] = shape(0.4, 0.9);
    changed[199] = shape(0.5, 0.2);
    let mut longer = changed.clone();
    longer.splice(90..90, (0..5).map(|i| shape(-0.7, 0.2 + i as f32 * 0.1)));
    let mut shorter = longer.clone();
    shorter.drain(40..60);
    // Two equal triangles on both sides of the first key.
    let mut twins = shorter.clone();
    twins[150] = twins[149];
    let mut fewer = twins.clone();
    fewer.pop();
    let steps = [
        (&all, 0, 0),
        (&all, 200, 200),
        (&changed, 200, 70),
        (&longer, 200, 90),
        (&shorter, 200, 40),
        (&twins, 200, 150),
        (&fewer, 200, 184),
    ];
    for keyboard in [150, usize::MAX] {
        let (mut kept, mut wrapped) = (Wrapped::default(), vec![]);
        for (i, (rows, _, same)) in steps.into_iter().enumerate() {
            let mut fresh = vec![];
            let mut start = 0;
            for (j, &triangle) in rows.iter().enumerate() {
                if j == same {
                    start = fresh.len();
                }
                wrap(j >= keyboard, triangle, &mut fresh);
            }
            if same == rows.len() {
                start = fresh.len();
            }
            let mut flat = rows.concat();
            kept.update(&mut flat, &mut wrapped, keyboard, wrap);
            assert!(bits(&wrapped) == bits(&fresh), "step {i}");
            assert_eq!(kept.unchanged(), start, "step {i}");
            assert!(flat.is_empty());
            // Rays and sabers follow the menu until the next update.
            wrapped.extend(shape(0., 0.1));
        }
    }
}
/// A picture in the menu with round corners.
struct Picture {
    texture: u32,
    /// The whole picture, clockwise from its top left corner.
    quad: [V; 4],
    /// The rows in view, from 0 at the top to 1 at the bottom.
    part: [f32; 2],
    size: [f32; 2],
    radius: f32,
}
#[derive(Clone, Copy)]
struct Glyph {
    u: f32,
    v: f32,
    w: f32,
    // Raster size relative to the normal 44 pixel glyphs.
    scale: f32,
}
const CELL: i32 = 64;
const TEX: i32 = 2048;
// Normal glyphs fill the top half of the atlas, large HUD glyphs the bottom.
const TEX_HEIGHT: i32 = 4096;
const LARGE: i32 = 3;
const SURFACE: i32 = CELL * LARGE;
// The atlas also holds every glyph at half and quarter size. Small text loses
// thin strokes without them.
const SMALLER: i32 = 2;
/// Scale a square picture down to `side` pixels, half its size.
fn halved(pixels: &[u8], side: usize) -> Vec<u8> {
    let mut small = Vec::with_capacity(side * side);
    for rows in pixels.chunks_exact(side * 4) {
        let (upper, lower) = rows.split_at(side * 2);
        let pairs = upper.chunks_exact(2).zip(lower.chunks_exact(2));
        small.extend(pairs.map(|(a, b)| {
            let sum: u32 = a.iter().chain(b).map(|&p| p as u32).sum();
            ((sum + 2) / 4) as u8
        }));
    }
    small
}
struct Font {
    dc: HDC,
    bits: *const u8,
    glyphs: HashMap<(bool, char), Glyph>,
    // Copies of the ASCII entries in `glyphs`, indexed by [score][char].
    ascii: [[Option<Glyph>; 128]; 2],
    large_glyphs: [Option<Glyph>; 128],
    large_count: i32,
    large: bool,
    bitmap: HBITMAP,
    ui: HFONT,
    teko: HFONT,
    large_teko: HFONT,
    registration: HANDLE,
    score: bool,
    score_ascent: f32,
    score_center: f32,
    tex: u32,
}
impl Font {
    unsafe fn new() -> Result<Self> {
        let dc = CreateCompatibleDC(null_mut());
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = SURFACE;
        info.bmiHeader.biHeight = -SURFACE;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        ensure!(
            !bmp.is_null() && !bits.is_null(),
            "could not create font surface"
        );
        SelectObject(dc, bmp.cast());
        let font = CreateFontA(
            -44,
            0,
            0,
            0,
            600,
            0,
            0,
            0,
            1,
            0,
            0,
            4,
            0,
            b"Segoe UI\0".as_ptr().cast(),
        );
        ensure!(!font.is_null(), "Segoe UI unavailable");
        // Use the viewer's font for the HUD and cut feedback. Register it
        // inside this process so the player needs no system font installation.
        let bytes = include_bytes!("../assets/teko-medium.ttf");
        let registration = AddFontMemResourceEx(
            bytes.as_ptr() as *mut _,
            bytes.len() as u32,
            null_mut(),
            &mut 0,
        );
        let teko = if registration.is_null() {
            null_mut()
        } else {
            CreateFontA(
                -44,
                0,
                0,
                0,
                500,
                0,
                0,
                0,
                1,
                0,
                0,
                4,
                0,
                b"Teko Medium\0".as_ptr().cast(),
            )
        };
        let large_teko = if registration.is_null() {
            null_mut()
        } else {
            CreateFontA(
                -44 * LARGE,
                0,
                0,
                0,
                500,
                0,
                0,
                0,
                1,
                0,
                0,
                4,
                0,
                b"Teko Medium\0".as_ptr().cast(),
            )
        };
        let mut metrics: TEXTMETRICW = zeroed();
        SelectObject(dc, if teko.is_null() { font } else { teko }.cast());
        GetTextMetricsW(dc, &mut metrics);
        let score_ascent = metrics.tmAscent as f32 / 44. - 0.235;
        let score_center = (metrics.tmAscent - metrics.tmDescent) as f32 / 88.;
        SelectObject(dc, font.cast());
        SetTextColor(dc, 0xffffff);
        SetBkColor(dc, 0);
        let mut tex = 0;
        glGenTextures(1, &mut tex);
        glBindTexture(0xde1, tex);
        glTexParameteri(0xde1, 0x2801, 0x2703); // GL_LINEAR_MIPMAP_LINEAR
        glTexParameterf(0xde1, 0x8501, -0.5); // GL_TEXTURE_LOD_BIAS, sharper
        glTexParameteri(0xde1, 0x813d, SMALLER); // GL_TEXTURE_MAX_LEVEL
        glTexParameteri(0xde1, 0x2800, 0x2601);
        for level in 0..=SMALLER {
            let (w, h) = (TEX >> level, TEX_HEIGHT >> level);
            let empty = vec![0; (w * h) as usize];
            glTexImage2D(
                0xde1,
                level,
                0x1906,
                w,
                h,
                0,
                0x1906,
                0x1401,
                empty.as_ptr(),
            );
        }
        Ok(Self {
            dc,
            bits: bits.cast(),
            glyphs: HashMap::new(),
            ascii: [[None; 128]; 2],
            large_glyphs: [None; 128],
            large_count: 0,
            large: false,
            bitmap: bmp,
            ui: font,
            teko,
            large_teko,
            registration,
            score: false,
            score_ascent,
            score_center,
            tex,
        })
    }
    fn get(&mut self, ch: char) -> Glyph {
        // Text is laid out every frame and is almost all ASCII. Index those
        // glyphs directly instead of hashing each character.
        let ascii = (ch as u32) < 128;
        if ascii {
            if let Some(g) = self.ascii[self.score as usize][ch as usize] {
                return g;
            }
        }
        unsafe {
            let key = (self.score, ch);
            if let Some(g) = self.glyphs.get(&key) {
                return *g;
            }
            if self.glyphs.len() >= 1024 {
                return self.glyphs[&(false, '?')];
            }
            let font = if self.score && !self.teko.is_null() {
                self.teko
            } else {
                self.ui
            };
            let i = self.glyphs.len() as i32;
            let x = (i % 32) * CELL;
            let y = (i / 32) * CELL;
            let width = self.raster(font, ch, 1, x, y);
            let glyph = Glyph {
                u: x as f32 / TEX as f32,
                v: y as f32 / TEX_HEIGHT as f32,
                w: width as f32 / 44.,
                scale: 1.,
            };
            self.glyphs.insert(key, glyph);
            if ascii {
                self.ascii[self.score as usize][ch as usize] = Some(glyph);
            }
            glyph
        }
    }
    // Draw one glyph into the atlas and return its advance in pixels.
    unsafe fn raster(&self, font: HFONT, ch: char, scale: i32, x: i32, y: i32) -> i32 {
        let cell = CELL * scale;
        SelectObject(self.dc, font.cast());
        let mut s = [0; 2];
        let text = ch.encode_utf16(&mut s);
        PatBlt(self.dc, 0, 0, SURFACE, SURFACE, BLACKNESS);
        let mut sz: SIZE = zeroed();
        GetTextExtentPoint32W(self.dc, text.as_ptr(), text.len() as i32, &mut sz);
        if ch == ':' && (font == self.teko || font == self.large_teko) {
            // Teko draws its colon as one block. Stack two of its periods,
            // centered on the digits.
            let dot = '.' as u16;
            let before = SetBkMode(self.dc, TRANSPARENT as i32);
            for rise in [0.1, 0.395f32] {
                let up = (44. * scale as f32 * rise).round() as i32;
                TextOutW(self.dc, 2 * scale, -up, &dot, 1);
            }
            SetBkMode(self.dc, before);
        } else {
            TextOutW(self.dc, 2 * scale, 0, text.as_ptr(), text.len() as i32);
        }
        GdiFlush();
        let pixels = std::slice::from_raw_parts(self.bits, (SURFACE * SURFACE * 4) as usize);
        let mut alpha: Vec<u8> = pixels
            .chunks_exact(SURFACE as usize * 4)
            .take(cell as usize)
            .flat_map(|row| row.chunks_exact(4).take(cell as usize).map(|p| p[1]))
            .collect();
        glBindTexture(0xde1, self.tex);
        glTexSubImage2D(0xde1, 0, x, y, cell, cell, 0x1906, 0x1401, alpha.as_ptr());
        for level in 1..=SMALLER {
            let side = cell >> level;
            alpha = halved(&alpha, side as usize);
            let (x, y) = (x >> level, y >> level);
            glTexSubImage2D(
                0xde1,
                level,
                x,
                y,
                side,
                side,
                0x1906,
                0x1401,
                alpha.as_ptr(),
            );
        }
        sz.cx
    }
    // The glyph to draw. Large text keeps the normal advance, so its layout
    // matches measure().
    fn sharp(&mut self, ch: char) -> Glyph {
        let normal = self.get(ch);
        let slot = ch as usize;
        if !self.large || !self.score || self.large_teko.is_null() || slot >= 128 {
            return normal;
        }
        if let Some(g) = self.large_glyphs[slot] {
            return g;
        }
        let columns = TEX / SURFACE;
        if self.large_count >= columns * ((TEX_HEIGHT - TEX) / SURFACE) {
            return normal;
        }
        let x = self.large_count % columns * SURFACE;
        let y = TEX + self.large_count / columns * SURFACE;
        unsafe { self.raster(self.large_teko, ch, LARGE, x, y) };
        self.large_count += 1;
        let glyph = Glyph {
            u: x as f32 / TEX as f32,
            v: y as f32 / TEX_HEIGHT as f32,
            w: normal.w,
            scale: LARGE as f32,
        };
        self.large_glyphs[slot] = Some(glyph);
        glyph
    }
}
impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            glDeleteTextures(1, &self.tex);
            DeleteDC(self.dc);
            DeleteObject(self.bitmap.cast());
            DeleteObject(self.ui.cast());
            if !self.teko.is_null() {
                DeleteObject(self.teko.cast());
            }
            if !self.large_teko.is_null() {
                DeleteObject(self.large_teko.cast());
            }
            if !self.registration.is_null() {
                RemoveFontMemResourceEx(self.registration);
            }
        }
    }
}
enum Projection {
    Perspective([f32; 4]),
    FlatMenu(f32),
}
pub struct Draw {
    msaa: std::cell::RefCell<msaa::Msaa>,
    pub samples: u8,
    pub(crate) notes: crate::scene::notes::Batch,
    menu: Option<MenuSurface>,
    keyboard: Option<(usize, usize, crate::scene::KeyboardPlane)>,
    curved_solids: Stream,
    curved_text: Stream,
    // How the two streams above were made, and for which surfaces.
    wrapped: [Wrapped; 2],
    wrapped_for: Option<(
        MenuSurface,
        Option<(usize, usize, crate::scene::KeyboardPlane)>,
    )>,
    images: Vec<Picture>,
    textures: Vec<(u32, i32, i32)>,
    solids: Stream,
    wall_faces: Stream,
    pub(crate) visible_walls: Vec<(f32, usize, crate::map::Sample)>,
    pub(crate) arc_points: Vec<(V, f32)>,
    dots: Stream,
    additive: Stream,
    letters: Stream,
    // None without OpenGL 1.5 buffer objects. Passes then draw from client memory.
    vertex_buffer: std::cell::RefCell<Option<VertexBuffer>>,
    font: Font,
    pub model_trail: Option<(f32, f32)>,
    // Left and right saber. Empty while the vertex buffer holds them.
    sabers: Vec<Vertex>,
    // Where each saber starts, and the end of the right one.
    saber_parts: [usize; 3],
    mesh: Option<[Vec<Surface>; 2]>,
    pub scheme: Option<[C; 2]>,
    pub wall_color: C,
    pub fill_walls: bool,
    pub arrow_glow: bool,
    /// Radius in meters of the scoring dot. It replaces the dot on dot notes and joins the arrow on others.
    pub accuracy_dot: Option<f32>,
    /// Dark edge around the scoring dot, which separates it from the arrow.
    pub accuracy_outline: bool,
    /// Notes and walls nearer than this depth are hidden. Only the lane preview sets it.
    pub near_limit: f32,
    /// Chart objects are cut off left of this position, where the practice panel is.
    pub left_limit: f32,
    /// Hides the trail of the hand that has no saber.
    pub idle_hand: Option<usize>,
    pub hud: crate::counters::Hud,
    pub note_scale: f32,
    halo: [Option<(V, V, f32, C)>; 2],
    style: crate::saber_settings::SaberSettings,
    pub poses: [Option<Pose>; 2],
    pub hologram: Option<Hologram>,
    /// Opposite corners of the right saber's model, in its own frame.
    extent: Option<[V; 2]>,
    // Geometry that rarely changes, keyed by its inputs. See `cached_solids`.
    cached: Vec<Option<(Vec<u32>, Vec<Vertex>)>>,
}
// Slots for `Draw::cached_solids`.
pub const FEET_CACHE: usize = 0;
pub const DENSITY_CACHE: usize = 1;
impl Draw {
    pub fn new() -> Result<Self> {
        unsafe {
            let mut font = Font::new()?;
            font.get('?');
            font.score = true;
            for ch in "0123456789+-.%MISX".chars() {
                font.get(ch);
            }
            font.score = false;
            Ok(Self {
                msaa: Default::default(),
                samples: 0,
                notes: crate::scene::notes::Batch::new(),
                menu: None,
                keyboard: None,
                curved_solids: Stream::new(0, 0),
                curved_text: Stream::new(1, 0),
                wrapped: Default::default(),
                wrapped_for: None,
                images: Vec::new(),
                textures: Vec::new(),
                solids: Stream::new(2, 32000),
                wall_faces: Stream::new(3, 0),
                visible_walls: Vec::new(),
                arc_points: Vec::new(),
                dots: Stream::new(4, 0),
                additive: Stream::new(5, 0),
                letters: Stream::new(6, 12000),
                vertex_buffer: VertexBuffer::new().into(),
                font,
                model_trail: None,
                sabers: Vec::new(),
                saber_parts: [0; 3],
                mesh: None,
                scheme: None,
                wall_color: [1.; 4],
                fill_walls: false,
                arrow_glow: true,
                accuracy_dot: None,
                accuracy_outline: false,
                near_limit: f32::INFINITY,
                left_limit: f32::NEG_INFINITY,
                idle_hand: None,
                hud: Default::default(),
                note_scale: 1.,
                halo: [None; 2],
                style: Default::default(),
                poses: [None; 2],
                hologram: None,
                extent: None,
                cached: Vec::new(),
            })
        }
    }
    pub fn clear(&mut self) {
        self.notes.clear();
        self.menu = None;
        self.keyboard = None;
        self.images.clear();
        self.solids.clear();
        self.wall_faces.clear();
        self.dots.clear();
        self.additive.clear();
        self.letters.clear();
        self.poses = [None; 2];
        self.hologram = None;
        self.idle_hand = None;
    }
    // Only the outgoing pause panel has been emitted at this point.
    pub fn slide_pause(&mut self, height: f32) {
        let move_point = |p: &mut V| *p = V(p.0 * 0.65, height + (p.1 - 1.5) * 0.65, p.2 + 0.35);
        for v in self.solids.iter_mut().chain(self.letters.iter_mut()) {
            move_point(&mut v.p);
        }
        for picture in &mut self.images {
            picture.quad.iter_mut().for_each(move_point);
        }
    }
    pub fn begin_keyboard(&mut self, plane: crate::scene::KeyboardPlane) {
        self.keyboard = Some((self.solids.len(), self.letters.len(), plane));
    }
    // Vertex counts per batch, reported by --benchmark.
    pub fn vertex_counts(&self) -> [usize; 5] {
        [
            self.solids.len(),
            self.wall_faces.len(),
            self.dots.len(),
            self.additive.len(),
            self.letters.len(),
        ]
    }
    // Reuse storage across video frames and leaderboard pages. Slot 0 belongs
    // to the web panel. Other slots hold visible player avatars.
    pub fn upload_image(&mut self, slot: usize, w: i32, h: i32, bgra: &[u8]) {
        assert_eq!(bgra.len(), (w * h * 4) as usize);
        while self.textures.len() <= slot {
            self.textures.push((0, 0, 0));
        }
        let (tex, tw, th) = &mut self.textures[slot];
        unsafe {
            if *tex == 0 {
                glGenTextures(1, tex);
            }
            glBindTexture(0xde1, *tex);
            if (*tw, *th) != (w, h) {
                // Smaller copies stop a large picture from flickering in a small
                // place. Clamping keeps the opposite edge out of the border.
                glTexParameteri(0xde1, 0x8191, 1); // GL_GENERATE_MIPMAP
                glTexParameteri(0xde1, 0x2801, 0x2703); // GL_LINEAR_MIPMAP_LINEAR
                glTexParameterf(0xde1, 0x8501, -0.5); // GL_TEXTURE_LOD_BIAS, sharper
                glTexParameteri(0xde1, 0x2800, 0x2601);
                glTexParameteri(0xde1, 0x2802, 0x812f); // GL_CLAMP_TO_EDGE
                glTexParameteri(0xde1, 0x2803, 0x812f);
                glTexImage2D(0xde1, 0, 0x1908, w, h, 0, 0x80e1, 0x1401, bgra.as_ptr());
                *tw = w;
                *th = h;
            } else {
                glTexSubImage2D(0xde1, 0, 0, 0, w, h, 0x80e1, 0x1401, bgra.as_ptr());
            }
        }
    }
    pub fn image(&mut self, slot: usize, area: [f32; 4], radius: f32) {
        self.image_slice(slot, area, [0., 1.], radius);
    }
    /// Draw some rows of a picture, from 0 at its top to 1 at its bottom.
    pub fn image_slice(
        &mut self,
        slot: usize,
        [x, y, w, h]: [f32; 4],
        part: [f32; 2],
        radius: f32,
    ) {
        use crate::scene::panel;
        if let Some(&(texture, _, _)) = self.textures.get(slot) {
            if texture != 0 {
                self.images.push(Picture {
                    texture,
                    quad: [
                        panel(x, y, 0.013),
                        panel(x + w, y, 0.013),
                        panel(x + w, y + h, 0.013),
                        panel(x, y + h, 0.013),
                    ],
                    part,
                    size: [w, h],
                    radius,
                });
            }
        }
    }
    pub fn saber(
        &mut self,
        path: Option<&Path>,
        style: &crate::saber_settings::SaberSettings,
    ) -> Result<()> {
        self.mesh = None;
        self.model_trail = None;
        self.update_saber(style);
        let Some(path) = path else { return Ok(()) };
        let crate::saber::Model {
            sabers: mesh,
            trail: embedded,
        } = crate::saber::load(path)?;
        self.mesh = Some(mesh);
        self.model_trail = path
            .parent()
            .and_then(Path::parent)
            .and_then(|base| {
                let cache = base
                    .join("UserData/Saber Factory/Cache")
                    .join(path.file_name()?)
                    .with_extension("trail");
                let v: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(cache).ok()?).ok()?;
                let length = v["Length"].as_f64()? as f32;
                let width = v["Width"].as_f64()? as f32;
                ((1.0..=100.).contains(&length) && (0.001..=2.).contains(&width))
                    .then_some((length, width))
            })
            .or(embedded);
        self.update_saber(style);
        Ok(())
    }
    pub fn update_saber(&mut self, style: &crate::saber_settings::SaberSettings) {
        self.style = style.clone();
        self.halo = [None; 2];
        self.extent = None;
        if let Some(mesh) = &self.mesh {
            let points = mesh[1].iter().flat_map(|surface| &surface.vertices);
            let extent = bounds(points.map(|v| {
                let v = style.transform(*v);
                V(v.0, v.1, -v.2)
            }));
            self.extent = (extent[0].0 <= extent[1].0).then_some(extent);
        }
        let mut vertices = Vec::new();
        for hand in 0..2 {
            let tint = style.tint(hand, self.scheme.unwrap_or(HANDS)[hand]);
            if self.mesh.is_none() {
                default_saber(style, tint, &mut vertices);
            }
            for surface in self.mesh.iter().flat_map(|mesh| &mesh[hand]) {
                if let Some((a, b, r)) = surface.blade() {
                    let endpoint = |z| {
                        let v = style.transform(V(0., 0., z));
                        V(v.0, v.1, -v.2)
                    };
                    self.halo[hand] = Some((
                        endpoint(a),
                        endpoint(b),
                        r * style.scale[0],
                        shade(surface.color(tint, V::ZERO), surface.halo()),
                    ));
                }
                for face in surface.vertices.chunks_exact(3) {
                    let normal = (face[1] - face[0]).cross(face[2] - face[0]).unit();
                    let [r, g, b, _] = surface.color(tint, normal);
                    vertices.extend(face.iter().map(|v| {
                        let v = style.transform(*v);
                        Vertex {
                            p: V(v.0, v.1, -v.2),
                            c: [r, g, b, 1.],
                            uv: [0.; 2],
                        }
                    }));
                }
            }
            self.saber_parts[hand + 1] = vertices.len();
        }
        // Display lists would do as well, but while one exists NVIDIA's driver
        // takes milliseconds for every new picture.
        if let Some(vb) = self.vertex_buffer.get_mut() {
            unsafe { vb.hold_sabers(&vertices) }
            vertices = Vec::new();
        }
        self.sabers = vertices;
    }
    /// Opposite corners of the right saber, in its own frame.
    pub fn saber_box(&self) -> [V; 2] {
        self.extent.unwrap_or_else(|| {
            const RADIUS: f32 = 0.034;
            let ends = [V(-RADIUS, -RADIUS, -0.18), V(RADIUS, RADIUS, 1.)];
            bounds(corners(ends).map(|v| {
                let v = self.style.transform(v);
                V(v.0, v.1, -v.2)
            }))
        })
    }
    pub fn tri(&mut self, p: [V; 3], c: C) {
        self.solids.extend(p.map(|p| Vertex { p, c, uv: [0.; 2] }))
    }
    pub fn tri_colors(&mut self, p: [V; 3], colors: [C; 3]) {
        self.solids.extend(
            p.into_iter()
                .zip(colors)
                .map(|(p, c)| Vertex { p, c, uv: [0.; 2] }),
        );
    }
    // The viewer shader outputs already contain the glow intensity. Use
    // premultiplied blending for dots and additive blending for arrows/trails.
    pub fn glow_quad(&mut self, points: [V; 4], colors: [C; 4], additive: bool) {
        let buf = if additive {
            &mut self.additive
        } else {
            &mut self.dots
        };
        buf.extend([0, 1, 2, 0, 2, 3].map(|i| Vertex {
            p: points[i],
            c: colors[i],
            uv: [0.; 2],
        }));
    }
    pub fn wall_face(&mut self, points: [V; 4], color: C, opacity: f32) {
        // Lightweight core, before environment fog. Straight alpha blend.
        let mut c = color.map(|v| {
            let tint = v + (1.0 - v) * 0.75;
            tint * 0.1 + v * 0.2
        });
        c[3] = 0.7 * opacity;
        self.wall_quad(points, c);
    }
    // Keep translucent outlines in the sorted face stream with depth writes off.
    pub(crate) fn wall_edge(&mut self, a: V, b: V, eye: V, width: f32, c: C) {
        let normal = (eye - a).cross(b - a);
        if normal.dot(normal) < 1e-12 {
            return;
        }
        let r = normal.unit() * (width * 0.5);
        self.wall_quad([a - r, b - r, b + r, a + r], c);
    }
    fn wall_quad(&mut self, points: [V; 4], c: C) {
        self.wall_faces.extend([0, 1, 2, 0, 2, 3].map(|i| Vertex {
            p: points[i],
            c,
            uv: [0.; 2],
        }));
    }
    /// Whether the menu shows something within some canvas units of a point.
    /// This needs the flat menu, before it is wrapped.
    pub fn covers(&self, (x, y): (f32, f32), margin: f32) -> bool {
        let p = crate::scene::panel(x, y, 0.);
        let margin = margin * crate::scene::UNIT;
        let near = |v: f32, [a, b, c]: [f32; 3]| {
            a.min(b).min(c) - margin <= v && v <= a.max(b).max(c) + margin
        };
        self.solids.chunks_exact(3).any(|t| {
            near(p.0, [t[0].p.0, t[1].p.0, t[2].p.0]) && near(p.1, [t[0].p.1, t[1].p.1, t[2].p.1])
        })
    }
    pub fn wrap_menu(&mut self, menu: MenuSurface, rays: &[(V, V, C)]) {
        self.menu = Some(menu);
        if let Some(hologram) = &mut self.hologram {
            hologram.place(menu);
        }
        let keys = self.keyboard;
        if self.wrapped_for.replace((menu, keys)) != Some((menu, keys)) {
            self.wrapped = Default::default();
        }
        let first = keys.map_or([usize::MAX; 2], |(solids, letters, _)| {
            [solids / 3, letters / 3]
        });
        // Letters are small enough to stay flat.
        let place = |key: bool, triangle: [Vertex; 3], out: &mut Vec<Vertex>| {
            out.extend(triangle.map(|v| Vertex {
                p: match keys {
                    Some((_, _, plane)) if key => plane.world(v.p),
                    _ => menu.curved(v.p),
                },
                ..v
            }))
        };
        let [solids, letters] = &mut self.wrapped;
        solids.update(
            &mut self.solids,
            &mut self.curved_solids,
            first[0],
            |key, triangle, out| {
                if key {
                    place(key, triangle, out)
                } else {
                    bend(triangle, menu, out)
                }
            },
        );
        letters.update(&mut self.letters, &mut self.curved_text, first[1], place);
        // Rays and the standing guide stay in tracking space.
        std::mem::swap(&mut self.solids, &mut self.curved_solids);
        crate::scene::feet(self);
        for &(a, b, color) in rays {
            self.bar(
                a,
                b,
                if self.keyboard.is_some() {
                    0.0016
                } else {
                    0.005
                },
                color,
            );
        }
        std::mem::swap(&mut self.solids, &mut self.curved_solids);
    }
    pub fn quad(&mut self, [a, b, c, d]: [V; 4], color: C) {
        self.tri([a, b, c], color);
        self.tri([a, c, d], color);
    }
    /// Append solid triangles that only change with `key`. `emit` runs when
    /// `key` differs from the previous call for `slot`. Otherwise the
    /// vertices it produced then are appended again unchanged.
    pub fn cached_solids(&mut self, slot: usize, key: &[u32], emit: impl FnOnce(&mut Self)) {
        if let Some(Some((previous, vertices))) = self.cached.get(slot) {
            if previous.as_slice() == key {
                self.solids.extend_from_slice(vertices);
                return;
            }
        }
        let (start, letters) = (self.solids.len(), self.letters.len());
        emit(self);
        debug_assert_eq!(
            letters,
            self.letters.len(),
            "cached_solids caches solids only"
        );
        if self.cached.len() <= slot {
            self.cached.resize_with(slot + 1, || None);
        }
        self.cached[slot] = Some((key.to_vec(), self.solids[start..].to_vec()));
    }
    pub fn bar(&mut self, a: V, b: V, width: f32, color: C) {
        let v = b - a;
        let perp = if v.0.abs() + v.1.abs() < 0.0001 {
            V(1., 0., 0.)
        } else {
            V(-v.1, v.0, 0.).unit()
        };
        let d = perp * (width * 0.5);
        self.quad([a - d, b - d, b + d, a + d], color);
        if v.2.abs() > 0.001 {
            let d = v.cross(perp).unit() * (width * 0.5);
            self.quad([a - d, b - d, b + d, a + d], color)
        }
    }
    // Place a small instruction panel above the gaze during room calibration,
    // including when the main menu is behind the user or they look down.
    pub fn gaze_panel(&mut self, head: Pose, emit: impl FnOnce(&mut Self)) {
        let (solids, letters) = (self.solids.len(), self.letters.len());
        emit(self);
        let center = crate::scene::panel(600., 350., 0.);
        for v in self.solids[solids..]
            .iter_mut()
            .chain(&mut self.letters[letters..])
        {
            v.p = head.point(V(0., 0.32, -1.3) + (v.p - center) * 0.36);
        }
    }
    // Draw a free-standing editor panel in the same vertex streams as gameplay.
    pub fn world_panel(&mut self, map: impl Fn(V) -> V, emit: impl FnOnce(&mut Self)) {
        let (s, t) = (self.solids.len(), self.letters.len());
        emit(self);
        for v in self.solids[s..].iter_mut().chain(&mut self.letters[t..]) {
            v.p = map(v.p);
        }
    }
    /// Add world geometry after the menu has been wrapped.
    pub fn beyond_menu(&mut self, emit: impl FnOnce(&mut Self)) {
        std::mem::swap(&mut self.solids, &mut self.curved_solids);
        std::mem::swap(&mut self.letters, &mut self.curved_text);
        emit(self);
        std::mem::swap(&mut self.solids, &mut self.curved_solids);
        std::mem::swap(&mut self.letters, &mut self.curved_text);
    }
    pub fn menu_clock(&mut self, top: f32) {
        let curved = self.menu.is_some();
        if curved {
            std::mem::swap(&mut self.letters, &mut self.curved_text);
        }
        crate::scene::hud::menu_clock(self, top);
        if curved {
            std::mem::swap(&mut self.letters, &mut self.curved_text);
        }
    }
    pub fn score_text(&mut self, f: impl FnOnce(&mut Self, f32, f32)) {
        self.font.score = true;
        f(self, self.font.score_ascent, self.font.score_center);
        self.font.score = false;
    }
    // Use the high resolution score glyphs for text that looks large.
    pub fn large_text(&mut self, on: bool, emit: impl FnOnce(&mut Self)) {
        let before = std::mem::replace(&mut self.font.large, on);
        emit(self);
        self.font.large = before;
    }
    pub fn text_transform(
        &mut self,
        origin: V,
        scale: [f32; 2],
        rotation: f32,
        slant: f32,
        emit: impl FnOnce(&mut Self),
    ) {
        let start = self.letters.len();
        emit(self);
        let (sin, cos) = rotation.sin_cos();
        for glyph in &mut self.letters[start..] {
            let delta = glyph.p - origin;
            let x = (delta.0 + delta.1 * slant) * scale[0];
            let y = delta.1 * scale[1];
            glyph.p = origin + V(cos * x - sin * y, sin * x + cos * y, delta.2);
        }
    }
    pub fn measure(&mut self, text: &str, h: f32) -> f32 {
        text.chars().map(|ch| self.font.get(ch).w * h).sum()
    }
    pub fn text(&mut self, p: V, h: f32, c: C, s: &str, width: f32) {
        let mut x = p.0;
        for ch in s.chars() {
            let g = self.font.sharp(ch);
            if x + g.w * h > p.0 + width {
                break;
            }
            if ch != ' ' {
                // Quad corners sit on the centers of the cell's outer texels.
                let em = 44. * g.scale;
                let last = 64. * g.scale - 1.;
                let l = x - h * (2. * g.scale - 0.5) / em;
                let r = l + h * last / em;
                let top = p.1 + h * (0.235 + 0.5 / 44. - 0.5 / em);
                let b = top - h * last / em;
                let f = |x, y, u: f32, v: f32| Vertex {
                    p: V(x, y, p.2),
                    c,
                    uv: [
                        g.u + (u + 0.5) / TEX as f32,
                        g.v + (v + 0.5) / TEX_HEIGHT as f32,
                    ],
                };
                let a = f(l, top, 0., 0.);
                let b1 = f(l, b, 0., last);
                let d = f(r, top, last, 0.);
                let e = f(r, b, last, last);
                self.letters.extend_from_slice(&[a, b1, e, a, e, d]);
            }
            x += g.w * h;
        }
    }
    // Clip just the glyph quads emitted by a scrolling row. This happens in
    // menu space, before the text is projected for either eye.
    /// Draw a list row and cut everything past the two edges.
    pub fn band(&mut self, top: f32, bottom: f32, row: impl FnOnce(&mut Self)) {
        let first = self.solids.len();
        self.text_band(top, bottom, row);
        let high = crate::scene::panel(0., top, 0.).1;
        let low = crate::scene::panel(0., bottom, 0.).1;
        for tri in self.solids.split_off(first).chunks_exact(3) {
            let shape = cut(&cut(tri, high, 1.), low, -1.);
            for i in 2..shape.len() {
                self.solids.extend([shape[0], shape[i - 1], shape[i]]);
            }
        }
    }
    pub fn text_band(&mut self, top: f32, bottom: f32, row: impl FnOnce(&mut Self)) {
        let first = self.letters.len();
        row(self);
        let high = crate::scene::panel(0., top, 0.).1;
        let low = crate::scene::panel(0., bottom, 0.).1;
        for quad in self.letters[first..].chunks_exact_mut(6) {
            let scale = (quad[1].uv[1] - quad[0].uv[1]) / (quad[1].p.1 - quad[0].p.1);
            for v in quad {
                let y = v.p.1.clamp(low, high);
                v.uv[1] += (y - v.p.1) * scale;
                v.p.1 = y;
            }
        }
    }
    // Solids and glyphs use separate draw passes. Lift both together over
    // the underlying text and covers, below the pointer.
    pub fn menu_overlay(&mut self, emit: impl FnOnce(&mut Self)) {
        let (solid, text) = (self.solids.len(), self.letters.len());
        emit(self);
        for v in self.solids[solid..]
            .iter_mut()
            .chain(&mut self.letters[text..])
        {
            v.p.2 += 0.022;
        }
    }
    pub fn blades(&mut self, poses: [Option<Pose>; 2]) {
        self.poses = poses;
    }
    /// Hand, pose and size of every saber in the scene.
    fn shown_sabers(&self) -> impl Iterator<Item = (usize, Pose, f32)> + '_ {
        let held = self.poses.iter().enumerate();
        held.filter_map(|(hand, pose)| Some((hand, (*pose)?, 1.)))
            .chain(self.hologram.map(|h| (1, h.saber, h.size)))
    }
    // Tests render to whatever framebuffer happens to be bound.
    #[cfg(test)]
    pub fn render(&self, eye: Pose, fov: [f32; 4], w: i32, h: i32) {
        self.render_to(eye, fov, w, h, msaa::Destination::Query)
    }
    /// Render one perspective view into `destination`, which must be bound.
    pub fn render_to(
        &self,
        eye: Pose,
        fov: [f32; 4],
        w: i32,
        h: i32,
        destination: msaa::Destination,
    ) {
        self.render_frame(eye, Projection::Perspective(fov), w, h, destination)
    }
    // The spectator and flat menu draw to the window.
    pub fn spectator(&self, eye: Pose, fov: [f32; 4], w: i32, h: i32) {
        self.render_frame(
            eye,
            Projection::Perspective(fov),
            w,
            h,
            msaa::Destination::Window,
        )
    }
    pub fn flat_menu(&self, half_height: f32, w: i32, h: i32) {
        let eye = Pose {
            p: V(0., 1.5, 0.),
            ..Pose::default()
        };
        self.render_frame(
            eye,
            Projection::FlatMenu(half_height),
            w,
            h,
            msaa::Destination::Window,
        )
    }
    fn render_frame(
        &self,
        eye: Pose,
        projection: Projection,
        w: i32,
        h: i32,
        destination: msaa::Destination,
    ) {
        let menu = self.menu;
        unsafe {
            self.msaa
                .borrow_mut()
                .begin(self.samples, w, h, destination);
            glViewport(0, 0, w, h);
            glClearColor(0.006, 0.010, 0.018, 1.);
            glClear(0x4100);
            glMatrixMode(0x1701);
            glLoadIdentity();
            match projection {
                Projection::Perspective(fov) => {
                    let [l, r, b, t] = fov.map(|x| x.tan() as f64 * 0.035);
                    glFrustum(l, r, b, t, 0.035, 160.);
                }
                Projection::FlatMenu(height) => {
                    // Depth orders text, buttons and artwork without pushing
                    // them away from their mouse targets near the edges.
                    let y = height as f64;
                    let x = y * w as f64 / h as f64;
                    glOrtho(-x, x, -y, y, 0.035, 160.);
                }
            }
            glMatrixMode(0x1700);
            glLoadMatrixf(eye.inverse().matrix().as_ptr());
            glEnable(0xb71);
            glEnable(0xbe2);
            glBlendFunc(0x302, 0x303);
            glDisable(0xde1);
            glEnableClientState(0x8074);
            glEnableClientState(0x8076);
            let mut vertex_buffer = self.vertex_buffer.borrow_mut();
            if let Some(vb) = vertex_buffer.as_ref() {
                vb.read(3);
            } else {
                point_at(self.sabers.as_ptr().cast());
            }
            for (hand, pose, size) in self.shown_sabers() {
                let mut matrix = pose.matrix();
                for v in &mut matrix[..12] {
                    *v *= size;
                }
                let [from, to] = [0, 1].map(|end| self.saber_parts[hand + end] as i32);
                glPushMatrix();
                glMultMatrixf(matrix.as_ptr());
                glDrawArrays(4, from, to - from);
                glPopMatrix();
            }
            if !self.images.is_empty() {
                glEnable(0xde1);
                glColor3f(1., 1., 1.);
                for picture in &self.images {
                    let quad = picture.quad;
                    let [w, h] = picture.size;
                    let [top, bottom] = picture.part;
                    let wide = (quad[1].0 - quad[0].0).abs();
                    let mut last = None;
                    glBindTexture(0xde1, picture.texture);
                    glBegin(8); // GL_QUAD_STRIP
                    for (x, inset) in rounded(w, picture.radius) {
                        let [high, low] =
                            [inset / h, 1. - inset / h].map(|t| t.max(top).min(bottom));
                        let next = [x / w, high, low];
                        let from: [f32; 3] = last.unwrap_or(next);
                        // The curved menu needs short pieces.
                        let pieces = if menu.is_some() {
                            ((next[0] - from[0]) * wide / 0.082).ceil().max(1.) as usize
                        } else {
                            1
                        };
                        for step in 1..=pieces {
                            let k = step as f32 / pieces as f32;
                            let [u, high, low] =
                                std::array::from_fn(|i| from[i] + (next[i] - from[i]) * k);
                            for t in [high, low] {
                                let v = quad[0].mix(quad[1], u).mix(quad[3].mix(quad[2], u), t);
                                let v = menu.map_or(v, |s| s.curved(v));
                                glTexCoord2f(u, t);
                                glVertex3f(v.0, v.1, v.2);
                            }
                        }
                        last = Some(next);
                    }
                    glEnd();
                }
                glDisable(0xde1);
            }
            let (solid, text) = if menu.is_some() {
                (&self.curved_solids, &self.curved_text)
            } else {
                (&self.solids, &self.letters)
            };
            let passes = [solid, &self.dots, &self.wall_faces, &self.additive, text];
            if let Some(vb) = vertex_buffer.as_mut() {
                vb.fill(passes, menu.map(|_| &self.wrapped));
                vb.read(0);
            }
            for (i, buf) in passes.into_iter().enumerate() {
                if i == 1 {
                    self.notes.draw(eye.p);
                }
                if buf.is_empty() {
                    continue;
                }
                if (1..=3).contains(&i) {
                    glDepthMask(0);
                    if i == 2 {
                        glEnable(0xb44); // GL_CULL_FACE (back)
                        glBlendFunc(0x302, 0x303);
                    } else {
                        glBlendFunc(1, if i == 1 { 0x303 } else { 1 });
                    }
                }
                if i == 4 {
                    glEnable(0xde1);
                    glBindTexture(0xde1, self.font.tex);
                    glEnableClientState(0x8078);
                    glEnable(0xbc0);
                    glAlphaFunc(0x204, 0.03);
                }
                if let Some(vb) = vertex_buffer.as_ref() {
                    vb.draw(i, buf.len());
                } else {
                    point_at(buf.as_ptr().cast());
                    glDrawArrays(4, 0, buf.len() as i32);
                }
                if i == 2 {
                    glDisable(0xb44);
                }
                if (1..=3).contains(&i) {
                    glDepthMask(1);
                    glBlendFunc(0x302, 0x303);
                }
            }
            for i in [0x8074, 0x8076, 0x8078] {
                glDisableClientState(i)
            }
            if let Some(vb) = vertex_buffer.as_ref() {
                (vb.bind)(ARRAY_BUFFER, 0);
            }
            drop(vertex_buffer);
            glDisable(0xbc0);
            glDisable(0xde1);
            // A small additive fringe across the blade in this eye's view.
            // Depth-test it against the grip, rings and nearer scene geometry.
            if self.halo.iter().any(Option::is_some) {
                glDepthMask(0);
                glBlendFunc(1, 1);
                for (hand, pose, size) in self.shown_sabers() {
                    let Some((a, b, r, c)) = self.halo[hand] else {
                        continue;
                    };
                    let (a, b) = (pose.point(a * size), pose.point(b * size));
                    let side = (b - a).cross(eye.p - a).unit() * (r * size);
                    glBegin(8);
                    for (width, scale) in
                        [(-4., 0.), (-1.8, 0.08), (0., 0.72), (1.8, 0.08), (4., 0.)]
                    {
                        glColor3f(c[0] * scale, c[1] * scale, c[2] * scale);
                        for v in [a + side * width, b + side * width] {
                            glVertex3f(v.0, v.1, v.2);
                        }
                    }
                    glEnd();
                }
                glBlendFunc(0x302, 0x303);
                glDepthMask(1);
            }
            self.msaa.borrow_mut().finish();
        }
    }
}
impl Drop for Draw {
    fn drop(&mut self) {
        for (texture, _, _) in &self.textures {
            unsafe {
                glDeleteTextures(1, texture);
            }
        }
    }
}
/// The saber drawn when no model is loaded. It has a low-poly anodized grip
/// and a tapered, faceted light blade.
fn default_saber(style: &crate::saber_settings::SaberSettings, color: C, out: &mut Vec<Vertex>) {
    let ring = |z: f32, r: f32| {
        std::array::from_fn::<_, 10, _>(|j| {
            let (sin, cos) = (j as f32 * std::f32::consts::TAU / 10.).sin_cos();
            let v = style.transform(V(r * cos, r * sin, z));
            V(v.0, v.1, -v.2)
        })
    };
    let steel = [0.39, 0.47, 0.57, 1.];
    let graphite = [0.082, 0.11, 0.15, 1.];
    let mut prev = ring(-0.18, 0.);
    for (z, r, tint) in [
        (-0.18, 0.017, steel),
        (-0.173, 0.021, steel),
        (-0.167, 0.021, color),
        (-0.16, 0.018, graphite),
        (-0.054, 0.018, graphite),
        (-0.046, 0.023, steel),
        (-0.038, 0.023, color),
        (-0.025, 0.021, graphite),
        (-0.016, 0.034, steel),
        (-0.011, 0.034, color),
        (-0.005, 0.022, graphite),
        (0., 0.012, steel),
        (0.975, 0.009, color),
        (1., 0., color),
    ] {
        let next = ring(z, r);
        for j in 0..10 {
            let k = (j + 1) % 10;
            let shade = [1., 0.92, 0.78, 0.65, 0.72, 0.9, 1., 0.85, 0.65, 0.8][j];
            let [r, g, b] = [0, 1, 2].map(|i| tint[i] * shade);
            out.extend(
                [prev[j], prev[k], next[k], prev[j], next[k], next[j]].map(|p| Vertex {
                    p,
                    c: [r, g, b, 1.],
                    uv: [0.; 2],
                }),
            );
        }
        prev = next;
    }
}
