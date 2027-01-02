//! Small, dynamically loaded OpenXR + WGL backend.
//!
//! The module intentionally owns the OpenXR session and submits one OpenGL
//! swapchain per eye. The caller keeps ownership of the window, WGL context,
//! and all scene rendering.

mod devices;
mod floor;
use crate::draw::msaa::{
    Destination, Gl, GL_COLOR_ATTACHMENT0, GL_DEPTH_ATTACHMENT, GL_DEPTH_COMPONENT24,
    GL_FRAMEBUFFER, GL_FRAMEBUFFER_COMPLETE, GL_RENDERBUFFER, GL_RGBA8, GL_SRGB8_ALPHA8,
};
use crate::math::{Pose, V};
use anyhow::{anyhow, bail, ensure, Context, Result};
use floor::Floor;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::mem::transmute_copy;
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use winapi::shared::minwindef::HMODULE;
use winapi::shared::windef::{HDC, HGLRC};
use winapi::um::libloaderapi::{FreeLibrary, GetProcAddress, LoadLibraryW};
use winapi::um::wingdi::{wglGetCurrentContext, wglGetCurrentDC};

type Handle = *mut c_void;
type Path = u64;
type ResultCode = i32;
type VoidFn = Option<unsafe extern "system" fn()>;

const XR_EVENT_UNAVAILABLE: ResultCode = 4;
const XR_TYPE_EXTENSION_PROPERTIES: i32 = 2;
const XR_TYPE_INSTANCE_CREATE_INFO: i32 = 3;
const XR_TYPE_SYSTEM_GET_INFO: i32 = 4;
const XR_TYPE_SYSTEM_PROPERTIES: i32 = 5;
const XR_TYPE_INSTANCE_PROPERTIES: i32 = 32;
const XR_TYPE_VIEW_LOCATE_INFO: i32 = 6;
const XR_TYPE_VIEW: i32 = 7;
const XR_TYPE_SESSION_CREATE_INFO: i32 = 8;
const XR_TYPE_SWAPCHAIN_CREATE_INFO: i32 = 9;
const XR_TYPE_SESSION_BEGIN_INFO: i32 = 10;
const XR_TYPE_VIEW_STATE: i32 = 11;
const XR_TYPE_FRAME_END_INFO: i32 = 12;
const XR_TYPE_EVENT_DATA_BUFFER: i32 = 16;
const XR_TYPE_EVENT_DATA_INSTANCE_LOSS_PENDING: i32 = 17;
const XR_TYPE_EVENT_DATA_SESSION_STATE_CHANGED: i32 = 18;
const XR_TYPE_EVENT_DATA_REFERENCE_SPACE_CHANGE_PENDING: i32 = 40;
const XR_TYPE_EVENT_DATA_INTERACTION_PROFILE_CHANGED: i32 = 52;
const XR_TYPE_INTERACTION_PROFILE_STATE: i32 = 53;
const XR_TYPE_ACTION_STATE_BOOLEAN: i32 = 23;
const XR_TYPE_ACTION_STATE_FLOAT: i32 = 24;
const XR_TYPE_ACTION_STATE_VECTOR2F: i32 = 25;
const XR_TYPE_ACTION_STATE_POSE: i32 = 27;
const XR_TYPE_ACTION_SET_CREATE_INFO: i32 = 28;
const XR_TYPE_ACTION_CREATE_INFO: i32 = 29;
const XR_TYPE_FRAME_WAIT_INFO: i32 = 33;
const XR_TYPE_COMPOSITION_LAYER_PROJECTION: i32 = 35;
const XR_TYPE_REFERENCE_SPACE_CREATE_INFO: i32 = 37;
const XR_TYPE_ACTION_SPACE_CREATE_INFO: i32 = 38;
const XR_TYPE_VIEW_CONFIGURATION_VIEW: i32 = 41;
const XR_TYPE_SPACE_LOCATION: i32 = 42;
const XR_TYPE_FRAME_STATE: i32 = 44;
const XR_TYPE_FRAME_BEGIN_INFO: i32 = 46;
const XR_TYPE_COMPOSITION_LAYER_PROJECTION_VIEW: i32 = 48;
const XR_TYPE_INTERACTION_PROFILE_SUGGESTED_BINDING: i32 = 51;
const XR_TYPE_SWAPCHAIN_IMAGE_OPENGL_KHR: i32 = 1_000_023_004;
const XR_TYPE_GRAPHICS_BINDING_OPENGL_WIN32_KHR: i32 = 1_000_023_000;
const XR_TYPE_GRAPHICS_REQUIREMENTS_OPENGL_KHR: i32 = 1_000_023_005;
const XR_TYPE_SWAPCHAIN_IMAGE_ACQUIRE_INFO: i32 = 55;
const XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO: i32 = 56;
const XR_TYPE_SWAPCHAIN_IMAGE_RELEASE_INFO: i32 = 57;
const XR_TYPE_ACTION_STATE_GET_INFO: i32 = 58;
const XR_TYPE_HAPTIC_ACTION_INFO: i32 = 59;
const XR_TYPE_SESSION_ACTION_SETS_ATTACH_INFO: i32 = 60;
const XR_TYPE_ACTIONS_SYNC_INFO: i32 = 61;
const XR_TYPE_HAPTIC_VIBRATION: i32 = 13;

const XR_FORM_FACTOR_HEAD_MOUNTED_DISPLAY: i32 = 1;
const XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO: i32 = 2;
const XR_REFERENCE_SPACE_TYPE_VIEW: i32 = 1;
const XR_REFERENCE_SPACE_TYPE_LOCAL: i32 = 2;
const XR_REFERENCE_SPACE_TYPE_STAGE: i32 = 3;
const XR_REFERENCE_SPACE_TYPE_LOCAL_FLOOR_EXT: i32 = 1000426000;
const XR_SESSION_STATE_READY: i32 = 2;
const XR_SESSION_STATE_FOCUSED: i32 = 5;
const XR_SESSION_STATE_STOPPING: i32 = 6;
const XR_SESSION_STATE_LOSS_PENDING: i32 = 7;
const XR_SESSION_STATE_EXITING: i32 = 8;
const XR_ENVIRONMENT_BLEND_MODE_OPAQUE: i32 = 1;
const XR_SPACE_LOCATION_ORIENTATION_VALID_BIT: u64 = 1;
const XR_SPACE_LOCATION_POSITION_VALID_BIT: u64 = 2;
const XR_SPACE_LOCATION_ORIENTATION_TRACKED_BIT: u64 = 4;
const XR_SPACE_LOCATION_POSITION_TRACKED_BIT: u64 = 8;
const POSE_VALID: u64 =
    XR_SPACE_LOCATION_POSITION_VALID_BIT | XR_SPACE_LOCATION_ORIENTATION_VALID_BIT;
const XR_VIEW_STATE_ORIENTATION_VALID_BIT: u64 = 1;
const XR_VIEW_STATE_POSITION_VALID_BIT: u64 = 2;
const XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT: u64 = 1;
const XR_SWAPCHAIN_USAGE_SAMPLED_BIT: u64 = 32;
const XR_ACTION_TYPE_BOOLEAN_INPUT: i32 = 1;
const XR_ACTION_TYPE_FLOAT_INPUT: i32 = 2;
const XR_ACTION_TYPE_POSE_INPUT: i32 = 4;
const XR_ACTION_TYPE_VECTOR2F_INPUT: i32 = 3;
const XR_ACTION_TYPE_VIBRATION_OUTPUT: i32 = 100;
const XR_FREQUENCY_UNSPECIFIED: f32 = 0.0;
const XR_INFINITE_DURATION: i64 = i64::MAX;
const TOUCH_PROFILE_PATHS: [&str; 8] = [
    "/interaction_profiles/oculus/touch_controller",
    "/interaction_profiles/meta/touch_pro_controller",
    "/interaction_profiles/meta/touch_plus_controller",
    "/interaction_profiles/meta/touch_controller_rift_cv1",
    "/interaction_profiles/meta/touch_controller_quest_1_rift_s",
    "/interaction_profiles/meta/touch_controller_quest_2",
    "/interaction_profiles/facebook/touch_controller_pro",
    "/interaction_profiles/meta/touch_controller_plus",
];

const GL_TEXTURE_2D: u32 = 0x0DE1;

