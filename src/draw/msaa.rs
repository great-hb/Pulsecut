//! Optional multisample rendering targets for the legacy OpenGL renderer.
//!
//! Call `begin` before drawing and `finish` after drawing. If the current
//! context cannot provide a matching, complete multisample target, both calls
//! safely leave rendering on the caller's framebuffer.

use std::{
    ffi::{c_char, c_void, CStr},
    mem::transmute_copy,
};
use winapi::um::wingdi::wglGetProcAddress;

const GL_FRAMEBUFFER: u32 = 0x8D40;
const GL_READ_FRAMEBUFFER: u32 = 0x8CA8;
const GL_DRAW_FRAMEBUFFER: u32 = 0x8CA9;
const GL_DRAW_FRAMEBUFFER_BINDING: u32 = 0x8CA6;
const GL_READ_FRAMEBUFFER_BINDING: u32 = 0x8CAA;
const GL_RENDERBUFFER: u32 = 0x8D41;
const GL_RENDERBUFFER_BINDING: u32 = 0x8CA7;
const GL_FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;
const GL_COLOR_ATTACHMENT0: u32 = 0x8CE0;
const GL_DEPTH_ATTACHMENT: u32 = 0x8D00;
const GL_FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING: u32 = 0x8210;
const GL_SRGB: i32 = 0x8C40;
const GL_LINEAR: i32 = 0x2601;
const GL_SRGB8_ALPHA8: u32 = 0x8C43;
const GL_RGBA8: u32 = 0x8058;
const GL_DEPTH_COMPONENT24: u32 = 0x81A6;
const GL_MAX_SAMPLES: u32 = 0x8D57;
const GL_BACK_LEFT: u32 = 0x0402;
const GL_COLOR_BUFFER_BIT: u32 = 0x00004000;
const GL_NEAREST: u32 = 0x2600;
const GL_SCISSOR_TEST: u32 = 0x0C11;
const GL_VERSION: u32 = 0x1F02;
const GL_EXTENSIONS: u32 = 0x1F03;

#[link(name = "opengl32")]
extern "system" {
    fn glGetIntegerv(pname: u32, data: *mut i32);
    fn glGetString(name: u32) -> *const i8;
    fn glIsEnabled(cap: u32) -> u8;
    fn glEnable(cap: u32);
    fn glDisable(cap: u32);
}

type BindFramebuffer = unsafe extern "system" fn(u32, u32);
type GenFramebuffers = unsafe extern "system" fn(i32, *mut u32);
type DeleteFramebuffers = unsafe extern "system" fn(i32, *const u32);
type CheckFramebufferStatus = unsafe extern "system" fn(u32) -> u32;
type GetFramebufferAttachmentParameteriv = unsafe extern "system" fn(u32, u32, u32, *mut i32);
type GenRenderbuffers = unsafe extern "system" fn(i32, *mut u32);
type DeleteRenderbuffers = unsafe extern "system" fn(i32, *const u32);
type BindRenderbuffer = unsafe extern "system" fn(u32, u32);
type RenderbufferStorageMultisample = unsafe extern "system" fn(u32, i32, u32, i32, i32);
type FramebufferRenderbuffer = unsafe extern "system" fn(u32, u32, u32, u32);
type BlitFramebuffer = unsafe extern "system" fn(i32, i32, i32, i32, i32, i32, i32, i32, u32, u32);

#[derive(Clone, Copy)]
struct Gl {
    bind_framebuffer: BindFramebuffer,
    gen_framebuffers: GenFramebuffers,
    delete_framebuffers: DeleteFramebuffers,
    check_framebuffer_status: CheckFramebufferStatus,
    get_framebuffer_attachment_parameteriv: GetFramebufferAttachmentParameteriv,
    gen_renderbuffers: GenRenderbuffers,
    delete_renderbuffers: DeleteRenderbuffers,
    bind_renderbuffer: BindRenderbuffer,
    renderbuffer_storage_multisample: RenderbufferStorageMultisample,
    framebuffer_renderbuffer: FramebufferRenderbuffer,
    blit_framebuffer: BlitFramebuffer,
    color_encoding_query: bool,
    max_samples: i32,
}

