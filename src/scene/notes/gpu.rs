//! Static indexed meshes plus a stream of transforms shared by both eyes and the mirror.
use super::*;
use std::{ffi::c_void, mem::size_of};
use winapi::um::wingdi::wglGetProcAddress;

pub(super) const DOT: usize = 2;
pub(super) const HALO: usize = 5;
const ACCURACY: usize = 6;
const PARTS: usize = 7;
const ARRAY: u32 = 0x8892;
const ELEMENT: u32 = 0x8893;
const VOLUME: u32 = 0x806F;
const TEXTURE0: u32 = 0x84C0;
const CUBE: u32 = 0x8513;
const SEAMLESS: u32 = 0x884F;
const FLOAT: u32 = 0x1406;
type Ptr = *const c_void;
type Instance = [[f32; 4]; 5];

macro_rules! entry_points {
    ($($name:ident ($($arg:ty),*) $(-> $ret:ty)?;)+) => {
        #[allow(non_snake_case)]
        struct Gl { $($name: unsafe extern "system" fn($($arg),*) $(-> $ret)?,)+ }
        impl Gl {
            unsafe fn load() -> Option<Self> {
                Some(Self { $($name: {
                    let p = wglGetProcAddress(concat!(stringify!($name), "\0").as_ptr().cast());
                    if (p as usize) <= 3 || p as usize == usize::MAX {return None}
                    std::mem::transmute::<_,unsafe extern "system" fn($($arg),*) $(-> $ret)?>(p)
                },)+ })
            }
        }
    }
}
entry_points! {
    glActiveTexture(u32);
    glTexImage3D(u32,i32,i32,i32,i32,i32,i32,u32,u32,Ptr);
    glGenVertexArrays(i32,*mut u32);
    glBindVertexArray(u32);
    glDeleteVertexArrays(i32,*const u32);
    glGenBuffers(i32,*mut u32);
    glBindBuffer(u32,u32);
    glDeleteBuffers(i32,*const u32);
    glBufferData(u32,isize,Ptr,u32);
    glEnableVertexAttribArray(u32);
    glVertexAttribPointer(u32,i32,u32,u8,i32,Ptr);
    glVertexAttribDivisor(u32,u32);
    glDrawElementsInstanced(u32,i32,u32,Ptr,i32);
    glCreateProgram()->u32;
    glUseProgram(u32);
    glCreateShader(u32)->u32;
    glShaderSource(u32,i32,*const *const u8,*const i32);
    glCompileShader(u32);
    glAttachShader(u32,u32);
    glLinkProgram(u32);
    glGetProgramiv(u32,u32,*mut i32);
    glGetProgramInfoLog(u32,i32,*mut i32,*mut u8);
    glGetShaderInfoLog(u32,i32,*mut i32,*mut u8);
    glDeleteProgram(u32);
    glDeleteShader(u32);
    glGetUniformLocation(u32,*const u8)->i32;
    glUniform3f(i32,f32,f32,f32);
    glUniform1i(i32,i32);
}
impl Gl {
    unsafe fn program(&self) -> Option<u32> {
        let program = (self.glCreateProgram)();
        if program == 0 {
            return None;
        }
        let mut shaders = [0; 2];
        for (slot, (kind, source)) in shaders.iter_mut().zip([
            (0x8B31, include_str!("note.vert")),
            (0x8B30, include_str!("note.frag")),
        ]) {
            *slot = (self.glCreateShader)(kind);
            (self.glShaderSource)(*slot, 1, &source.as_ptr(), &(source.len() as i32));
            (self.glCompileShader)(*slot);
            (self.glAttachShader)(program, *slot);
        }
        (self.glLinkProgram)(program);
        let mut linked = 0;
        (self.glGetProgramiv)(program, 0x8B82, &mut linked);
        if linked == 0 {
            for object in [shaders[0], shaders[1], program] {
                let log = if object == program {
                    self.glGetProgramInfoLog
                } else {
                    self.glGetShaderInfoLog
                };
                let mut bytes = [0; 1024];
                let mut n = 0;
                log(object, 1024, &mut n, bytes.as_mut_ptr());
                if n > 0 {
                    eprintln!(
                        "Note shader {}",
                        String::from_utf8_lossy(&bytes[..n as usize])
                    );
                }
            }
            (self.glDeleteProgram)(program);
        }
        for s in shaders {
            (self.glDeleteShader)(s);
        }
        (linked != 0).then_some(program)
    }