#[link(name = "opengl32")]
extern "system" {
    fn glFlush();
    fn glViewport(x: i32, y: i32, width: i32, height: i32);
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XrVector2f {
    x: f32,
    y: f32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XrVector3f {
    x: f32,
    y: f32,
    z: f32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XrQuaternionf {
    x: f32,
    y: f32,
    z: f32,
    w: f32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XrPosef {
    orientation: XrQuaternionf,
    position: XrVector3f,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XrFovf {
    angle_left: f32,
    angle_right: f32,
    angle_up: f32,
    angle_down: f32,
}

#[repr(C)]
struct XrApplicationInfo {
    application_name: [c_char; 128],
    application_version: u32,
    engine_name: [c_char; 128],
    engine_version: u32,
    api_version: u64,
}
#[repr(C)]
struct XrInstanceCreateInfo {
    ty: i32,
    next: *const c_void,
    create_flags: u64,
    application_info: XrApplicationInfo,
    enabled_api_layer_count: u32,
    enabled_api_layer_names: *const *const c_char,
    enabled_extension_count: u32,
    enabled_extension_names: *const *const c_char,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct XrExtensionProperties {
    ty: i32,
    next: *mut c_void,
    extension_name: [c_char; 128],
    extension_version: u32,
}
#[repr(C)]
struct XrSystemGetInfo {
    ty: i32,
    next: *const c_void,
    form_factor: i32,
}
#[repr(C)]
struct XrSystemProperties {
    ty: i32,
    next: *mut c_void,
    system_id: u64,
    vendor_id: u32,
    name: [u8; 256],
    graphics: [u32; 3],
    tracking: [u32; 2],
}
#[repr(C)]
struct XrInstanceProperties {
    ty: i32,
    next: *mut c_void,
    runtime_version: u64,
    name: [u8; 128],
}
#[derive(Clone, Default, PartialEq)]
pub struct Device {
    pub headset: String,
    pub runtime: String,
    pub controllers: [String; 2],
    pub steam_hmd: Option<[String; 2]>,
}
impl Device {
    pub fn platform(&self) -> &'static str {
        let runtime = self.runtime.to_ascii_lowercase();
        if runtime.contains("oculus") || runtime.contains("meta quest") {
            "oculuspc"
        } else if runtime.contains("steamvr") {
            "steam"
        } else {
            "PC VR"
        }
    }
}
#[repr(C)]
struct XrGraphicsBindingOpenGLWin32KHR {
    ty: i32,
    next: *const c_void,
    hdc: HDC,
    glrc: HGLRC,
}
#[repr(C)]
struct XrSessionCreateInfo {
    ty: i32,
    next: *const c_void,
    create_flags: u64,
    system_id: u64,
}
#[repr(C)]
struct XrGraphicsRequirementsOpenGLKHR {
    ty: i32,
    next: *mut c_void,
    min_api_version_supported: u64,
    max_api_version_supported: u64,
}
#[repr(C)]
struct XrReferenceSpaceCreateInfo {
    ty: i32,
    next: *const c_void,
    reference_space_type: i32,
    pose_in_reference_space: XrPosef,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct XrViewConfigurationView {
    ty: i32,
    next: *mut c_void,
    recommended_image_rect_width: u32,
    max_image_rect_width: u32,
    recommended_image_rect_height: u32,
    max_image_rect_height: u32,
    recommended_swapchain_sample_count: u32,
    max_swapchain_sample_count: u32,
}
#[repr(C)]
struct XrSwapchainCreateInfo {
    ty: i32,
    next: *const c_void,
    create_flags: u64,
    usage_flags: u64,
    format: i64,
    sample_count: u32,
    width: u32,
    height: u32,
    face_count: u32,
    array_size: u32,
    mip_count: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct XrSwapchainImageOpenGLKHR {
    ty: i32,
    next: *mut c_void,
    image: u32,
}
#[repr(C)]
struct XrSessionBeginInfo {
    ty: i32,
    next: *const c_void,
    primary_view_configuration_type: i32,
}
#[repr(C)]
struct XrEventDataBuffer {
    ty: i32,
    next: *mut c_void,
    payload: [u64; 2048],
}
#[repr(C)]
struct XrEventDataSessionStateChanged {
    ty: i32,
    next: *const c_void,
    session: Handle,
    state: i32,
    time: i64,
}
#[repr(C)]
struct XrEventDataReferenceSpaceChangePending {
    ty: i32,
    next: *const c_void,
    session: Handle,
    reference_space_type: i32,
    change_time: i64,
    pose_valid: u32,
    pose_in_previous_space: XrPosef,
}
#[repr(C)]
struct XrInteractionProfileState {
    ty: i32,
    next: *mut c_void,
    interaction_profile: Path,
}
#[repr(C)]
struct XrFrameWaitInfo {
    ty: i32,
    next: *const c_void,
}
#[repr(C)]
struct XrFrameState {
    ty: i32,
    next: *mut c_void,
    predicted_display_time: i64,
    predicted_display_period: i64,
    should_render: u32,
}
#[repr(C)]
struct XrFrameBeginInfo {
    ty: i32,
    next: *const c_void,
}
#[repr(C)]
struct XrViewLocateInfo {
    ty: i32,
    next: *const c_void,
    view_configuration_type: i32,
    display_time: i64,
    space: Handle,
}
#[repr(C)]
struct XrViewState {
    ty: i32,
    next: *mut c_void,
    view_state_flags: u64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct XrView {
    ty: i32,
    next: *mut c_void,
    pose: XrPosef,
    fov: XrFovf,
}
#[repr(C)]
struct XrSpaceLocation {
    ty: i32,
    next: *mut c_void,
    location_flags: u64,
    pose: XrPosef,
}
#[repr(C)]
struct XrActionSetCreateInfo {
    ty: i32,
    next: *const c_void,
    action_set_name: [c_char; 64],
    localized_action_set_name: [c_char; 128],
    priority: u32,
}
#[repr(C)]
struct XrActionCreateInfo {
    ty: i32,
    next: *const c_void,
    action_name: [c_char; 64],
    action_type: i32,
    count_subaction_paths: u32,
    subaction_paths: *const Path,
    localized_action_name: [c_char; 128],
}
#[repr(C)]
#[derive(Clone, Copy)]
struct XrActionSuggestedBinding {
    action: Handle,
    binding: Path,
}
#[repr(C)]
struct XrInteractionProfileSuggestedBinding {
    ty: i32,
    next: *const c_void,
    interaction_profile: Path,
    count_suggested_bindings: u32,
    suggested_bindings: *const XrActionSuggestedBinding,
}
#[repr(C)]
struct XrSessionActionSetsAttachInfo {
    ty: i32,
    next: *const c_void,
    count_action_sets: u32,
    action_sets: *const Handle,
}
#[repr(C)]
struct XrActionSpaceCreateInfo {
    ty: i32,
    next: *const c_void,
    action: Handle,
    subaction_path: Path,
    pose_in_action_space: XrPosef,
}
#[repr(C)]
struct XrActiveActionSet {
    action_set: Handle,
    subaction_path: Path,
}
#[repr(C)]
struct XrActionsSyncInfo {
    ty: i32,
    next: *const c_void,
    count_active_action_sets: u32,
    active_action_sets: *const XrActiveActionSet,
}
#[repr(C)]
struct XrActionStateGetInfo {
    ty: i32,
    next: *const c_void,
    action: Handle,
    subaction_path: Path,
}
#[repr(C)]
struct XrActionStatePose {
    ty: i32,
    next: *mut c_void,
    is_active: u32,
}
#[repr(C)]
struct XrActionStateBoolean {
    ty: i32,
    next: *mut c_void,
    current_state: u32,
    changed_since_last_sync: u32,
    last_change_time: i64,
    is_active: u32,
}
#[repr(C)]
struct XrActionStateFloat {
    ty: i32,
    next: *mut c_void,
    current_state: f32,
    changed_since_last_sync: u32,
    last_change_time: i64,
    is_active: u32,
}
#[repr(C)]
struct XrActionStateVector2f {
    ty: i32,
    next: *mut c_void,
    current_state: XrVector2f,
    changed_since_last_sync: u32,
    last_change_time: i64,
    is_active: u32,
}
#[repr(C)]
struct XrHapticActionInfo {
    ty: i32,
    next: *const c_void,
    action: Handle,
    subaction_path: Path,
}
#[repr(C)]
struct XrHapticBaseHeader {
    ty: i32,
    next: *const c_void,
}
#[repr(C)]
struct XrHapticVibration {
    ty: i32,
    next: *const c_void,
    duration: i64,
    frequency: f32,
    amplitude: f32,
}
#[repr(C)]
struct XrSwapchainImageAcquireInfo {
    ty: i32,
    next: *const c_void,
}
#[repr(C)]
struct XrSwapchainImageWaitInfo {
    ty: i32,
    next: *const c_void,
    timeout: i64,
}
#[repr(C)]
struct XrSwapchainImageReleaseInfo {
    ty: i32,
    next: *const c_void,
}
#[repr(C)]
struct XrOffset2Di {
    x: i32,
    y: i32,
}
#[repr(C)]
struct XrExtent2Di {
    width: i32,
    height: i32,
}
#[repr(C)]
struct XrRect2Di {
    offset: XrOffset2Di,
    extent: XrExtent2Di,
}
#[repr(C)]
struct XrSwapchainSubImage {
    swapchain: Handle,
    image_rect: XrRect2Di,
    image_array_index: u32,
}
#[repr(C)]
struct XrCompositionLayerProjectionView {
    ty: i32,
    next: *const c_void,
    pose: XrPosef,
    fov: XrFovf,
    sub_image: XrSwapchainSubImage,
}
#[repr(C)]
struct XrCompositionLayerProjection {
    ty: i32,
    next: *const c_void,
    layer_flags: u64,
    space: Handle,
    view_count: u32,
    views: *const XrCompositionLayerProjectionView,
}
#[repr(C)]
struct XrFrameEndInfo {
    ty: i32,
    next: *const c_void,
    display_time: i64,
    environment_blend_mode: i32,
    layer_count: u32,
    layers: *const *const c_void,
}

type GetInstanceProcAddr =
    unsafe extern "system" fn(Handle, *const c_char, *mut VoidFn) -> ResultCode;
type CreateInstance =
    unsafe extern "system" fn(*const XrInstanceCreateInfo, *mut Handle) -> ResultCode;
type EnumExtensions = unsafe extern "system" fn(
    *const c_char,
    u32,
    *mut u32,
    *mut XrExtensionProperties,
) -> ResultCode;
type GetSystem = unsafe extern "system" fn(Handle, *const XrSystemGetInfo, *mut u64) -> ResultCode;
type GetOpenGLRequirements =
    unsafe extern "system" fn(Handle, u64, *mut XrGraphicsRequirementsOpenGLKHR) -> ResultCode;
type CreateSession =
    unsafe extern "system" fn(Handle, *const XrSessionCreateInfo, *mut Handle) -> ResultCode;
type DestroyHandle = unsafe extern "system" fn(Handle) -> ResultCode;
type CreateReferenceSpace =
    unsafe extern "system" fn(Handle, *const XrReferenceSpaceCreateInfo, *mut Handle) -> ResultCode;
type EnumerateViewConfigViews = unsafe extern "system" fn(
    Handle,
    u64,
    i32,
    u32,
    *mut u32,
    *mut XrViewConfigurationView,
) -> ResultCode;
type EnumerateSwapchainFormats =
    unsafe extern "system" fn(Handle, u32, *mut u32, *mut i64) -> ResultCode;
type CreateSwapchain =
    unsafe extern "system" fn(Handle, *const XrSwapchainCreateInfo, *mut Handle) -> ResultCode;
type EnumerateSwapchainImages =
    unsafe extern "system" fn(Handle, u32, *mut u32, *mut c_void) -> ResultCode;
type PollEvent = unsafe extern "system" fn(Handle, *mut XrEventDataBuffer) -> ResultCode;
type BeginSession = unsafe extern "system" fn(Handle, *const XrSessionBeginInfo) -> ResultCode;
type EndSession = unsafe extern "system" fn(Handle) -> ResultCode;
type WaitFrame =
    unsafe extern "system" fn(Handle, *const XrFrameWaitInfo, *mut XrFrameState) -> ResultCode;
type BeginFrame = unsafe extern "system" fn(Handle, *const XrFrameBeginInfo) -> ResultCode;
type EndFrame = unsafe extern "system" fn(Handle, *const XrFrameEndInfo) -> ResultCode;
type LocateViews = unsafe extern "system" fn(
    Handle,
    *const XrViewLocateInfo,
    *mut XrViewState,
    u32,
    *mut u32,
    *mut XrView,
) -> ResultCode;
type AcquireSwapchainImage =
    unsafe extern "system" fn(Handle, *const XrSwapchainImageAcquireInfo, *mut u32) -> ResultCode;
type WaitSwapchainImage =
    unsafe extern "system" fn(Handle, *const XrSwapchainImageWaitInfo) -> ResultCode;
type ReleaseSwapchainImage =
    unsafe extern "system" fn(Handle, *const XrSwapchainImageReleaseInfo) -> ResultCode;
type StringToPath = unsafe extern "system" fn(Handle, *const c_char, *mut Path) -> ResultCode;
type GetCurrentInteractionProfile =
    unsafe extern "system" fn(Handle, Path, *mut XrInteractionProfileState) -> ResultCode;
type CreateActionSet =
    unsafe extern "system" fn(Handle, *const XrActionSetCreateInfo, *mut Handle) -> ResultCode;
type CreateAction =
    unsafe extern "system" fn(Handle, *const XrActionCreateInfo, *mut Handle) -> ResultCode;
type SuggestBindings =
    unsafe extern "system" fn(Handle, *const XrInteractionProfileSuggestedBinding) -> ResultCode;
type AttachActionSets =
    unsafe extern "system" fn(Handle, *const XrSessionActionSetsAttachInfo) -> ResultCode;
type CreateActionSpace =
    unsafe extern "system" fn(Handle, *const XrActionSpaceCreateInfo, *mut Handle) -> ResultCode;
type SyncActions = unsafe extern "system" fn(Handle, *const XrActionsSyncInfo) -> ResultCode;
type GetActionStatePose = unsafe extern "system" fn(
    Handle,
    *const XrActionStateGetInfo,
    *mut XrActionStatePose,
) -> ResultCode;
type GetActionStateBoolean = unsafe extern "system" fn(
    Handle,
    *const XrActionStateGetInfo,
    *mut XrActionStateBoolean,
) -> ResultCode;
type GetActionStateFloat = unsafe extern "system" fn(
    Handle,
    *const XrActionStateGetInfo,
    *mut XrActionStateFloat,
) -> ResultCode;
type GetActionStateVector2f = unsafe extern "system" fn(
    Handle,
    *const XrActionStateGetInfo,
    *mut XrActionStateVector2f,
) -> ResultCode;
type ApplyHapticFeedback = unsafe extern "system" fn(
    Handle,
    *const XrHapticActionInfo,
    *const XrHapticBaseHeader,
) -> ResultCode;
type StopHapticFeedback =
    unsafe extern "system" fn(Handle, *const XrHapticActionInfo) -> ResultCode;
type LocateSpace =
    unsafe extern "system" fn(Handle, Handle, i64, *mut XrSpaceLocation) -> ResultCode;

#[derive(Clone, Copy, Debug, Default)]
pub struct Buttons {
    pub grips: [Option<Pose>; 2],
    pub grip_tracked: [bool; 2],
    pub head_tracked: bool,
    pub stick_hand: usize,
    pub select: [bool; 2],
    pub back: bool,
    pub x: f32,
    pub y: f32,
}

#[derive(Default)]
struct Actions {
    set: Handle,
    aim: Handle,
    grip: Handle,
    select: Handle,
    trigger: Handle,
    back: Handle,
    stick: Handle,
    haptic: Handle,
    hands: [Path; 2],
    spaces: [Handle; 2],
    grip_spaces: [Handle; 2],
}

struct Swapchain {
    handle: Handle,
    images: Vec<XrSwapchainImageOpenGLKHR>,
    width: i32,
    height: i32,
    srgb: bool,
    // Images already attached and found framebuffer-complete. Attachments
    // never change afterwards, so later frames skip the status query, which
    // waits for the driver to process all queued commands.
    complete: Vec<bool>,
}

// Hold both eye images through rendering, including early error returns.
struct ReadyEye {
    swapchain: Handle,
    index: usize,
    release: ReleaseSwapchainImage,
}
impl ReadyEye {
    fn finish(&mut self) -> Result<()> {
        if self.swapchain.is_null() {
            return Ok(());
        }
        let sc = std::mem::replace(&mut self.swapchain, null_mut());
        let info = XrSwapchainImageReleaseInfo {
            ty: XR_TYPE_SWAPCHAIN_IMAGE_RELEASE_INFO,
            next: null(),
        };
        check(
            unsafe { (self.release)(sc, &info) },
            "xrReleaseSwapchainImage",
        )
    }
}
impl Drop for ReadyEye {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

#[derive(Default)]
pub struct Xr {
    pub device: Device,
    /// Whether each hand holds an Oculus or Meta Touch controller.
    pub touch_hands: [bool; 2],
    loader: HMODULE,
    gipa: Option<GetInstanceProcAddr>,
    instance: Handle,
    procs: RefCell<HashMap<&'static CStr, unsafe extern "system" fn()>>,
    system_id: u64,
    session: Handle,
    stage: Handle,
    local: Handle,
    floor: Floor,
    head: Handle,
    actions: Actions,
    touch_profiles: Vec<Path>,
    profiles_dirty: bool,
    swapchains: Vec<Swapchain>,
    gl: Option<Gl>,
    framebuffer: u32,
    depth: [u32; 2],
    session_running: bool,
    exit_requested: bool,
}

impl Xr {
    pub fn new() -> Result<Self> {
        let mut xr = Self::default();
        xr.initialize().context("initializing OpenXR")?;
        Ok(xr)
    }

    fn initialize(&mut self) -> Result<()> {
        let loader_path = std::env::var_os("PULSECUT_XR_LOADER").unwrap_or_else(|| {
            std::env::current_exe()
                .unwrap_or_default()
                .with_file_name("openxr_loader.dll")
                .into_os_string()
        });
        let wide: Vec<u16> = loader_path.encode_wide().chain(Some(0)).collect();
        unsafe {
            self.loader = LoadLibraryW(wide.as_ptr());
        }
        if self.loader.is_null() {
            bail!("could not load OpenXR loader from {:?}", loader_path);
        }
        let raw = unsafe { GetProcAddress(self.loader, c"xrGetInstanceProcAddr".as_ptr()) };
        if raw.is_null() {
            bail!("OpenXR loader has no xrGetInstanceProcAddr export");
        }
        self.gipa = Some(unsafe { transmute_copy(&raw) });

        let list: EnumExtensions = unsafe { self.load(c"xrEnumerateInstanceExtensionProperties")? };
        let extensions = enumerate(
            "xrEnumerateInstanceExtensionProperties",
            XrExtensionProperties {
                ty: XR_TYPE_EXTENSION_PROPERTIES,
                next: null_mut(),
                extension_name: [0; 128],
                extension_version: 0,
            },
            |len, count, items| unsafe { list(null(), len, count, items) },
        )?;
        let supports = |name: &CStr| {
            extensions
                .iter()
                .any(|p| unsafe { CStr::from_ptr(p.extension_name.as_ptr()) == name })
        };
        if !supports(c"XR_KHR_opengl_enable") {
            bail!("OpenXR runtime does not advertise XR_KHR_opengl_enable");
        }

        let create: CreateInstance = unsafe { self.load(c"xrCreateInstance")? };
        let mut app = XrApplicationInfo {
            application_name: [0; 128],
            application_version: 1,
            engine_name: [0; 128],
            engine_version: 1,
            api_version: (1u64 << 48),
        };
        copy_cstr(&mut app.application_name, "Pulsecut");
        copy_cstr(&mut app.engine_name, "Pulsecut Rust");
        // This client requests OpenXR 1.0. Specific Touch profiles require
        // their original extensions and paths on runtimes predating 1.1.
        let mut ext_names = vec![c"XR_KHR_opengl_enable".as_ptr()];
        let floor_supported = supports(c"XR_EXT_local_floor");
        for name in [
            c"XR_EXT_local_floor",
            c"XR_FB_touch_controller_pro",
            c"XR_META_touch_controller_plus",
        ] {
            if supports(name) {
                ext_names.push(name.as_ptr());
            }
        }
        let ci = XrInstanceCreateInfo {
            ty: XR_TYPE_INSTANCE_CREATE_INFO,
            next: null(),
            create_flags: 0,
            application_info: app,
            enabled_api_layer_count: 0,
            enabled_api_layer_names: null(),
            enabled_extension_count: ext_names.len() as u32,
            enabled_extension_names: ext_names.as_ptr(),
        };
        check(
            unsafe { create(&ci, &mut self.instance) },
            "xrCreateInstance",
        )?;

        let get_system: GetSystem = unsafe { self.load(c"xrGetSystem")? };
        let si = XrSystemGetInfo {
            ty: XR_TYPE_SYSTEM_GET_INFO,
            next: null(),
            form_factor: XR_FORM_FACTOR_HEAD_MOUNTED_DISPLAY,
        };
        check(
            unsafe { get_system(self.instance, &si, &mut self.system_id) },
            "xrGetSystem(HMD)",
        )?;
        self.device = self.query_device();
        let get_reqs: GetOpenGLRequirements =
            unsafe { self.load(c"xrGetOpenGLGraphicsRequirementsKHR")? };
        let mut reqs = XrGraphicsRequirementsOpenGLKHR {
            ty: XR_TYPE_GRAPHICS_REQUIREMENTS_OPENGL_KHR,
            next: null_mut(),
            min_api_version_supported: 0,
            max_api_version_supported: 0,
        };
        check(
            unsafe { get_reqs(self.instance, self.system_id, &mut reqs) },
            "xrGetOpenGLGraphicsRequirementsKHR",
        )?;
        let binding = XrGraphicsBindingOpenGLWin32KHR {
            ty: XR_TYPE_GRAPHICS_BINDING_OPENGL_WIN32_KHR,
            next: null(),
            hdc: unsafe { wglGetCurrentDC() },
            glrc: unsafe { wglGetCurrentContext() },
        };
        let sci = XrSessionCreateInfo {
            ty: XR_TYPE_SESSION_CREATE_INFO,
            next: &binding as *const _ as *const c_void,
            create_flags: 0,
            system_id: self.system_id,
        };
        let create_session: CreateSession = unsafe { self.load(c"xrCreateSession")? };
        check(
            unsafe { create_session(self.instance, &sci, &mut self.session) },
            "xrCreateSession",
        )?;

        self.create_spaces(floor_supported)?;
        self.create_actions()?;
        self.create_swapchains()?;
        Ok(())
    }

    unsafe fn load<T: Copy>(&self, name: &'static CStr) -> Result<T> {
        if let Some(addr) = self.procs.borrow().get(name) {
            return Ok(transmute_copy(addr));
        }
        let gipa = self.gipa.context("OpenXR loader not initialized")?;
        let mut out: VoidFn = None;
        check(
            gipa(self.instance, name.as_ptr(), &mut out),
            "xrGetInstanceProcAddr",
        )?;
        let out = out.with_context(|| {
            format!("OpenXR function {} is unavailable", name.to_string_lossy())
        })?;
        self.procs.borrow_mut().insert(name, out);
        Ok(transmute_copy(&out))
    }

    fn create_spaces(&mut self, floor_supported: bool) -> Result<()> {
        let create: CreateReferenceSpace = unsafe { self.load(c"xrCreateReferenceSpace")? };
        let mut info = XrReferenceSpaceCreateInfo {
            ty: XR_TYPE_REFERENCE_SPACE_CREATE_INFO,
            next: null(),
            reference_space_type: XR_REFERENCE_SPACE_TYPE_STAGE,
            pose_in_reference_space: identity_pose(),
        };
        let mut result = unsafe { create(self.session, &info, &mut self.stage) };
        if result < 0 && floor_supported {
            info.reference_space_type = XR_REFERENCE_SPACE_TYPE_LOCAL_FLOOR_EXT;
            result = unsafe { create(self.session, &info, &mut self.stage) };
        }
        if result < 0 {
            info.reference_space_type = XR_REFERENCE_SPACE_TYPE_LOCAL;
            info.pose_in_reference_space.position.y = -1.65;
            result = unsafe { create(self.session, &info, &mut self.stage) };
        }
        check(result, "xrCreateReferenceSpace(STAGE/LOCAL_FLOOR/LOCAL)")?;
        self.floor.space = info.reference_space_type;
        info.pose_in_reference_space = identity_pose();
        // A second, world-locked origin can reveal a floor jump across sleep.
        // It has no independent information if we're already using LOCAL.
        if self.floor.space != XR_REFERENCE_SPACE_TYPE_LOCAL {
            info.reference_space_type = XR_REFERENCE_SPACE_TYPE_LOCAL;
            let mut local = null_mut();
            if unsafe { create(self.session, &info, &mut local) } >= 0 {
                self.local = local;
            }
        }
        info.reference_space_type = XR_REFERENCE_SPACE_TYPE_VIEW;
        check(
            unsafe { create(self.session, &info, &mut self.head) },
            "xrCreateReferenceSpace(VIEW)",
        )
    }

    fn create_actions(&mut self) -> Result<()> {
        let instance = self.instance;
        let string_to_path: StringToPath = unsafe { self.load(c"xrStringToPath")? };
        let to_path = |text: &str| -> Result<Path> {
            let text = CString::new(text)?;
            let mut path = 0;
            check(
                unsafe { string_to_path(instance, text.as_ptr(), &mut path) },
                "xrStringToPath",
            )?;
            Ok(path)
        };
        let hands = [to_path("/user/hand/left")?, to_path("/user/hand/right")?];
        self.actions.hands = hands;
        self.touch_profiles = TOUCH_PROFILE_PATHS
            .iter()
            .map(|profile| to_path(profile))
            .collect::<Result<_>>()?;
        let create_set: CreateActionSet = unsafe { self.load(c"xrCreateActionSet")? };
        let mut set_info = XrActionSetCreateInfo {
            ty: XR_TYPE_ACTION_SET_CREATE_INFO,
            next: null(),
            action_set_name: [0; 64],
            localized_action_set_name: [0; 128],
            priority: 0,
        };
        copy_cstr(&mut set_info.action_set_name, "pulsecut_gameplay");
        copy_cstr(&mut set_info.localized_action_set_name, "Pulsecut Gameplay");
        check(
            unsafe { create_set(instance, &set_info, &mut self.actions.set) },
            "xrCreateActionSet",
        )?;

        self.actions.aim = self.make_action("aim_pose", "Aim Pose", XR_ACTION_TYPE_POSE_INPUT)?;
        self.actions.grip =
            self.make_action("grip_pose", "Grip Pose", XR_ACTION_TYPE_POSE_INPUT)?;
        self.actions.select = self.make_action("select", "Select", XR_ACTION_TYPE_BOOLEAN_INPUT)?;
        self.actions.trigger =
            self.make_action("trigger_value", "Trigger", XR_ACTION_TYPE_FLOAT_INPUT)?;
        self.actions.back = self.make_action("back", "Back", XR_ACTION_TYPE_BOOLEAN_INPUT)?;
        self.actions.stick =
            self.make_action("thumbstick", "Thumbstick", XR_ACTION_TYPE_VECTOR2F_INPUT)?;
        // The rest of the input works without vibration, so a runtime may refuse it.
        self.actions.haptic = self
            .make_action(
                "hand_haptics",
                "Hand Haptics",
                XR_ACTION_TYPE_VIBRATION_OUTPUT,
            )
            .unwrap_or(null_mut());

        let Actions {
            aim,
            grip,
            select,
            trigger,
            back,
            stick,
            haptic,
            ..
        } = self.actions;
        let bind = |inputs: &[(Handle, &str)]| -> Result<Vec<XrActionSuggestedBinding>> {
            let known = inputs.iter().filter(|(action, _)| !action.is_null());
            known
                .map(|&(action, input)| {
                    let binding = to_path(&format!("/user/hand/{input}"))?;
                    Ok(XrActionSuggestedBinding { action, binding })
                })
                .collect()
        };
        let touch = bind(&[
            (grip, "left/input/grip/pose"),
            (aim, "left/input/aim/pose"),
            (trigger, "left/input/trigger/value"),
            (stick, "left/input/thumbstick"),
            (haptic, "left/output/haptic"),
            (grip, "right/input/grip/pose"),
            (aim, "right/input/aim/pose"),
            (trigger, "right/input/trigger/value"),
            (stick, "right/input/thumbstick"),
            (haptic, "right/output/haptic"),
            (back, "left/input/menu/click"),
            (back, "right/input/b/click"),
        ])?;
        let simple = bind(&[
            (aim, "left/input/aim/pose"),
            (aim, "right/input/aim/pose"),
            (grip, "left/input/grip/pose"),
            (grip, "right/input/grip/pose"),
            (select, "left/input/select/click"),
            (select, "right/input/select/click"),
            (back, "left/input/menu/click"),
            (haptic, "left/output/haptic"),
            (haptic, "right/output/haptic"),
        ])?;
        let suggest: SuggestBindings =
            unsafe { self.load(c"xrSuggestInteractionProfileBindings")? };
        let simple_controller = to_path("/interaction_profiles/khr/simple_controller")?;
        let profiles = self.touch_profiles.iter().map(|&profile| (profile, &touch));
        let mut accepted = false;
        for (profile, bindings) in profiles.chain([(simple_controller, &simple)]) {
            let suggest = |bindings: &[XrActionSuggestedBinding]| {
                let info = XrInteractionProfileSuggestedBinding {
                    ty: XR_TYPE_INTERACTION_PROFILE_SUGGESTED_BINDING,
                    next: null(),
                    interaction_profile: profile,
                    count_suggested_bindings: bindings.len() as u32,
                    suggested_bindings: bindings.as_ptr(),
                };
                unsafe { suggest(instance, &info) >= 0 }
            };
            accepted |= suggest(bindings) || {
                // Some runtimes reject a profile when they lack its output
                // binding. Retry the same input profile without haptics.
                let mut inputs = bindings.clone();
                inputs.retain(|binding| binding.action != haptic);
                inputs.len() < bindings.len() && suggest(&inputs)
            };
        }
        if !accepted {
            bail!("OpenXR runtime rejected Oculus Touch and simple-controller bindings");
        }

        let create_space: CreateActionSpace = unsafe { self.load(c"xrCreateActionSpace")? };
        for (i, hand) in hands.into_iter().enumerate() {
            let info = XrActionSpaceCreateInfo {
                ty: XR_TYPE_ACTION_SPACE_CREATE_INFO,
                next: null(),
                action: aim,
                subaction_path: hand,
                pose_in_action_space: identity_pose(),
            };
            check(
                unsafe { create_space(self.session, &info, &mut self.actions.spaces[i]) },
                "xrCreateActionSpace(aim)",
            )?;
            let info = XrActionSpaceCreateInfo {
                action: grip,
                ..info
            };
            check(
                unsafe { create_space(self.session, &info, &mut self.actions.grip_spaces[i]) },
                "xrCreateActionSpace(grip)",
            )?;
        }
        let attach: AttachActionSets = unsafe { self.load(c"xrAttachSessionActionSets")? };
        let info = XrSessionActionSetsAttachInfo {
            ty: XR_TYPE_SESSION_ACTION_SETS_ATTACH_INFO,
            next: null(),
            count_action_sets: 1,
            action_sets: &self.actions.set,
        };
        check(
            unsafe { attach(self.session, &info) },
            "xrAttachSessionActionSets",
        )?;
        self.profiles_dirty = true;
        Ok(())
    }

    fn make_action(&self, name: &str, localized: &str, action_type: i32) -> Result<Handle> {
        let create: CreateAction = unsafe { self.load(c"xrCreateAction")? };
        let hands = &self.actions.hands;
        let mut info = XrActionCreateInfo {
            ty: XR_TYPE_ACTION_CREATE_INFO,
            next: null(),
            action_name: [0; 64],
            action_type,
            count_subaction_paths: hands.len() as u32,
            subaction_paths: hands.as_ptr(),
            localized_action_name: [0; 128],
        };
        copy_cstr(&mut info.action_name, name);
        copy_cstr(&mut info.localized_action_name, localized);
        let mut action = null_mut();
        check(
            unsafe { create(self.actions.set, &info, &mut action) },
            "xrCreateAction",
        )?;
        Ok(action)
    }

    fn create_swapchains(&mut self) -> Result<()> {
        let list_views: EnumerateViewConfigViews =
            unsafe { self.load(c"xrEnumerateViewConfigurationViews")? };
        let mut views = [XrViewConfigurationView {
            ty: XR_TYPE_VIEW_CONFIGURATION_VIEW,
            next: null_mut(),
            recommended_image_rect_width: 0,
            max_image_rect_width: 0,
            recommended_image_rect_height: 0,
            max_image_rect_height: 0,
            recommended_swapchain_sample_count: 1,
            max_swapchain_sample_count: 1,
        }; 2];
        let mut count = 0;
        check(
            unsafe {
                list_views(
                    self.instance,
                    self.system_id,
                    XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO,
                    views.len() as u32,
                    &mut count,
                    views.as_mut_ptr(),
                )
            },
            "xrEnumerateViewConfigurationViews",
        )?;
        let list_formats: EnumerateSwapchainFormats =
            unsafe { self.load(c"xrEnumerateSwapchainFormats")? };
        let formats = enumerate(
            "xrEnumerateSwapchainFormats",
            0,
            |len, count, items| unsafe { list_formats(self.session, len, count, items) },
        )?;
        let srgb = i64::from(GL_SRGB8_ALPHA8);
        let format = [srgb, i64::from(GL_RGBA8)]
            .into_iter()
            .find(|format| formats.contains(format))
            .context("runtime offers neither GL_SRGB8_ALPHA8 nor GL_RGBA8")?;
        let create: CreateSwapchain = unsafe { self.load(c"xrCreateSwapchain")? };
        let list_images: EnumerateSwapchainImages =
            unsafe { self.load(c"xrEnumerateSwapchainImages")? };
        for view in views {
            let width = view.recommended_image_rect_width;
            let height = view.recommended_image_rect_height;
            ensure!(
                width > 0 && height > 0,
                "OpenXR reported a zero-sized eye image"
            );
            let info = XrSwapchainCreateInfo {
                ty: XR_TYPE_SWAPCHAIN_CREATE_INFO,
                next: null(),
                create_flags: 0,
                usage_flags: XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT
                    | XR_SWAPCHAIN_USAGE_SAMPLED_BIT,
                format,
                sample_count: 1,
                width,
                height,
                face_count: 1,
                array_size: 1,
                mip_count: 1,
            };
            let mut handle = null_mut();
            check(
                unsafe { create(self.session, &info, &mut handle) },
                "xrCreateSwapchain",
            )?;
            let images = enumerate(
                "xrEnumerateSwapchainImages",
                XrSwapchainImageOpenGLKHR {
                    ty: XR_TYPE_SWAPCHAIN_IMAGE_OPENGL_KHR,
                    next: null_mut(),
                    image: 0,
                },
                |len, count, items| unsafe { list_images(handle, len, count, items.cast()) },
            )?;
            self.swapchains.push(Swapchain {
                handle,
                complete: vec![false; images.len()],
                images,
                width: width as i32,
                height: height as i32,
                srgb: format == srgb,
            });
        }
        let gl = unsafe { Gl::load() }.context("OpenGL entry point missing")?;
        unsafe {
            (gl.gen_framebuffers)(1, &mut self.framebuffer);
            (gl.gen_renderbuffers)(2, self.depth.as_mut_ptr());
            ensure!(
                self.framebuffer != 0 && !self.depth.contains(&0),
                "could not allocate OpenGL framebuffer/depth renderbuffers"
            );
            for (eye, depth) in self.swapchains.iter().zip(self.depth) {
                (gl.bind_renderbuffer)(GL_RENDERBUFFER, depth);
                (gl.renderbuffer_storage_multisample)(
                    GL_RENDERBUFFER,
                    0,
                    GL_DEPTH_COMPONENT24,
                    eye.width,
                    eye.height,
                );
            }
            (gl.bind_renderbuffer)(GL_RENDERBUFFER, 0);
        }
        self.gl = Some(gl);
        Ok(())
    }

    /// Vibrates the controller of one hand, 0 for left and 1 for right. Zero
    /// strength stops its current pulse. Errors are ignored, because the game
    /// works without vibration.
    pub fn haptic(&self, hand: usize, seconds: f32, strength: f32) {
        if !self.session_running || self.actions.haptic.is_null() {
            return;
        }
        let action = XrHapticActionInfo {
            ty: XR_TYPE_HAPTIC_ACTION_INFO,
            next: null(),
            action: self.actions.haptic,
            subaction_path: self.actions.hands[hand],
        };
        if strength == 0. {
            if let Ok(stop) = unsafe { self.load::<StopHapticFeedback>(c"xrStopHapticFeedback") } {
                unsafe { stop(self.session, &action) };
            }
            return;
        }
        let vibration = XrHapticVibration {
            ty: XR_TYPE_HAPTIC_VIBRATION,
            next: null(),
            duration: (seconds as f64 * 1e9).round() as i64,
            // Unity's frequencies are normalized and OpenXR's are in hertz.
            frequency: XR_FREQUENCY_UNSPECIFIED,
            amplitude: strength,
        };
        if let Ok(apply) = unsafe { self.load::<ApplyHapticFeedback>(c"xrApplyHapticFeedback") } {
            unsafe { apply(self.session, &action, (&raw const vibration).cast()) };
        }
    }

    fn query_device(&self) -> Device {
        type SystemFn =
            unsafe extern "system" fn(Handle, u64, *mut XrSystemProperties) -> ResultCode;
        type InstanceFn =
            unsafe extern "system" fn(Handle, *mut XrInstanceProperties) -> ResultCode;
        fn label(bytes: &[u8]) -> String {
            let name = bytes.split(|b| *b == 0).next().unwrap_or_default();
            String::from_utf8_lossy(name)
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .collect()
        }
        let mut device = Device::default();
        unsafe {
            if let Ok(get) = self.load::<SystemFn>(c"xrGetSystemProperties") {
                let mut props: XrSystemProperties = std::mem::zeroed();
                props.ty = XR_TYPE_SYSTEM_PROPERTIES;
                if get(self.instance, self.system_id, &mut props) >= 0 {
                    device.headset = label(&props.name);
                }
            }
            if let Ok(get) = self.load::<InstanceFn>(c"xrGetInstanceProperties") {
                let mut props: XrInstanceProperties = std::mem::zeroed();
                props.ty = XR_TYPE_INSTANCE_PROPERTIES;
                if get(self.instance, &mut props) >= 0 {
                    device.runtime = label(&props.name);
                }
            }
        }
        if device.runtime.to_ascii_lowercase().contains("steam") {
            device.steam_hmd = devices::steam_hmd();
        }
        device
    }

    /// Runs one OpenXR frame. `update` runs once with stage-space head and
    /// controller poses. `draw` runs once for each eye when the runtime asks
    /// for rendering, with that eye's stage-space pose, raw FOV, and size.
    pub fn frame(
        &mut self,
        update: impl FnOnce(&Self, [Option<Pose>; 2], Pose, Buttons),
        draw: impl FnMut(Pose, [f32; 4], i32, i32, Destination),
    ) -> Result<bool> {
        self.poll_events()?;
        if self.exit_requested {
            return Ok(false);
        }
        if !self.session_running {
            std::thread::sleep(std::time::Duration::from_millis(10));
            update(self, [None; 2], Pose::default(), Buttons::default());
            return Ok(true);
        }

        let wait: WaitFrame = unsafe { self.load(c"xrWaitFrame")? };
        let begin: BeginFrame = unsafe { self.load(c"xrBeginFrame")? };
        let end: EndFrame = unsafe { self.load(c"xrEndFrame")? };
        let wait_info = XrFrameWaitInfo {
            ty: XR_TYPE_FRAME_WAIT_INFO,
            next: null(),
        };
        let begin_info = XrFrameBeginInfo {
            ty: XR_TYPE_FRAME_BEGIN_INFO,
            next: null(),
        };
        let mut state = XrFrameState {
            ty: XR_TYPE_FRAME_STATE,
            next: null_mut(),
            predicted_display_time: 0,
            predicted_display_period: 0,
            should_render: 0,
        };
        check(
            unsafe { wait(self.session, &wait_info, &mut state) },
            "xrWaitFrame",
        )?;
        check(unsafe { begin(self.session, &begin_info) }, "xrBeginFrame")?;
        // Every frame that began has to end. One that failed shows nothing.
        let time = state.predicted_display_time;
        let views = self.draw_eyes(time, state.should_render != 0, update, draw);
        let shown = views.as_ref().ok().and_then(Option::as_ref);
        let layer = shown.map(|views| XrCompositionLayerProjection {
            ty: XR_TYPE_COMPOSITION_LAYER_PROJECTION,
            next: null(),
            layer_flags: 0,
            space: self.stage,
            view_count: views.len() as u32,
            views: views.as_ptr(),
        });
        let layer_ptr: *const c_void = layer
            .as_ref()
            .map_or(null(), |layer| std::ptr::from_ref(layer).cast());
        let end_info = XrFrameEndInfo {
            ty: XR_TYPE_FRAME_END_INFO,
            next: null(),
            display_time: time,
            environment_blend_mode: XR_ENVIRONMENT_BLEND_MODE_OPAQUE,
            layer_count: u32::from(layer.is_some()),
            layers: &layer_ptr,
        };
        let ended = unsafe { end(self.session, &end_info) };
        views?;
        check(ended, "xrEndFrame")?;
        Ok(true)
    }

    /// Reads the tracking, lets the game go on and draws both eyes. Returns
    /// nothing when the runtime wants no pictures or doesn't know the view.
    fn draw_eyes(
        &mut self,
        time: i64,
        visible: bool,
        update: impl FnOnce(&Self, [Option<Pose>; 2], Pose, Buttons),
        draw: impl FnMut(Pose, [f32; 4], i32, i32, Destination),
    ) -> Result<Option<[XrCompositionLayerProjectionView; 2]>> {
        // Block on compositor-owned images before locating any tracked spaces.
        // Keep a single display time for input, scoring, recording and both eyes.
        let eyes = visible.then(|| self.ready_eyes()).transpose()?;
        let locate: LocateViews = unsafe { self.load(c"xrLocateViews")? };
        let info = XrViewLocateInfo {
            ty: XR_TYPE_VIEW_LOCATE_INFO,
            next: null(),
            view_configuration_type: XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO,
            display_time: time,
            space: self.stage,
        };
        let mut state = XrViewState {
            ty: XR_TYPE_VIEW_STATE,
            next: null_mut(),
            view_state_flags: 0,
        };
        let mut count = 0;
        let mut views = [XrView {
            ty: XR_TYPE_VIEW,
            next: null_mut(),
            pose: XrPosef::default(),
            fov: XrFovf::default(),
        }; 2];
        check(
            unsafe {
                locate(
                    self.session,
                    &info,
                    &mut state,
                    2,
                    &mut count,
                    views.as_mut_ptr(),
                )
            },
            "xrLocateViews",
        )?;
        let flags = XR_VIEW_STATE_ORIENTATION_VALID_BIT | XR_VIEW_STATE_POSITION_VALID_BIT;
        let located = count == 2 && state.view_state_flags & flags == flags;
        let (controllers, head, buttons) = self.locate_input(time, visible && located)?;
        update(self, controllers, head, buttons);
        let Some(eyes) = eyes.filter(|_| located) else {
            return Ok(None);
        };
        self.render_views(&views, eyes, draw)?;
        Ok(Some(std::array::from_fn(|i| {
            let (view, eye) = (views[i], &self.swapchains[i]);
            XrCompositionLayerProjectionView {
                ty: XR_TYPE_COMPOSITION_LAYER_PROJECTION_VIEW,
                next: null(),
                pose: view.pose,
                fov: view.fov,
                sub_image: XrSwapchainSubImage {
                    swapchain: eye.handle,
                    image_rect: XrRect2Di {
                        offset: XrOffset2Di { x: 0, y: 0 },
                        extent: XrExtent2Di {
                            width: eye.width,
                            height: eye.height,
                        },
                    },
                    image_array_index: 0,
                },
            }
        })))
    }

    fn poll_events(&mut self) -> Result<()> {
        let poll: PollEvent = unsafe { self.load(c"xrPollEvent")? };
        loop {
            let mut event = XrEventDataBuffer {
                ty: XR_TYPE_EVENT_DATA_BUFFER,
                next: null_mut(),
                payload: [0; 2048],
            };
            let result = unsafe { poll(self.instance, &mut event) };
            if result == XR_EVENT_UNAVAILABLE {
                return Ok(());
            }
            check(result, "xrPollEvent")?;
            match event.ty {
                XR_TYPE_EVENT_DATA_INSTANCE_LOSS_PENDING => self.exit_requested = true,
                XR_TYPE_EVENT_DATA_INTERACTION_PROFILE_CHANGED => self.profiles_dirty = true,
                XR_TYPE_EVENT_DATA_REFERENCE_SPACE_CHANGE_PENDING => {
                    let changed =
                        (&raw const event).cast::<XrEventDataReferenceSpaceChangePending>();
                    self.floor.queue(unsafe { &*changed });
                }
                XR_TYPE_EVENT_DATA_SESSION_STATE_CHANGED => {
                    let changed = (&raw const event).cast::<XrEventDataSessionStateChanged>();
                    match unsafe { (*changed).state } {
                        XR_SESSION_STATE_READY => {
                            let begin: BeginSession = unsafe { self.load(c"xrBeginSession")? };
                            let info = XrSessionBeginInfo {
                                ty: XR_TYPE_SESSION_BEGIN_INFO,
                                next: null(),
                                primary_view_configuration_type:
                                    XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO,
                            };
                            check(unsafe { begin(self.session, &info) }, "xrBeginSession")?;
                            self.session_running = true;
                        }
                        XR_SESSION_STATE_FOCUSED => {
                            self.profiles_dirty = true;
                            self.floor.interrupted();
                        }
                        XR_SESSION_STATE_STOPPING => {
                            let end: EndSession = unsafe { self.load(c"xrEndSession")? };
                            check(unsafe { end(self.session) }, "xrEndSession")?;
                            self.session_running = false;
                            self.touch_hands = [false; 2];
                        }
                        XR_SESSION_STATE_EXITING | XR_SESSION_STATE_LOSS_PENDING => {
                            self.exit_requested = true;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    fn locate_input(
        &mut self,
        time: i64,
        visible: bool,
    ) -> Result<([Option<Pose>; 2], Pose, Buttons)> {
        let sync: SyncActions = unsafe { self.load(c"xrSyncActions")? };
        let active = XrActiveActionSet {
            action_set: self.actions.set,
            subaction_path: 0,
        };
        let info = XrActionsSyncInfo {
            ty: XR_TYPE_ACTIONS_SYNC_INFO,
            next: null(),
            count_active_action_sets: 1,
            active_action_sets: &active,
        };
        let result = unsafe { sync(self.session, &info) };
        check(result, "xrSyncActions")?;
        // A focused sync updates both the current profiles and bound inputs.
        let focused = result == 0;
        if focused && self.profiles_dirty {
            self.refresh_controllers();
            self.profiles_dirty = false;
        }
        let locate: LocateSpace = unsafe { self.load(c"xrLocateSpace")? };
        let locate = |space: Handle| {
            let mut location = XrSpaceLocation {
                ty: XR_TYPE_SPACE_LOCATION,
                next: null_mut(),
                location_flags: 0,
                pose: XrPosef::default(),
            };
            let result = unsafe { locate(space, self.stage, time, &mut location) };
            (result, location)
        };
        let input = |action: Handle, hand: usize| XrActionStateGetInfo {
            ty: XR_TYPE_ACTION_STATE_GET_INFO,
            next: null(),
            action,
            subaction_path: self.actions.hands[hand],
        };
        let get_pose: GetActionStatePose = unsafe { self.load(c"xrGetActionStatePose")? };
        let poses = |action: Handle, spaces: [Handle; 2]| -> Result<_> {
            let mut hands = [None; 2];
            let mut tracked = [false; 2];
            for i in 0..2 {
                let mut state = XrActionStatePose {
                    ty: XR_TYPE_ACTION_STATE_POSE,
                    next: null_mut(),
                    is_active: 0,
                };
                check(
                    unsafe { get_pose(self.session, &input(action, i), &mut state) },
                    "xrGetActionStatePose",
                )?;
                if state.is_active == 0 {
                    continue;
                }
                let (result, location) = locate(spaces[i]);
                check(result, "xrLocateSpace(controller)")?;
                if location.location_flags & POSE_VALID == POSE_VALID {
                    hands[i] = Some(from_xr_pose(location.pose));
                    tracked[i] =
                        location.location_flags & XR_SPACE_LOCATION_POSITION_TRACKED_BIT != 0;
                }
            }
            Ok((hands, tracked))
        };
        let (result, seen) = locate(self.head);
        check(result, "xrLocateSpace(head)")?;
        let head_valid = seen.location_flags & POSE_VALID == POSE_VALID;
        let tracked = visible
            && focused
            && head_valid
            && seen.location_flags & XR_SPACE_LOCATION_POSITION_TRACKED_BIT != 0;
        let local_y = if tracked && !self.local.is_null() {
            let (result, local) = locate(self.local);
            let flags =
                XR_SPACE_LOCATION_POSITION_VALID_BIT | XR_SPACE_LOCATION_POSITION_TRACKED_BIT;
            (result == 0 && local.location_flags & flags == flags).then_some(local.pose.position.y)
        } else {
            None
        };
        self.floor.frame(time, tracked, local_y);
        let head = if head_valid {
            self.floor.pose(from_xr_pose(seen.pose))
        } else {
            Pose::default()
        };

        let get_bool: GetActionStateBoolean = unsafe { self.load(c"xrGetActionStateBoolean")? };
        let get_float: GetActionStateFloat = unsafe { self.load(c"xrGetActionStateFloat")? };
        let get_vec: GetActionStateVector2f = unsafe { self.load(c"xrGetActionStateVector2f")? };
        let pressed = |action: Handle, hand: usize| -> Result<bool> {
            let mut state = XrActionStateBoolean {
                ty: XR_TYPE_ACTION_STATE_BOOLEAN,
                next: null_mut(),
                current_state: 0,
                changed_since_last_sync: 0,
                last_change_time: 0,
                is_active: 0,
            };
            check(
                unsafe { get_bool(self.session, &input(action, hand), &mut state) },
                "xrGetActionStateBoolean",
            )?;
            Ok(state.is_active != 0 && state.current_state != 0)
        };
        let mut buttons = Buttons {
            head_tracked: tracked
                && seen.location_flags & XR_SPACE_LOCATION_ORIENTATION_TRACKED_BIT != 0,
            ..Default::default()
        };
        let mut sticks = [(false, XrVector2f::default()); 2];
        for (i, candidate) in sticks.iter_mut().enumerate() {
            let mut trigger = XrActionStateFloat {
                ty: XR_TYPE_ACTION_STATE_FLOAT,
                next: null_mut(),
                current_state: 0.,
                changed_since_last_sync: 0,
                last_change_time: 0,
                is_active: 0,
            };
            check(
                unsafe { get_float(self.session, &input(self.actions.trigger, i), &mut trigger) },
                "xrGetActionStateFloat(trigger)",
            )?;
            buttons.select[i] = pressed(self.actions.select, i)?
                || (trigger.is_active != 0 && trigger.current_state >= 0.5);
            buttons.back |= pressed(self.actions.back, i)?;
            let mut stick = XrActionStateVector2f {
                ty: XR_TYPE_ACTION_STATE_VECTOR2F,
                next: null_mut(),
                current_state: XrVector2f::default(),
                changed_since_last_sync: 0,
                last_change_time: 0,
                is_active: 0,
            };
            check(
                unsafe { get_vec(self.session, &input(self.actions.stick, i), &mut stick) },
                "xrGetActionStateVector2f(thumbstick)",
            )?;
            *candidate = (stick.is_active != 0, stick.current_state);
        }
        let (hand, stick) = strongest_active_stick(sticks);
        buttons.stick_hand = hand;
        buttons.x = stick.x;
        buttons.y = stick.y;
        let (hands, _) = poses(self.actions.aim, self.actions.spaces)?;
        let (grips, grip_tracked) = poses(self.actions.grip, self.actions.grip_spaces)?;
        let hands = hands.map(|hand| hand.map(|p| self.floor.pose(p)));
        buttons.grips = grips.map(|hand| hand.map(|p| self.floor.pose(p)));
        buttons.grip_tracked = grip_tracked.map(|active| active && tracked);
        Ok((hands, head, buttons))
    }

    fn ready_eyes(&self) -> Result<[ReadyEye; 2]> {
        let acquire: AcquireSwapchainImage = unsafe { self.load(c"xrAcquireSwapchainImage")? };
        let wait: WaitSwapchainImage = unsafe { self.load(c"xrWaitSwapchainImage")? };
        let release: ReleaseSwapchainImage = unsafe { self.load(c"xrReleaseSwapchainImage")? };
        let ready = |sc: &Swapchain| -> Result<ReadyEye> {
            let mut index = 0;
            let acquired = unsafe {
                acquire(
                    sc.handle,
                    &XrSwapchainImageAcquireInfo {
                        ty: XR_TYPE_SWAPCHAIN_IMAGE_ACQUIRE_INFO,
                        next: null(),
                    },
                    &mut index,
                )
            };
            check(acquired, "xrAcquireSwapchainImage")?;
            let wait_result = unsafe {
                wait(
                    sc.handle,
                    &XrSwapchainImageWaitInfo {
                        ty: XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO,
                        next: null(),
                        timeout: XR_INFINITE_DURATION,
                    },
                )
            };
            check(wait_result, "xrWaitSwapchainImage")?;
            ensure!(wait_result == 0, "OpenXR image wait timed out");
            let eye = ReadyEye {
                swapchain: sc.handle,
                index: index as usize,
                release,
            };
            ensure!(
                eye.index < sc.images.len(),
                "Invalid OpenXR swapchain index {index}"
            );
            Ok(eye)
        };
        Ok([ready(&self.swapchains[0])?, ready(&self.swapchains[1])?])
    }

    fn render_views(
        &mut self,
        views: &[XrView; 2],
        mut eyes: [ReadyEye; 2],
        mut draw: impl FnMut(Pose, [f32; 4], i32, i32, Destination),
    ) -> Result<()> {
        let gl = self.gl.context("OpenGL functions were not initialized")?;
        // Reading GL state back here waits for the driver to catch up,
        // which costs tens of microseconds per frame. The app keeps the
        // window framebuffer bound between frames and every view sets its
        // own viewport, so neither is saved.
        let mut output = Ok(());
        for (i, view) in views.iter().enumerate() {
            let sc = &mut self.swapchains[i];
            let index = eyes[i].index;
            unsafe {
                (gl.bind_framebuffer)(GL_FRAMEBUFFER, self.framebuffer);
                (gl.framebuffer_texture_2d)(
                    GL_FRAMEBUFFER,
                    GL_COLOR_ATTACHMENT0,
                    GL_TEXTURE_2D,
                    sc.images[index].image,
                    0,
                );
                (gl.framebuffer_renderbuffer)(
                    GL_FRAMEBUFFER,
                    GL_DEPTH_ATTACHMENT,
                    GL_RENDERBUFFER,
                    self.depth[i],
                );
            }
            if !sc.complete[index] {
                let status = unsafe { (gl.check_framebuffer_status)(GL_FRAMEBUFFER) };
                if status != GL_FRAMEBUFFER_COMPLETE {
                    output = Err(anyhow!(
                        "OpenXR eye framebuffer is incomplete (0x{status:04x})"
                    ));
                    break;
                }
                sc.complete[index] = true;
            }
            unsafe { glViewport(0, 0, sc.width, sc.height) };
            draw(
                // Adjust only the game camera. The compositor takes the original
                // view pose in the same space supplied to xrLocateViews.
                self.floor.pose(from_xr_pose(view.pose)),
                [
                    view.fov.angle_left,
                    view.fov.angle_right,
                    view.fov.angle_down,
                    view.fov.angle_up,
                ],
                sc.width,
                sc.height,
                Destination::Framebuffer {
                    id: self.framebuffer,
                    srgb: sc.srgb,
                },
            );
        }
        // Submit both eyes at once, then hand them to the runtime.
        unsafe {
            (gl.bind_framebuffer)(GL_FRAMEBUFFER, 0);
            glFlush();
        }
        output?;
        for eye in &mut eyes {
            eye.finish()?;
        }
        Ok(())
    }
}

impl Drop for Xr {
    fn drop(&mut self) {
        unsafe {
            if let Some(gl) = self.gl {
                (gl.delete_framebuffers)(1, &self.framebuffer);
                (gl.delete_renderbuffers)(2, self.depth.as_ptr());
            }
            // Whatever an early error left out is still null.
            let destroy = |name: &'static CStr, handles: &[Handle]| {
                if let Ok(destroy) = self.load::<DestroyHandle>(name) {
                    for &handle in handles.iter().filter(|handle| !handle.is_null()) {
                        destroy(handle);
                    }
                }
            };
            destroy(c"xrDestroySpace", &self.actions.spaces);
            destroy(c"xrDestroySpace", &self.actions.grip_spaces);
            destroy(c"xrDestroySpace", &[self.head, self.local, self.stage]);
            for swapchain in &self.swapchains {
                destroy(c"xrDestroySwapchain", &[swapchain.handle]);
            }
            destroy(c"xrDestroySession", &[self.session]);
            destroy(c"xrDestroyActionSet", &[self.actions.set]);
            destroy(c"xrDestroyInstance", &[self.instance]);
            FreeLibrary(self.loader);
        }
    }
}

fn strongest_active_stick(candidates: [(bool, XrVector2f); 2]) -> (usize, XrVector2f) {
    let mut selected = (0, XrVector2f::default());
    let mut greatest_deflection = -1.0;
    for (hand, (active, stick)) in candidates.into_iter().enumerate() {
        let deflection = stick.x * stick.x + stick.y * stick.y;
        if active && deflection > greatest_deflection {
            selected = (hand, stick);
            greatest_deflection = deflection;
        }
    }
    selected
}

fn check(code: ResultCode, operation: &str) -> Result<()> {
    match code {
        0.. => Ok(()),
        -51 => bail!(
            "{operation}: XR_ERROR_RUNTIME_UNAVAILABLE (-51). \
             Start the active PC OpenXR runtime and connect the headset."
        ),
        -35 => bail!("{operation}: no headset is available to the OpenXR runtime (-35)"),
        _ => bail!("{operation} failed with OpenXR result {code}"),
    }
}

/// Asks the runtime how many items it has and then for the items.
fn enumerate<T: Clone>(
    operation: &str,
    empty: T,
    call: impl Fn(u32, *mut u32, *mut T) -> ResultCode,
) -> Result<Vec<T>> {
    let mut count = 0;
    check(call(0, &mut count, null_mut()), operation)?;
    let mut items = vec![empty; count as usize];
    check(call(count, &mut count, items.as_mut_ptr()), operation)?;
    Ok(items)
}

/// The last character stays zero.
fn copy_cstr<const N: usize>(dst: &mut [c_char; N], value: &str) {
    for (to, from) in dst[..N - 1].iter_mut().zip(value.bytes()) {
        *to = from as c_char;
    }
}
fn identity_pose() -> XrPosef {
    XrPosef {
        orientation: XrQuaternionf {
            x: 0.,
            y: 0.,
            z: 0.,
            w: 1.,
        },
        position: XrVector3f::default(),
    }
}

fn from_xr_pose(p: XrPosef) -> Pose {
    Pose {
        q: [
            p.orientation.x,
            p.orientation.y,
            p.orientation.z,
            p.orientation.w,
        ],
        p: V(p.position.x, p.position.y, p.position.z),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;

    #[test]
    fn structs_match_openxr_64_bit_abi() {
        assert_eq!(size_of::<XrHapticActionInfo>(), 32);
        assert_eq!(offset_of!(XrHapticActionInfo, next), 8);
        assert_eq!(offset_of!(XrHapticActionInfo, action), 16);
        assert_eq!(offset_of!(XrHapticActionInfo, subaction_path), 24);

        assert_eq!(size_of::<XrHapticVibration>(), 32);
        assert_eq!(offset_of!(XrHapticVibration, duration), 16);
        assert_eq!(offset_of!(XrHapticVibration, frequency), 24);
        assert_eq!(offset_of!(XrHapticVibration, amplitude), 28);

        assert_eq!(size_of::<XrInteractionProfileState>(), 24);
        assert_eq!(
            offset_of!(XrInteractionProfileState, interaction_profile),
            16
        );
    }

    #[test]
    fn thumbstick_selection_uses_greatest_active_deflection() {
        let (hand, selected) = strongest_active_stick([
            (true, XrVector2f { x: 0.3, y: 0.4 }),
            (true, XrVector2f { x: 0.0, y: -0.9 }),
        ]);
        assert_eq!(hand, 1);
        assert_eq!(selected.x, 0.0);
        assert_eq!(selected.y, -0.9);

        let (hand, selected) = strongest_active_stick([
            (true, XrVector2f { x: 0.8, y: 0.0 }),
            (false, XrVector2f { x: 0.0, y: 1.0 }),
        ]);
        assert_eq!(hand, 0);
        assert_eq!(selected.x, 0.8);
        assert_eq!(selected.y, 0.0);
    }
}