#[derive(Clone, Copy)]
struct Target {
    context: usize,
    framebuffer: u32,
    color: u32,
    depth: u32,
    width: i32,
    height: i32,
    samples: i32,
    format: u32,
    last_used: u64,
}

#[derive(Clone, Copy)]
struct Active {
    context: usize,
    target: usize,
    previous_draw: u32,
    previous_read: u32,
    // Whether the caller's scissor state is unknown and must be queried.
    query_scissor: bool,
}

const CACHE_SIZE: usize = 4;

/// The framebuffer bound when `Msaa::begin` is called.
///
/// Describing it lets `begin` and `finish` skip OpenGL state queries. Each
/// query waits until a threaded driver has processed every queued command,
/// which can cost more than drawing the frame. The described variants also
/// promise that the scissor test is disabled, as it always is in this renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    /// Unknown. Query the bound framebuffers, their color encoding and the
    /// scissor test. Only tests render without naming the destination.
    #[cfg_attr(not(test), allow(dead_code))]
    Query,
    /// The window's default framebuffer, bound for drawing and reading.
    Window,
    /// A framebuffer object bound for drawing and reading. `srgb` describes
    /// the encoding of its first color attachment.
    Framebuffer { id: u32, srgb: bool },
}

/// Reusable multisample framebuffer targets. The cache retains up to four
/// size/format/sample combinations so XR and desktop spectator rendering can
/// alternate without reallocating their targets every frame.
pub struct Msaa {
    gl: Option<Gl>,
    context: Option<usize>,
    targets: [Option<Target>; CACHE_SIZE],
    active: Option<Active>,
    clock: u64,
    // Color format of the window's default framebuffer, per context.
    window_format: Option<(usize, u32)>,
}

impl Default for Msaa {
    fn default() -> Self {
        Self {
            gl: None,
            context: None,
            targets: [None; CACHE_SIZE],
            active: None,
            clock: 0,
            window_format: None,
        }
    }
}