    unsafe fn buffer<T>(&self, target: u32, items: &[T], usage: u32) {
        (self.glBufferData)(
            target,
            std::mem::size_of_val(items) as isize,
            items.as_ptr().cast(),
            usage,
        );
    }
}

#[derive(Default)]
struct Part {
    vao: u32,
    buffers: [u32; 3],
    count: i32,
    instances: Vec<Instance>,
}

impl Part {
    unsafe fn init(&mut self, gl: &Gl, kind: usize, data: &MeshData) {
        let mut verts: Vec<[f32; 6]> = Vec::new();
        let idx: Vec<u16> = if kind == ACCURACY {
            for (u, v) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
                verts.push([0., 0., 0., u, v, 0.]);
            }
            vec![0, 1, 2, 0, 2, 3]
        } else if kind == DOT || kind == HALO {
            let (w, h, offset) = if kind == DOT {
                (0.5, 0.5, 0.)
            } else {
                (0.56, 0.28, 0.1036)
            };
            for (u, v) in [(0., 0.), (1., 0.), (1., 1.), (0., 1.)] {
                verts.push([(u - 0.5) * w, offset + (v - 0.5) * h, 0.2532, u, v, 0.]);
            }
            vec![0, 1, 2, 0, 2, 3]
        } else {
            for v in &data.meshes[kind] {
                let V(x, y, z) = match kind {
                    BODY | LINK => v.p * 0.01,
                    ARROW => v.p + V(0., 0.108, 0.2535),
                    _ => v.p,
                };
                verts.push([x, y, z, v.n.0, v.n.1, v.n.2]);
            }
            if kind == ARROW {
                (0..verts.len() as u16).collect()
            } else {
                data.indices[kind].iter().map(|&i| i as u16).collect()
            }
        };
        self.count = idx.len() as i32;
        (gl.glGenVertexArrays)(1, &mut self.vao);
        (gl.glBindVertexArray)(self.vao);
        (gl.glGenBuffers)(3, self.buffers.as_mut_ptr());
        (gl.glBindBuffer)(ELEMENT, self.buffers[0]);
        gl.buffer(ELEMENT, &idx, 0x88E4);
        (gl.glBindBuffer)(ARRAY, self.buffers[1]);
        gl.buffer(ARRAY, &verts, 0x88E4);
        for i in 0..2 {
            (gl.glEnableVertexAttribArray)(i);
            (gl.glVertexAttribPointer)(i, 3, FLOAT, 0, 24, (12 * i) as Ptr);
        }
        (gl.glBindBuffer)(ARRAY, self.buffers[2]);
        for i in 0..5 {
            (gl.glEnableVertexAttribArray)(i + 2);
            (gl.glVertexAttribPointer)(
                i + 2,
                4,
                FLOAT,
                0,
                size_of::<Instance>() as i32,
                (16 * i) as Ptr,
            );
            (gl.glVertexAttribDivisor)(i + 2, 1);
        }
        (gl.glBindVertexArray)(0);
        (gl.glBindBuffer)(ARRAY, 0);
    }
}