impl Msaa {
    /// Begin rendering to a cached multisample target.
    ///
    /// `samples` supports 0 (disabled), 2, 4, and 8. Invalid dimensions,
    /// unsupported sample counts, missing GL entry points, and incomplete
    /// targets all fall back to the currently bound draw framebuffer.
    pub fn begin(&mut self, samples: u8, w: i32, h: i32, destination: Destination) {
        self.finish();

        // Discard the previous quality level immediately. At headset
        // resolutions each cached target can hold hundreds of MB.
        if let (Some(gl), Some(context)) = (self.gl, self.context) {
            if self
                .targets
                .iter()
                .flatten()
                .any(|t| t.samples != samples as i32)
                && unsafe { winapi::um::wingdi::wglGetCurrentContext() as usize } == context
            {
                for slot in &mut self.targets {
                    if let Some(t) = slot.take().filter(|t| t.context == context) {
                        unsafe { Self::delete_target(gl, t) };
                    }
                }
            }
        }
        if !matches!(samples, 2 | 4 | 8) || w <= 0 || h <= 0 {
            return;
        }

        let context = unsafe { winapi::um::wingdi::wglGetCurrentContext() as usize };
        if context == 0 {
            return;
        }
        if self.context != Some(context) || self.gl.is_none() {
            self.context = Some(context);
            self.gl = unsafe { Gl::load() };
        }
        let Some(gl) = self.gl else {
            return;
        };
        if !gl.color_encoding_query {
            return;
        }
        if gl.max_samples < samples as i32 {
            return;
        }

        let (previous_draw, previous_read, format) = match destination {
            Destination::Framebuffer { id, srgb } => {
                (id, id, if srgb { GL_SRGB8_ALPHA8 } else { GL_RGBA8 })
            }
            Destination::Window => {
                let format = match self.window_format {
                    Some((known, format)) if known == context => format,
                    _ => {
                        let Some(format) = (unsafe { Self::color_format(gl, 0) }) else {
                            return;
                        };
                        self.window_format = Some((context, format));
                        format
                    }
                };
                (0, 0, format)
            }
            Destination::Query => {
                let mut previous_draw = 0;
                let mut previous_read = 0;
                unsafe {
                    glGetIntegerv(GL_DRAW_FRAMEBUFFER_BINDING, &mut previous_draw);
                    glGetIntegerv(GL_READ_FRAMEBUFFER_BINDING, &mut previous_read);
                }
                let Some(format) = (unsafe { Self::color_format(gl, previous_draw as u32) }) else {
                    return;
                };
                (previous_draw as u32, previous_read as u32, format)
            }
        };

        let key = (context, w, h, samples as i32, format);
        let index = if let Some(index) = self.targets.iter().position(|target| {
            target.is_some_and(|target| {
                (
                    target.context,
                    target.width,
                    target.height,
                    target.samples,
                    target.format,
                ) == key
            })
        }) {
            index
        } else {
            let Some(target) =
                (unsafe { Self::create_target(gl, context, w, h, samples as i32, format) })
            else {
                return;
            };
            let slot = self.targets.iter().position(Option::is_none).or_else(|| {
                self.targets
                    .iter()
                    .enumerate()
                    .filter_map(|(index, target)| {
                        target
                            .filter(|target| target.context == context)
                            .map(|target| (index, target.last_used))
                    })
                    .min_by_key(|(_, last_used)| *last_used)
                    .map(|(index, _)| index)
            });
            let Some(index) = slot else {
                unsafe { Self::delete_target(gl, target) };
                return;
            };
            if let Some(old) = self.targets[index] {
                unsafe { Self::delete_target(gl, old) };
            }
            self.targets[index] = Some(target);
            index
        };

        self.clock = self.clock.wrapping_add(1);
        if let Some(target) = self.targets[index].as_mut() {
            target.last_used = self.clock;
            unsafe {
                (gl.bind_framebuffer)(GL_DRAW_FRAMEBUFFER, target.framebuffer);
            }
            self.active = Some(Active {
                context,
                target: index,
                previous_draw,
                previous_read,
                query_scissor: destination == Destination::Query,
            });
        }
    }

    /// Target format matching the color encoding of the bound draw
    /// framebuffer, named `draw_framebuffer`.
    unsafe fn color_format(gl: Gl, draw_framebuffer: u32) -> Option<u32> {
        let attachment = if draw_framebuffer == 0 {
            GL_BACK_LEFT
        } else {
            GL_COLOR_ATTACHMENT0
        };
        let mut encoding = 0;
        (gl.get_framebuffer_attachment_parameteriv)(
            GL_DRAW_FRAMEBUFFER,
            attachment,
            GL_FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING,
            &mut encoding,
        );
        match encoding {
            GL_SRGB => Some(GL_SRGB8_ALPHA8),
            GL_LINEAR => Some(GL_RGBA8),
            _ => None,
        }
    }

    /// Resolve the multisample color buffer to the framebuffer that was bound
    /// when `begin` was called, then restore the caller's framebuffer bindings.
    pub fn finish(&mut self) {
        let Some(active) = self.active.take() else {
            return;
        };
        let current_context = unsafe { winapi::um::wingdi::wglGetCurrentContext() as usize };
        if current_context != active.context {
            return;
        }
        let (Some(gl), Some(target)) = (self.gl, self.targets[active.target]) else {
            return;
        };

        let scissor_enabled = active.query_scissor && unsafe { glIsEnabled(GL_SCISSOR_TEST) != 0 };
        unsafe {
            if scissor_enabled {
                glDisable(GL_SCISSOR_TEST);
            }
            (gl.bind_framebuffer)(GL_READ_FRAMEBUFFER, target.framebuffer);
            (gl.bind_framebuffer)(GL_DRAW_FRAMEBUFFER, active.previous_draw);
            (gl.blit_framebuffer)(
                0,
                0,
                target.width,
                target.height,
                0,
                0,
                target.width,
                target.height,
                GL_COLOR_BUFFER_BIT,
                GL_NEAREST,
            );
            (gl.bind_framebuffer)(GL_READ_FRAMEBUFFER, active.previous_read);
            (gl.bind_framebuffer)(GL_DRAW_FRAMEBUFFER, active.previous_draw);
            if scissor_enabled {
                glEnable(GL_SCISSOR_TEST);
            }
        }
    }

    unsafe fn create_target(
        gl: Gl,
        context: usize,
        width: i32,
        height: i32,
        samples: i32,
        format: u32,
    ) -> Option<Target> {
        let mut previous_draw = 0;
        let mut previous_read = 0;
        let mut previous_renderbuffer = 0;
        glGetIntegerv(GL_DRAW_FRAMEBUFFER_BINDING, &mut previous_draw);
        glGetIntegerv(GL_READ_FRAMEBUFFER_BINDING, &mut previous_read);
        glGetIntegerv(GL_RENDERBUFFER_BINDING, &mut previous_renderbuffer);

        let mut target = Target {
            context,
            framebuffer: 0,
            color: 0,
            depth: 0,
            width,
            height,
            samples,
            format,
            last_used: 0,
        };
        (gl.gen_framebuffers)(1, &mut target.framebuffer);
        (gl.gen_renderbuffers)(1, &mut target.color);
        (gl.gen_renderbuffers)(1, &mut target.depth);
        if target.framebuffer != 0 && target.color != 0 && target.depth != 0 {
            (gl.bind_framebuffer)(GL_FRAMEBUFFER, target.framebuffer);

            (gl.bind_renderbuffer)(GL_RENDERBUFFER, target.color);
            (gl.renderbuffer_storage_multisample)(GL_RENDERBUFFER, samples, format, width, height);
            (gl.framebuffer_renderbuffer)(
                GL_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_RENDERBUFFER,
                target.color,
            );

            (gl.bind_renderbuffer)(GL_RENDERBUFFER, target.depth);
            (gl.renderbuffer_storage_multisample)(
                GL_RENDERBUFFER,
                samples,
                GL_DEPTH_COMPONENT24,
                width,
                height,
            );
            (gl.framebuffer_renderbuffer)(
                GL_FRAMEBUFFER,
                GL_DEPTH_ATTACHMENT,
                GL_RENDERBUFFER,
                target.depth,
            );
        }
        let complete = target.framebuffer != 0
            && target.color != 0
            && target.depth != 0
            && (gl.check_framebuffer_status)(GL_FRAMEBUFFER) == GL_FRAMEBUFFER_COMPLETE;

        (gl.bind_framebuffer)(GL_READ_FRAMEBUFFER, previous_read as u32);
        (gl.bind_framebuffer)(GL_DRAW_FRAMEBUFFER, previous_draw as u32);
        (gl.bind_renderbuffer)(GL_RENDERBUFFER, previous_renderbuffer as u32);

        if complete {
            Some(target)
        } else {
            Self::delete_target(gl, target);
            None
        }
    }

    unsafe fn delete_target(gl: Gl, target: Target) {
        if target.framebuffer != 0 {
            (gl.delete_framebuffers)(1, &target.framebuffer);
        }
        if target.color != 0 {
            (gl.delete_renderbuffers)(1, &target.color);
        }
        if target.depth != 0 {
            (gl.delete_renderbuffers)(1, &target.depth);
        }
    }
}