struct Pipeline {
    gl: Gl,
    cube: u32,
    noise_texture: u32,
    program: u32,
    eye: i32,
    part: i32,
}
impl Pipeline {
    unsafe fn new(parts: &mut [Part; PARTS]) -> Option<Self> {
        let gl = Gl::load()?;
        let program = gl.program()?;
        let eye = (gl.glGetUniformLocation)(program, b"eye\0".as_ptr());
        let part = (gl.glGetUniformLocation)(program, b"part\0".as_ptr());
        let data = data();
        let mut cube = 0;
        glGenTextures(1, &mut cube);
        glBindTexture(CUBE, cube);
        for wrap in [0x2802, 0x2803, 0x8072] {
            glTexParameteri(CUBE, wrap, 0x812F);
        }
        glTexParameteri(CUBE, 0x2801, 0x2703);
        glTexParameteri(CUBE, 0x2800, 0x2601);
        for (level, mip) in data.reflection.iter().enumerate() {
            let side = CUBE_SIDE >> level;
            for (face, pixels) in mip.chunks_exact(side * side).enumerate() {
                // R16F linear light. The source already contains a complete mip chain.
                glTexImage2D(
                    0x8515 + face as u32,
                    level as i32,
                    0x822D,
                    side as i32,
                    side as i32,
                    0,
                    0x1903,
                    FLOAT,
                    pixels.as_ptr().cast(),
                );
            }
        }
        glBindTexture(CUBE, 0);
        let mut noise_texture = 0;
        glGenTextures(1, &mut noise_texture);
        glBindTexture(VOLUME, noise_texture);
        for wrap in [0x2802, 0x2803, 0x8072] {
            glTexParameteri(VOLUME, wrap, 0x2901);
        }
        for filter in [0x2800, 0x2801] {
            glTexParameteri(VOLUME, filter, 0x2601);
        }
        // One linear R8 channel, no mip levels.
        let side = noise::SIDE as i32;
        (gl.glTexImage3D)(
            VOLUME,
            0,
            0x8229,
            side,
            side,
            side,
            0,
            0x1903,
            0x1401,
            noise::volume().as_ptr().cast(),
        );
        glBindTexture(VOLUME, 0);
        (gl.glUseProgram)(program);
        (gl.glUniform1i)(
            (gl.glGetUniformLocation)(program, b"noiseMap\0".as_ptr()),
            1,
        );
        (gl.glUseProgram)(0);
        for (kind, mesh) in parts.iter_mut().enumerate() {
            mesh.init(&gl, kind, data);
        }
        Some(Self {
            gl,
            cube,
            noise_texture,
            program,
            eye,
            part,
        })
    }
}