impl Gl {
    unsafe fn load() -> Option<Self> {
        Some(Self {
            bind_framebuffer: load_proc(&[b"glBindFramebuffer\0", b"glBindFramebufferEXT\0"])?,
            gen_framebuffers: load_proc(&[b"glGenFramebuffers\0", b"glGenFramebuffersEXT\0"])?,
            delete_framebuffers: load_proc(&[
                b"glDeleteFramebuffers\0",
                b"glDeleteFramebuffersEXT\0",
            ])?,
            check_framebuffer_status: load_proc(&[
                b"glCheckFramebufferStatus\0",
                b"glCheckFramebufferStatusEXT\0",
            ])?,
            get_framebuffer_attachment_parameteriv: load_proc(&[
                b"glGetFramebufferAttachmentParameteriv\0",
                b"glGetFramebufferAttachmentParameterivEXT\0",
            ])?,
            gen_renderbuffers: load_proc(&[b"glGenRenderbuffers\0", b"glGenRenderbuffersEXT\0"])?,
            delete_renderbuffers: load_proc(&[
                b"glDeleteRenderbuffers\0",
                b"glDeleteRenderbuffersEXT\0",
            ])?,
            bind_renderbuffer: load_proc(&[b"glBindRenderbuffer\0", b"glBindRenderbufferEXT\0"])?,
            renderbuffer_storage_multisample: load_proc(&[
                b"glRenderbufferStorageMultisample\0",
                b"glRenderbufferStorageMultisampleEXT\0",
            ])?,
            framebuffer_renderbuffer: load_proc(&[
                b"glFramebufferRenderbuffer\0",
                b"glFramebufferRenderbufferEXT\0",
            ])?,
            blit_framebuffer: load_proc(&[b"glBlitFramebuffer\0", b"glBlitFramebufferEXT\0"])?,
            color_encoding_query: supports_color_encoding_query(),
            max_samples: {
                // Constant for the context, which is current while loading.
                let mut max = 0;
                glGetIntegerv(GL_MAX_SAMPLES, &mut max);
                max
            },
        })
    }
}

pub(super) unsafe fn load_proc<T: Copy>(names: &[&[u8]]) -> Option<T> {
    for name in names {
        let pointer = wglGetProcAddress(name.as_ptr().cast::<c_char>()) as *const c_void;
        if !pointer.is_null() && (pointer as usize) > 3 && pointer as isize != -1 {
            return Some(transmute_copy(&pointer));
        }
    }
    None
}

unsafe fn supports_color_encoding_query() -> bool {
    let version = glGetString(GL_VERSION);
    if version.is_null() {
        return false;
    }
    let version = CStr::from_ptr(version.cast::<c_char>()).to_bytes();
    let Some(dot) = version.iter().position(|byte| *byte == b'.') else {
        return false;
    };
    let major = version[..dot]
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .fold(0u32, |value, byte| value * 10 + (*byte - b'0') as u32);
    if major >= 3 {
        return true;
    }

    let extensions = glGetString(GL_EXTENSIONS);
    if extensions.is_null() {
        return false;
    }
    CStr::from_ptr(extensions.cast::<c_char>())
        .to_bytes()
        .split(|byte| byte.is_ascii_whitespace())
        .any(|extension| {
            extension == b"GL_EXT_framebuffer_sRGB" || extension == b"GL_ARB_framebuffer_sRGB"
        })
}

impl Drop for Msaa {
    fn drop(&mut self) {
        let Some(context) = self.context else {
            return;
        };
        let current_context = unsafe { winapi::um::wingdi::wglGetCurrentContext() as usize };
        if context != current_context {
            return;
        }
        let Some(gl) = self.gl else {
            return;
        };
        for target in self.targets.iter().flatten().copied() {
            if target.context == context {
                unsafe { Self::delete_target(gl, target) };
            }
        }
    }
}

type GenQueries = unsafe extern "system" fn(i32, *mut u32);
type DeleteQueries = unsafe extern "system" fn(i32, *const u32);
type BeginQuery = unsafe extern "system" fn(u32, u32);
type EndQuery = unsafe extern "system" fn(u32);
type GetQueryObjectui64v = unsafe extern "system" fn(u32, u32, *mut u64);
const GL_TIME_ELAPSED: u32 = 0x88BF;
const GL_QUERY_RESULT: u32 = 0x8866;
const QUERIES: usize = 4;