pub(crate) struct Batch {
    pipeline: Option<Pipeline>,
    parts: [Part; PARTS],
}
impl Batch {
    pub(crate) fn new() -> Self {
        let mut parts = Default::default();
        let pipeline = unsafe { Pipeline::new(&mut parts) };
        if pipeline.is_none() {
            eprintln!("Using CPU note rendering (OpenGL 3.3 compatibility unavailable)");
        }
        Self { pipeline, parts }
    }
    pub(crate) fn enabled(&self) -> bool {
        self.pipeline.is_some()
    }
    pub(crate) fn clear(&mut self) {
        for p in &mut self.parts {
            p.instances.clear();
        }
    }
    pub(super) fn push(&mut self, kind: usize, s: &Sample, color: [f32; 3], alpha: f32) {
        let packed = |v: V, w: f32| [v.0, v.1, v.2, w];
        let cutout = if matches!(kind, BODY | BOMB | LINK) {
            1. - alpha
        } else {
            0.
        };
        let alpha = if cutout > 0. { 1. } else { alpha };
        self.parts[kind].instances.push([
            packed(s.p, alpha),
            packed(s.axes[0], s.size.0),
            packed(s.axes[1], s.size.1),
            packed(s.axes[2], s.size.2),
            [color[0], color[1], color[2], cutout],
        ]);
    }
    pub(super) fn dot(&mut self, s: &Sample, color: [f32; 3], alpha: f32, glow: bool) {
        self.push(DOT, s, color, alpha);
        if !glow {
            // Dots never dissolve, so a negative cutout tells the shader to skip the halo.
            self.parts[DOT].instances.last_mut().unwrap()[4][3] = -1.;
        }
    }
    pub(super) fn accuracy_dot(
        &mut self,
        s: &Sample,
        color: [f32; 3],
        radius: f32,
        alpha: f32,
        rim: bool,
    ) {
        self.push(ACCURACY, s, color, alpha);
        self.parts[ACCURACY].instances.last_mut().unwrap()[4][3] =
            if rim { -radius } else { radius };
    }
    pub(super) fn cutout_arrow(&mut self, s: &Sample, alpha: f32, fade: f32, index: usize) {
        // Solid arrows are white. Use the spare RGB channels for the pattern offset.
        self.push(ARROW, s, noise::offset(index), alpha);
        self.parts[ARROW].instances.last_mut().unwrap()[4][3] = 1. - fade;
    }
    pub(super) fn upload(&self) {
        let Some(p) = &self.pipeline else { return };
        unsafe {
            for mesh in &self.parts {
                if mesh.instances.is_empty() {
                    continue;
                }
                (p.gl.glBindBuffer)(ARRAY, mesh.buffers[2]);
                p.gl.buffer(ARRAY, &mesh.instances, 0x88E0);
            }
            (p.gl.glBindBuffer)(ARRAY, 0);
        }
    }
    pub(crate) unsafe fn draw(&self, eye: V) {
        let Some(p) = &self.pipeline else { return };
        if self.parts.iter().all(|m| m.instances.is_empty()) {
            return;
        }
        let gl = &p.gl;
        (gl.glUseProgram)(p.program);
        (gl.glUniform3f)(p.eye, eye.0, eye.1, eye.2);
        glEnable(SEAMLESS);
        glBindTexture(CUBE, p.cube);
        let dissolving = [ARROW, BODY, LINK, BOMB]
            .iter()
            .any(|&k| self.parts[k].instances.iter().any(|i| i[4][3] > 0.));
        if dissolving {
            (gl.glActiveTexture)(TEXTURE0 + 1);
            glBindTexture(VOLUME, p.noise_texture);
            (gl.glActiveTexture)(TEXTURE0);
        }
        for kind in [BODY, LINK, BOMB, ARROW, DOT, ACCURACY, HALO] {
            let mesh = &self.parts[kind];
            if mesh.instances.is_empty() {
                continue;
            }
            if matches!(kind, DOT | ACCURACY | HALO) {
                glDepthMask(0);
                glBlendFunc(1, if kind == HALO { 1 } else { 0x303 });
            }
            (gl.glUniform1i)(p.part, kind as i32);
            (gl.glBindVertexArray)(mesh.vao);
            (gl.glDrawElementsInstanced)(
                4,
                mesh.count,
                0x1403,
                std::ptr::null(),
                mesh.instances.len() as i32,
            );
        }
        (gl.glBindVertexArray)(0);
        (gl.glUseProgram)(0);
        glBindTexture(CUBE, 0);
        if dissolving {
            (gl.glActiveTexture)(TEXTURE0 + 1);
            glBindTexture(VOLUME, 0);
            (gl.glActiveTexture)(TEXTURE0);
        }
        glDisable(SEAMLESS);
        glDepthMask(1);
        glBlendFunc(0x302, 0x303);
    }
}
impl Drop for Batch {
    fn drop(&mut self) {
        if let Some(p) = &self.pipeline {
            unsafe {
                (p.gl.glDeleteProgram)(p.program);
                glDeleteTextures(1, &p.cube);
                glDeleteTextures(1, &p.noise_texture);
                for mesh in &self.parts {
                    (p.gl.glDeleteBuffers)(3, mesh.buffers.as_ptr());
                    (p.gl.glDeleteVertexArrays)(1, &mesh.vao);
                }
            }
        }
    }
}