/// Two headset-sized offscreen eyes plus a ring of GPU timer queries.
/// `--benchmark` renders through these so its numbers include the stereo
/// cost of a headset frame and the GPU time, which wall time alone hides.
pub(crate) struct StereoBench {
    gl: Gl,
    context: usize,
    eyes: [Target; 2],
    queries: [u32; QUERIES],
    pending: [bool; QUERIES],
    next: usize,
    active: bool,
    delete_queries: DeleteQueries,
    begin_query: BeginQuery,
    end_query: EndQuery,
    query_result: GetQueryObjectui64v,
    gpu_ns: u64,
    frames: u32,
}

impl StereoBench {
    pub(crate) fn new(width: i32, height: i32) -> Option<Self> {
        unsafe {
            let gl = Gl::load()?;
            let context = winapi::um::wingdi::wglGetCurrentContext() as usize;
            let gen_queries: GenQueries = load_proc(&[b"glGenQueries\0"])?;
            let delete_queries: DeleteQueries = load_proc(&[b"glDeleteQueries\0"])?;
            let begin_query: BeginQuery = load_proc(&[b"glBeginQuery\0"])?;
            let end_query: EndQuery = load_proc(&[b"glEndQuery\0"])?;
            let query_result: GetQueryObjectui64v = load_proc(&[b"glGetQueryObjectui64v\0"])?;
            let left = Msaa::create_target(gl, context, width, height, 0, GL_SRGB8_ALPHA8)?;
            let Some(right) = Msaa::create_target(gl, context, width, height, 0, GL_SRGB8_ALPHA8)
            else {
                Msaa::delete_target(gl, left);
                return None;
            };
            let mut queries = [0; QUERIES];
            gen_queries(QUERIES as i32, queries.as_mut_ptr());
            Some(Self {
                gl,
                context,
                eyes: [left, right],
                queries,
                pending: [false; QUERIES],
                next: 0,
                active: false,
                delete_queries,
                begin_query,
                end_query,
                query_result,
                gpu_ns: 0,
                frames: 0,
            })
        }
    }

    fn collect(&mut self, slot: usize) {
        if self.pending[slot] {
            let mut ns = 0;
            unsafe { (self.query_result)(self.queries[slot], GL_QUERY_RESULT, &mut ns) };
            self.gpu_ns += ns;
            self.frames += 1;
            self.pending[slot] = false;
        }
    }

    /// Start timing a frame on the GPU. Results are read several frames
    /// later so the CPU never waits on the query.
    pub(crate) fn begin_frame(&mut self) {
        let slot = self.next % QUERIES;
        self.collect(slot);
        unsafe { (self.begin_query)(GL_TIME_ELAPSED, self.queries[slot]) };
        self.active = true;
    }

    pub(crate) fn end_frame(&mut self) {
        if self.active {
            unsafe {
                (self.end_query)(GL_TIME_ELAPSED);
                // Nothing is presented here, so submit the frame explicitly.
                super::glFlush();
            }
            self.pending[self.next % QUERIES] = true;
            self.next += 1;
            self.active = false;
        }
    }

    /// Wait for outstanding queries, then return the mean GPU milliseconds
    /// per frame since the last call and start a new measurement.
    pub(crate) fn take_gpu_ms(&mut self) -> f64 {
        for slot in 0..QUERIES {
            self.collect(slot);
        }
        let ms = self.gpu_ns as f64 / 1e6 / self.frames.max(1) as f64;
        (self.gpu_ns, self.frames) = (0, 0);
        ms
    }

    /// Bind one eye as the destination, the way the XR swapchain is bound.
    pub(crate) fn bind_eye(&self, eye: usize) {
        unsafe { (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, self.eyes[eye].framebuffer) };
    }

    pub(crate) fn unbind(&self) {
        unsafe { (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, 0) };
    }

    /// How `bind_eye` leaves the framebuffer bindings.
    pub(crate) fn destination(&self, eye: usize) -> Destination {
        Destination::Framebuffer {
            id: self.eyes[eye].framebuffer,
            srgb: self.eyes[eye].format == GL_SRGB8_ALPHA8,
        }
    }
}

impl Drop for StereoBench {
    fn drop(&mut self) {
        if unsafe { winapi::um::wingdi::wglGetCurrentContext() as usize } != self.context {
            return;
        }
        unsafe {
            self.take_gpu_ms();
            (self.delete_queries)(QUERIES as i32, self.queries.as_ptr());
            for eye in self.eyes {
                Msaa::delete_target(self.gl, eye);
            }
        }
    }
}

// Exercise the same non-default destination as an XR eye, including restoration
// of the read framebuffer and reuse of this frame's instances for a second eye.
#[cfg(test)]
pub(crate) fn check_stereo(draw: &mut super::Draw) {
    use crate::math::{Pose, V};
    let Some(gl) = (unsafe { Gl::load() }) else {
        return;
    };
    let mut max = 0;
    unsafe {
        glGetIntegerv(GL_MAX_SAMPLES, &mut max);
    }
    if max < 4 || !gl.color_encoding_query {
        return;
    }
    let old = draw.samples;
    let context = unsafe { winapi::um::wingdi::wglGetCurrentContext() as usize };
    unsafe {
        for format in [GL_SRGB8_ALPHA8, GL_RGBA8] {
            let eye = Msaa::create_target(gl, context, 480, 512, 0, format).unwrap();
            (gl.bind_framebuffer)(GL_DRAW_FRAMEBUFFER, eye.framebuffer);
            let frame = |draw: &mut super::Draw, samples, x| {
                draw.samples = samples;
                draw.render(
                    Pose {
                        p: V(x, 1.5, 0.),
                        ..Default::default()
                    },
                    [-0.8, 0.8, -0.8, 0.8],
                    480,
                    512,
                );
                let (mut d, mut r) = (0, 0);
                glGetIntegerv(GL_DRAW_FRAMEBUFFER_BINDING, &mut d);
                glGetIntegerv(GL_READ_FRAMEBUFFER_BINDING, &mut r);
                assert_eq!((d as u32, r), (eye.framebuffer, 0));
                let mut pixels = vec![0u8; 480 * 512 * 4];
                (gl.bind_framebuffer)(GL_READ_FRAMEBUFFER, eye.framebuffer);
                super::glReadPixels(0, 0, 480, 512, 0x1908, 0x1401, pixels.as_mut_ptr());
                (gl.bind_framebuffer)(GL_READ_FRAMEBUFFER, 0);
                assert!(pixels.chunks_exact(4).any(|p| p[0] > 80 || p[2] > 80));
                pixels
            };
            let single = frame(draw, 0, -0.032);
            let left = frame(draw, 4, -0.032);
            let right = frame(draw, 4, 0.032);
            assert!(left != single && left != right);
            assert!(frame(draw, 4, -0.032) == left);
            // The XR swapchain path names its framebuffer instead of querying
            // it, and must produce the same pixels and bindings.
            (gl.bind_framebuffer)(GL_FRAMEBUFFER, eye.framebuffer);
            draw.render_to(
                Pose {
                    p: V(-0.032, 1.5, 0.),
                    ..Default::default()
                },
                [-0.8, 0.8, -0.8, 0.8],
                480,
                512,
                Destination::Framebuffer {
                    id: eye.framebuffer,
                    srgb: format == GL_SRGB8_ALPHA8,
                },
            );
            let (mut d, mut r) = (0, 0);
            glGetIntegerv(GL_DRAW_FRAMEBUFFER_BINDING, &mut d);
            glGetIntegerv(GL_READ_FRAMEBUFFER_BINDING, &mut r);
            assert_eq!((d as u32, r as u32), (eye.framebuffer, eye.framebuffer));
            let mut named = vec![0u8; 480 * 512 * 4];
            super::glReadPixels(0, 0, 480, 512, 0x1908, 0x1401, named.as_mut_ptr());
            assert!(named == left);
            (gl.bind_framebuffer)(GL_FRAMEBUFFER, 0);
            Msaa::delete_target(gl, eye);
        }
    }
    draw.samples = old;
}
