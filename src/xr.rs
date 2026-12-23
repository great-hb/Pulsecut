#![cfg(target_os = "windows")]

//! Small, dynamically loaded OpenXR + WGL backend.
//!
//! The module intentionally owns the OpenXR session and submits one OpenGL
//! swapchain per eye. The caller keeps ownership of the window, WGL context,
//! and all scene rendering.

mod devices;
mod floor;
use crate::draw::msaa::Destination;
use crate::math::{Pose, V};
use anyhow::{anyhow, bail, ensure, Context, Result};
use floor::Floor;
use std::ffi::{c_char, c_void, CStr, CString, OsStr};
use std::mem::transmute_copy;
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use winapi::shared::minwindef::HMODULE;
use winapi::shared::windef::{HDC, HGLRC};
use winapi::um::libloaderapi::{FreeLibrary, GetModuleHandleW, GetProcAddress, LoadLibraryW};
use winapi::um::wingdi::{wglGetCurrentContext, wglGetCurrentDC, wglGetProcAddress};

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

const GL_FRAMEBUFFER: u32 = 0x8D40;
const GL_RENDERBUFFER: u32 = 0x8D41;
const GL_RENDERBUFFER_BINDING: u32 = 0x8CA7;
const GL_COLOR_ATTACHMENT0: u32 = 0x8CE0;
const GL_DEPTH_ATTACHMENT: u32 = 0x8D00;
const GL_DEPTH_COMPONENT24: u32 = 0x81A6;
const GL_TEXTURE_2D: u32 = 0x0DE1;
const GL_FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;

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
struct XrEventDataInteractionProfileChanged {
    ty: i32,
    next: *const c_void,
    session: Handle,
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
type DestroyActionSet = unsafe extern "system" fn(Handle) -> ResultCode;

type GlGetIntegerv = unsafe extern "system" fn(u32, *mut i32);
type GlBindFramebuffer = unsafe extern "system" fn(u32, u32);
type GlGenFramebuffers = unsafe extern "system" fn(i32, *mut u32);
type GlDeleteFramebuffers = unsafe extern "system" fn(i32, *const u32);
type GlFramebufferTexture2D = unsafe extern "system" fn(u32, u32, u32, u32, i32);
type GlCheckFramebufferStatus = unsafe extern "system" fn(u32) -> u32;
type GlGenRenderbuffers = unsafe extern "system" fn(i32, *mut u32);
type GlBindRenderbuffer = unsafe extern "system" fn(u32, u32);
type GlRenderbufferStorage = unsafe extern "system" fn(u32, u32, i32, i32);
type GlFramebufferRenderbuffer = unsafe extern "system" fn(u32, u32, u32, u32);
type GlDeleteRenderbuffers = unsafe extern "system" fn(i32, *const u32);
type GlViewport = unsafe extern "system" fn(i32, i32, i32, i32);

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

struct Actions {
    set: Handle,
    aim: Handle,
    grip: Handle,
    select: Handle,
    trigger: Handle,
    back: Handle,
    stick: Handle,
    haptic: Handle,
    left: Path,
    right: Path,
    spaces: [Handle; 2],
    grip_spaces: [Handle; 2],
}
impl Default for Actions {
    fn default() -> Self {
        Self {
            set: null_mut(),
            aim: null_mut(),
            grip: null_mut(),
            select: null_mut(),
            trigger: null_mut(),
            back: null_mut(),
            stick: null_mut(),
            haptic: null_mut(),
            left: 0,
            right: 0,
            spaces: [null_mut(); 2],
            grip_spaces: [null_mut(); 2],
        }
    }
}
struct Swapchain {
    handle: Handle,
    images: Vec<XrSwapchainImageOpenGLKHR>,
    width: u32,
    height: u32,
    srgb: bool,
    // Images already attached and found framebuffer-complete. Attachments
    // never change afterwards, so later frames skip the status query, which
    // waits for the driver to process all queued commands.
    complete: Vec<bool>,
}

struct Gl {
    get_integer: GlGetIntegerv,
    bind_framebuffer: GlBindFramebuffer,
    gen_framebuffers: GlGenFramebuffers,
    delete_framebuffers: GlDeleteFramebuffers,
    framebuffer_texture_2d: GlFramebufferTexture2D,
    check_framebuffer: GlCheckFramebufferStatus,
    gen_renderbuffers: GlGenRenderbuffers,
    bind_renderbuffer: GlBindRenderbuffer,
    renderbuffer_storage: GlRenderbufferStorage,
    framebuffer_renderbuffer: GlFramebufferRenderbuffer,
    delete_renderbuffers: GlDeleteRenderbuffers,
    viewport: GlViewport,
    framebuffer: u32,
    depth: [u32; 2],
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

pub struct Xr {
    pub device: Device,
    loader: HMODULE,
    gipa: Option<GetInstanceProcAddr>,
    instance: Handle,
    procs:
        std::cell::RefCell<std::collections::HashMap<&'static [u8], unsafe extern "system" fn()>>,
    system_id: u64,
    session: Handle,
    stage: Handle,
    local: Handle,
    floor: Floor,
    head: Handle,
    actions: Actions,
    touch_profiles: Vec<Path>,
    active_touch_hands: [bool; 2],
    profiles_dirty: bool,
    swapchains: Vec<Swapchain>,
    gl: Option<Gl>,
    session_running: bool,
    exit_requested: bool,
}

impl Xr {
    pub fn new() -> Result<Self> {
        let mut xr = Self {
            device: Device::default(),
            loader: null_mut(),
            gipa: None,
            procs: Default::default(),
            instance: null_mut(),
            system_id: 0,
            session: null_mut(),
            stage: null_mut(),
            local: null_mut(),
            floor: Floor::default(),
            head: null_mut(),
            actions: Actions::default(),
            touch_profiles: Vec::new(),
            active_touch_hands: [false; 2],
            profiles_dirty: true,
            swapchains: Vec::new(),
            gl: None,
            session_running: false,
            exit_requested: false,
        };
        xr.initialize().context("initializing OpenXR")?;
        Ok(xr)
    }

    fn initialize(&mut self) -> Result<()> {
        let loader_path = std::env::var_os("PULSECUT_XR_LOADER").unwrap_or_else(|| {
            let local = std::env::current_exe()
                .unwrap_or_default()
                .with_file_name("openxr_loader.dll");
            if local.is_file() {
                local.into_os_string()
            } else {
                crate::library::install()
                    .join(r"Beat Saber_Data\Plugins\x86_64\openxr_loader.dll")
                    .into_os_string()
            }
        });
        let wide: Vec<u16> = loader_path.encode_wide().chain(Some(0)).collect();
        unsafe {
            self.loader = LoadLibraryW(wide.as_ptr());
        }
        if self.loader.is_null() {
            bail!("could not load OpenXR loader from {:?}", loader_path);
        }
        let raw = unsafe {
            GetProcAddress(
                self.loader,
                b"xrGetInstanceProcAddr\0".as_ptr() as *const c_char,
            )
        };
        if raw.is_null() {
            bail!("OpenXR loader has no xrGetInstanceProcAddr export");
        }
        self.gipa = Some(unsafe { transmute_copy(&raw) });

        let enumerate: EnumExtensions =
            unsafe { self.load_global(b"xrEnumerateInstanceExtensionProperties\0")? };
        let mut count = 0;
        check(
            unsafe { enumerate(null(), 0, &mut count, null_mut()) },
            "xrEnumerateInstanceExtensionProperties(count)",
        )?;
        let mut extensions = vec![
            XrExtensionProperties {
                ty: XR_TYPE_EXTENSION_PROPERTIES,
                next: null_mut(),
                extension_name: [0; 128],
                extension_version: 0
            };
            count as usize
        ];
        check(
            unsafe { enumerate(null(), count, &mut count, extensions.as_mut_ptr()) },
            "xrEnumerateInstanceExtensionProperties",
        )?;
        let supports = |name: &CStr| {
            extensions
                .iter()
                .any(|p| unsafe { CStr::from_ptr(p.extension_name.as_ptr()) == name })
        };
        if !supports(c"XR_KHR_opengl_enable") {
            bail!("OpenXR runtime does not advertise XR_KHR_opengl_enable");
        }

        let create: CreateInstance = unsafe { self.load_global(b"xrCreateInstance\0")? };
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

        let get_system: GetSystem = unsafe { self.load(b"xrGetSystem\0")? };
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
            unsafe { self.load(b"xrGetOpenGLGraphicsRequirementsKHR\0")? };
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
        let hdc = unsafe { wglGetCurrentDC() };
        let glrc = unsafe { wglGetCurrentContext() };
        if hdc.is_null() || glrc.is_null() {
            bail!("Xr::new requires a current WGL context");
        }
        let opengl_name: Vec<u16> = OsStr::new("opengl32.dll")
            .encode_wide()
            .chain(Some(0))
            .collect();
        let opengl_module = unsafe { GetModuleHandleW(opengl_name.as_ptr()) };
        if opengl_module.is_null() {
            bail!("opengl32.dll is not loaded despite the current WGL context");
        }
        self.gl = Some(unsafe { load_gl(opengl_module)? });
        let binding = XrGraphicsBindingOpenGLWin32KHR {
            ty: XR_TYPE_GRAPHICS_BINDING_OPENGL_WIN32_KHR,
            next: null(),
            hdc,
            glrc,
        };
        let sci = XrSessionCreateInfo {
            ty: XR_TYPE_SESSION_CREATE_INFO,
            next: &binding as *const _ as *const c_void,
            create_flags: 0,
            system_id: self.system_id,
        };
        let create_session: CreateSession = unsafe { self.load(b"xrCreateSession\0")? };
        check(
            unsafe { create_session(self.instance, &sci, &mut self.session) },
            "xrCreateSession",
        )?;

        self.create_spaces(floor_supported)?;
        self.create_actions()?;
        self.create_swapchains()?;
        Ok(())
    }

    unsafe fn load_global<T: Copy>(&self, name: &'static [u8]) -> Result<T> {
        let gipa = self
            .gipa
            .ok_or_else(|| anyhow!("OpenXR loader not initialized"))?;
        let mut out: VoidFn = None;
        check(
            gipa(null_mut(), name.as_ptr() as *const c_char, &mut out),
            "xrGetInstanceProcAddr(global)",
        )?;
        let out = out.ok_or_else(|| {
            anyhow!(
                "OpenXR function {} is unavailable",
                CStr::from_bytes_with_nul_unchecked(name).to_string_lossy()
            )
        })?;
        Ok(transmute_copy(&out))
    }

    unsafe fn load<T: Copy>(&self, name: &'static [u8]) -> Result<T> {
        if let Some(addr) = self.procs.borrow().get(name) {
            return Ok(transmute_copy(addr));
        }
        let gipa = self
            .gipa
            .ok_or_else(|| anyhow!("OpenXR loader not initialized"))?;
        let mut out: VoidFn = None;
        check(
            gipa(self.instance, name.as_ptr() as *const c_char, &mut out),
            "xrGetInstanceProcAddr",
        )?;
        let out = out.ok_or_else(|| {
            anyhow!(
                "OpenXR function {} is unavailable",
                CStr::from_bytes_with_nul_unchecked(name).to_string_lossy()
            )
        })?;
        self.procs.borrow_mut().insert(name, out);
        Ok(transmute_copy(&out))
    }

    fn create_spaces(&mut self, floor_supported: bool) -> Result<()> {
        let create: CreateReferenceSpace = unsafe { self.load(b"xrCreateReferenceSpace\0")? };
        let identity = XrPosef {
            orientation: XrQuaternionf {
                x: 0.,
                y: 0.,
                z: 0.,
                w: 1.,
            },
            position: XrVector3f::default(),
        };
        let mut stage_info = XrReferenceSpaceCreateInfo {
            ty: XR_TYPE_REFERENCE_SPACE_CREATE_INFO,
            next: null(),
            reference_space_type: XR_REFERENCE_SPACE_TYPE_STAGE,
            pose_in_reference_space: identity,
        };
        let mut result = unsafe { create(self.session, &stage_info, &mut self.stage) };
        if result < 0 && floor_supported {
            stage_info.reference_space_type = XR_REFERENCE_SPACE_TYPE_LOCAL_FLOOR_EXT;
            result = unsafe { create(self.session, &stage_info, &mut self.stage) };
        }
        if result < 0 {
            stage_info.reference_space_type = XR_REFERENCE_SPACE_TYPE_LOCAL;
            stage_info.pose_in_reference_space.position.y = -1.65;
            result = unsafe { create(self.session, &stage_info, &mut self.stage) };
        }
        check(result, "xrCreateReferenceSpace(STAGE/LOCAL_FLOOR/LOCAL)")?;
        self.floor.space = stage_info.reference_space_type;
        // A second, world-locked origin can reveal a floor jump across sleep.
        // It has no independent information if we're already using LOCAL.
        if self.floor.space != XR_REFERENCE_SPACE_TYPE_LOCAL {
            let local_info = XrReferenceSpaceCreateInfo {
                reference_space_type: XR_REFERENCE_SPACE_TYPE_LOCAL,
                pose_in_reference_space: identity,
                ..stage_info
            };
            let mut local = null_mut();
            if unsafe { create(self.session, &local_info, &mut local) } >= 0 {
                self.local = local;
            }
        }
        check(
            unsafe {
                create(
                    self.session,
                    &XrReferenceSpaceCreateInfo {
                        reference_space_type: XR_REFERENCE_SPACE_TYPE_VIEW,
                        pose_in_reference_space: identity,
                        ..stage_info
                    },
                    &mut self.head,
                )
            },
            "xrCreateReferenceSpace(VIEW)",
        )?;
        Ok(())
    }

    fn create_actions(&mut self) -> Result<()> {
        let string_to_path: StringToPath = unsafe { self.load(b"xrStringToPath\0")? };
        let to_path = |this: &Self, text: &str| -> Result<Path> {
            let c = CString::new(text)?;
            let mut path = 0;
            check(
                unsafe { string_to_path(this.instance, c.as_ptr(), &mut path) },
                "xrStringToPath",
            )?;
            Ok(path)
        };
        self.actions.left = to_path(self, "/user/hand/left")?;
        self.actions.right = to_path(self, "/user/hand/right")?;
        self.touch_profiles = TOUCH_PROFILE_PATHS
            .iter()
            .map(|profile| to_path(self, profile))
            .collect::<Result<Vec<_>>>()?;
        let hands = [self.actions.left, self.actions.right];
        let create_set: CreateActionSet = unsafe { self.load(b"xrCreateActionSet\0")? };
        let create_action: CreateAction = unsafe { self.load(b"xrCreateAction\0")? };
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
            unsafe { create_set(self.instance, &set_info, &mut self.actions.set) },
            "xrCreateActionSet",
        )?;

        self.actions.aim = self.make_action(
            &create_action,
            "aim_pose",
            "Aim Pose",
            XR_ACTION_TYPE_POSE_INPUT,
            &hands,
        )?;
        self.actions.grip = self.make_action(
            &create_action,
            "grip_pose",
            "Grip Pose",
            XR_ACTION_TYPE_POSE_INPUT,
            &hands,
        )?;
        self.actions.select = self.make_action(
            &create_action,
            "select",
            "Select",
            XR_ACTION_TYPE_BOOLEAN_INPUT,
            &hands,
        )?;
        self.actions.trigger = self.make_action(
            &create_action,
            "trigger_value",
            "Trigger",
            XR_ACTION_TYPE_FLOAT_INPUT,
            &hands,
        )?;
        self.actions.back = self.make_action(
            &create_action,
            "back",
            "Back",
            XR_ACTION_TYPE_BOOLEAN_INPUT,
            &hands,
        )?;
        self.actions.stick = self.make_action(
            &create_action,
            "thumbstick",
            "Thumbstick",
            XR_ACTION_TYPE_VECTOR2F_INPUT,
            &hands,
        )?;
        // Haptics are optional at runtime; retain the rest of the input setup
        // if a runtime cannot create this output action.
        self.actions.haptic = self
            .make_action(
                &create_action,
                "hand_haptics",
                "Hand Haptics",
                XR_ACTION_TYPE_VIBRATION_OUTPUT,
                &hands,
            )
            .unwrap_or(null_mut());

        let mut bindings = Vec::with_capacity(12);
        let binding_path = |s: &str| to_path(self, s);
        for suffix in ["left", "right"] {
            bindings.push(XrActionSuggestedBinding {
                action: self.actions.grip,
                binding: binding_path(&format!("/user/hand/{suffix}/input/grip/pose"))?,
            });
            bindings.push(XrActionSuggestedBinding {
                action: self.actions.aim,
                binding: binding_path(&format!("/user/hand/{suffix}/input/aim/pose"))?,
            });
            bindings.push(XrActionSuggestedBinding {
                action: self.actions.trigger,
                binding: binding_path(&format!("/user/hand/{suffix}/input/trigger/value"))?,
            });
            bindings.push(XrActionSuggestedBinding {
                action: self.actions.stick,
                binding: binding_path(&format!("/user/hand/{suffix}/input/thumbstick"))?,
            });
            if !self.actions.haptic.is_null() {
                bindings.push(XrActionSuggestedBinding {
                    action: self.actions.haptic,
                    binding: binding_path(&format!("/user/hand/{suffix}/output/haptic"))?,
                });
            }
        }
        bindings.push(XrActionSuggestedBinding {
            action: self.actions.back,
            binding: binding_path("/user/hand/left/input/menu/click")?,
        });
        bindings.push(XrActionSuggestedBinding {
            action: self.actions.back,
            binding: binding_path("/user/hand/right/input/b/click")?,
        });
        let suggest: SuggestBindings =
            unsafe { self.load(b"xrSuggestInteractionProfileBindings\0")? };
        let mut accepted = false;
        for profile in TOUCH_PROFILE_PATHS.iter().copied().chain(std::iter::once(
            "/interaction_profiles/khr/simple_controller",
        )) {
            let profile_path = binding_path(profile)?;
            let mut profile_bindings = bindings.clone();
            if profile.ends_with("simple_controller") {
                profile_bindings.clear();
                for (action, path_text) in [
                    (self.actions.aim, "/user/hand/left/input/aim/pose"),
                    (self.actions.aim, "/user/hand/right/input/aim/pose"),
                    (self.actions.grip, "/user/hand/left/input/grip/pose"),
                    (self.actions.grip, "/user/hand/right/input/grip/pose"),
                    (self.actions.select, "/user/hand/left/input/select/click"),
                    (self.actions.select, "/user/hand/right/input/select/click"),
                    (self.actions.back, "/user/hand/left/input/menu/click"),
                ] {
                    profile_bindings.push(XrActionSuggestedBinding {
                        action,
                        binding: binding_path(path_text)?,
                    });
                }
                if !self.actions.haptic.is_null() {
                    for suffix in ["left", "right"] {
                        profile_bindings.push(XrActionSuggestedBinding {
                            action: self.actions.haptic,
                            binding: binding_path(&format!("/user/hand/{suffix}/output/haptic"))?,
                        });
                    }
                }
            }
            let info = XrInteractionProfileSuggestedBinding {
                ty: XR_TYPE_INTERACTION_PROFILE_SUGGESTED_BINDING,
                next: null(),
                interaction_profile: profile_path,
                count_suggested_bindings: profile_bindings.len() as u32,
                suggested_bindings: profile_bindings.as_ptr(),
            };
            if unsafe { suggest(self.instance, &info) } >= 0 {
                accepted = true;
            } else if !self.actions.haptic.is_null() {
                // Some runtimes reject a profile when they lack its output
                // binding. Retry the same input profile without haptics.
                profile_bindings.retain(|binding| binding.action != self.actions.haptic);
                let fallback = XrInteractionProfileSuggestedBinding {
                    count_suggested_bindings: profile_bindings.len() as u32,
                    suggested_bindings: profile_bindings.as_ptr(),
                    ..info
                };
                if unsafe { suggest(self.instance, &fallback) } >= 0 {
                    accepted = true;
                }
            }
        }
        if !accepted {
            bail!("OpenXR runtime rejected Oculus Touch and simple-controller bindings");
        }

        let create_space: CreateActionSpace = unsafe { self.load(b"xrCreateActionSpace\0")? };
        for i in 0..2 {
            let info = XrActionSpaceCreateInfo {
                ty: XR_TYPE_ACTION_SPACE_CREATE_INFO,
                next: null(),
                action: self.actions.aim,
                subaction_path: hands[i],
                pose_in_action_space: identity_pose(),
            };
            check(
                unsafe { create_space(self.session, &info, &mut self.actions.spaces[i]) },
                "xrCreateActionSpace(aim)",
            )?;
            let grip_info = XrActionSpaceCreateInfo {
                action: self.actions.grip,
                ..info
            };
            check(
                unsafe { create_space(self.session, &grip_info, &mut self.actions.grip_spaces[i]) },
                "xrCreateActionSpace(grip)",
            )?;
        }
        let attach: AttachActionSets = unsafe { self.load(b"xrAttachSessionActionSets\0")? };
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
        Ok(())
    }

    fn make_action(
        &self,
        create: &CreateAction,
        name: &str,
        localized: &str,
        action_type: i32,
        hands: &[Path; 2],
    ) -> Result<Handle> {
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
        let enum_views: EnumerateViewConfigViews =
            unsafe { self.load(b"xrEnumerateViewConfigurationViews\0")? };
        let mut count = 0;
        check(
            unsafe {
                enum_views(
                    self.instance,
                    self.system_id,
                    XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO,
                    0,
                    &mut count,
                    null_mut(),
                )
            },
            "xrEnumerateViewConfigurationViews(count)",
        )?;
        if count < 2 {
            bail!("OpenXR runtime reported fewer than two stereo views");
        }
        let mut views = vec![
            XrViewConfigurationView {
                ty: XR_TYPE_VIEW_CONFIGURATION_VIEW,
                next: null_mut(),
                recommended_image_rect_width: 0,
                max_image_rect_width: 0,
                recommended_image_rect_height: 0,
                max_image_rect_height: 0,
                recommended_swapchain_sample_count: 1,
                max_swapchain_sample_count: 1
            };
            count as usize
        ];
        check(
            unsafe {
                enum_views(
                    self.instance,
                    self.system_id,
                    XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO,
                    count,
                    &mut count,
                    views.as_mut_ptr(),
                )
            },
            "xrEnumerateViewConfigurationViews",
        )?;
        let enum_formats: EnumerateSwapchainFormats =
            unsafe { self.load(b"xrEnumerateSwapchainFormats\0")? };
        let mut format_count = 0;
        check(
            unsafe { enum_formats(self.session, 0, &mut format_count, null_mut()) },
            "xrEnumerateSwapchainFormats(count)",
        )?;
        let mut formats = vec![0i64; format_count as usize];
        check(
            unsafe {
                enum_formats(
                    self.session,
                    format_count,
                    &mut format_count,
                    formats.as_mut_ptr(),
                )
            },
            "xrEnumerateSwapchainFormats",
        )?;
        let format = [0x8C43i64, 0x8058i64]
            .into_iter()
            .find(|f| formats.contains(f))
            .ok_or_else(|| anyhow!("runtime offers neither GL_SRGB8_ALPHA8 nor GL_RGBA8"))?;
        let create: CreateSwapchain = unsafe { self.load(b"xrCreateSwapchain\0")? };
        let enumerate: EnumerateSwapchainImages =
            unsafe { self.load(b"xrEnumerateSwapchainImages\0")? };
        for view in views.iter().take(2) {
            let width = view.recommended_image_rect_width;
            let height = view.recommended_image_rect_height;
            if width == 0 || height == 0 {
                bail!("OpenXR reported a zero-sized eye image");
            }
            let ci = XrSwapchainCreateInfo {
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
            let mut swapchain = null_mut();
            check(
                unsafe { create(self.session, &ci, &mut swapchain) },
                "xrCreateSwapchain",
            )?;
            let mut image_count = 0;
            check(
                unsafe { enumerate(swapchain, 0, &mut image_count, null_mut()) },
                "xrEnumerateSwapchainImages(count)",
            )?;
            let mut images = vec![
                XrSwapchainImageOpenGLKHR {
                    ty: XR_TYPE_SWAPCHAIN_IMAGE_OPENGL_KHR,
                    next: null_mut(),
                    image: 0
                };
                image_count as usize
            ];
            check(
                unsafe {
                    enumerate(
                        swapchain,
                        image_count,
                        &mut image_count,
                        images.as_mut_ptr() as *mut c_void,
                    )
                },
                "xrEnumerateSwapchainImages",
            )?;
            self.swapchains.push(Swapchain {
                handle: swapchain,
                complete: vec![false; images.len()],
                images,
                width,
                height,
                srgb: format == 0x8C43,
            });
        }
        if let Some(gl) = self.gl.as_mut() {
            let mut old_renderbuffer = 0;
            unsafe {
                (gl.get_integer)(GL_RENDERBUFFER_BINDING, &mut old_renderbuffer);
            }
            for i in 0..2 {
                let sc = &self.swapchains[i];
                unsafe {
                    (gl.bind_renderbuffer)(GL_RENDERBUFFER, gl.depth[i]);
                    (gl.renderbuffer_storage)(
                        GL_RENDERBUFFER,
                        GL_DEPTH_COMPONENT24,
                        sc.width as i32,
                        sc.height as i32,
                    );
                }
            }
            unsafe {
                (gl.bind_renderbuffer)(GL_RENDERBUFFER, old_renderbuffer as u32);
            }
        }
        Ok(())
    }

    /// Requests vibration on one controller hand. `hand` is 0 for left and 1
    /// for right. Zero amplitude or duration stops that hand's current pulse.
    /// Unsupported output and runtime errors are ignored.
    pub fn haptic(&self, hand: usize, duration_seconds: f32, amplitude: f32, frequency_hz: f32) {
        if hand >= 2
            || !self.session_running
            || self.session.is_null()
            || self.actions.haptic.is_null()
        {
            return;
        }
        let action_info = XrHapticActionInfo {
            ty: XR_TYPE_HAPTIC_ACTION_INFO,
            next: null(),
            action: self.actions.haptic,
            subaction_path: if hand == 0 {
                self.actions.left
            } else {
                self.actions.right
            },
        };
        if amplitude == 0.0 || duration_seconds == 0.0 {
            if let Ok(stop) = unsafe { self.load::<StopHapticFeedback>(b"xrStopHapticFeedback\0") }
            {
                let _ = unsafe { stop(self.session, &action_info) };
            }
            return;
        }
        if !amplitude.is_finite() || amplitude < 0.0 {
            return;
        }
        let amplitude = amplitude.clamp(0.0, 1.0);
        let Some(duration) = haptic_duration_ns(duration_seconds) else {
            return;
        };
        let vibration = XrHapticVibration {
            ty: XR_TYPE_HAPTIC_VIBRATION,
            next: null(),
            duration,
            frequency: if frequency_hz.is_finite() && frequency_hz > 0.0 {
                frequency_hz
            } else {
                XR_FREQUENCY_UNSPECIFIED
            },
            amplitude,
        };
        if let Ok(apply) = unsafe { self.load::<ApplyHapticFeedback>(b"xrApplyHapticFeedback\0") } {
            let _ = unsafe {
                apply(
                    self.session,
                    &action_info,
                    &vibration as *const XrHapticVibration as *const XrHapticBaseHeader,
                )
            };
        }
    }

    /// Returns whether each hand currently uses an Oculus or Meta Touch
    /// interaction profile. The cached value is refreshed on profile changes.
    pub fn touch_hands(&self) -> [bool; 2] {
        self.active_touch_hands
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
            if let Ok(get) = self.load::<SystemFn>(b"xrGetSystemProperties\0") {
                let mut props: XrSystemProperties = std::mem::zeroed();
                props.ty = XR_TYPE_SYSTEM_PROPERTIES;
                if get(self.instance, self.system_id, &mut props) >= 0 {
                    device.headset = label(&props.name);
                }
            }
            if let Ok(get) = self.load::<InstanceFn>(b"xrGetInstanceProperties\0") {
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
        mut draw: impl FnMut(Pose, [f32; 4], i32, i32, Destination),
    ) -> Result<bool> {
        if self.exit_requested {
            return Ok(false);
        }
        self.poll_events()?;
        if self.exit_requested {
            return Ok(false);
        }
        if !self.session_running {
            std::thread::sleep(std::time::Duration::from_millis(10));
            update(self, [None, None], Pose::default(), Buttons::default());
            return Ok(true);
        }

        let wait: WaitFrame = unsafe { self.load(b"xrWaitFrame\0")? };
        let begin: BeginFrame = unsafe { self.load(b"xrBeginFrame\0")? };
        let end: EndFrame = unsafe { self.load(b"xrEndFrame\0")? };
        let locate_views: LocateViews = unsafe { self.load(b"xrLocateViews\0")? };
        let mut state = XrFrameState {
            ty: XR_TYPE_FRAME_STATE,
            next: null_mut(),
            predicted_display_time: 0,
            predicted_display_period: 0,
            should_render: 0,
        };
        check(
            unsafe {
                wait(
                    self.session,
                    &XrFrameWaitInfo {
                        ty: XR_TYPE_FRAME_WAIT_INFO,
                        next: null(),
                    },
                    &mut state,
                )
            },
            "xrWaitFrame",
        )?;
        check(
            unsafe {
                begin(
                    self.session,
                    &XrFrameBeginInfo {
                        ty: XR_TYPE_FRAME_BEGIN_INFO,
                        next: null(),
                    },
                )
            },
            "xrBeginFrame",
        )?;

        // Block on compositor-owned images before locating any tracked spaces.
        // Keep a single display time for input, scoring, recording and both eyes.
        let mut eyes = if state.should_render != 0 {
            match self.ready_eyes() {
                Ok(pair) => Some(pair),
                Err(error) => {
                    let _ =
                        unsafe { end(self.session, &empty_end_info(state.predicted_display_time)) };
                    return Err(error);
                }
            }
        } else {
            None
        };
        let mut located = [XrView {
            ty: XR_TYPE_VIEW,
            next: null_mut(),
            pose: XrPosef::default(),
            fov: XrFovf::default(),
        }; 2];
        let mut view_state = XrViewState {
            ty: XR_TYPE_VIEW_STATE,
            next: null_mut(),
            view_state_flags: 0,
        };
        let mut view_count = 0;
        let view_info = XrViewLocateInfo {
            ty: XR_TYPE_VIEW_LOCATE_INFO,
            next: null(),
            view_configuration_type: XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO,
            display_time: state.predicted_display_time,
            space: self.stage,
        };
        let locate_result = unsafe {
            locate_views(
                self.session,
                &view_info,
                &mut view_state,
                2,
                &mut view_count,
                located.as_mut_ptr(),
            )
        };
        let views_valid = locate_result >= 0
            && view_count == 2
            && view_state.view_state_flags
                & (XR_VIEW_STATE_ORIENTATION_VALID_BIT | XR_VIEW_STATE_POSITION_VALID_BIT)
                == (XR_VIEW_STATE_ORIENTATION_VALID_BIT | XR_VIEW_STATE_POSITION_VALID_BIT);
        if locate_result < 0 {
            drop(eyes);
            let _ = unsafe { end(self.session, &empty_end_info(state.predicted_display_time)) };
            return Err(xr_error(locate_result, "xrLocateViews"));
        }

        let (controllers, head_pose, buttons) = match self.locate_input(
            state.predicted_display_time,
            state.should_render != 0 && views_valid,
        ) {
            Ok(input) => input,
            Err(error) => {
                drop(eyes);
                let _ = unsafe { end(self.session, &empty_end_info(state.predicted_display_time)) };
                return Err(error);
            }
        };
        update(self, controllers, head_pose, buttons);
        let result = match eyes.as_mut() {
            Some(pair) if views_valid => self.render_views(&located, pair, &mut draw),
            _ => Ok(()),
        };
        drop(eyes);
        let mut projection_views = Vec::new();
        if result.is_ok() && state.should_render != 0 && views_valid {
            for (i, view) in located.iter().enumerate() {
                let sc = &self.swapchains[i];
                projection_views.push(XrCompositionLayerProjectionView {
                    ty: XR_TYPE_COMPOSITION_LAYER_PROJECTION_VIEW,
                    next: null(),
                    pose: view.pose,
                    fov: view.fov,
                    sub_image: XrSwapchainSubImage {
                        swapchain: sc.handle,
                        image_rect: XrRect2Di {
                            offset: XrOffset2Di { x: 0, y: 0 },
                            extent: XrExtent2Di {
                                width: sc.width as i32,
                                height: sc.height as i32,
                            },
                        },
                        image_array_index: 0,
                    },
                });
            }
        }
        let layer = XrCompositionLayerProjection {
            ty: XR_TYPE_COMPOSITION_LAYER_PROJECTION,
            next: null(),
            layer_flags: 0,
            space: self.stage,
            view_count: projection_views.len() as u32,
            views: projection_views.as_ptr(),
        };
        let layer_ptr = &layer as *const _ as *const c_void;
        let end_info = XrFrameEndInfo {
            ty: XR_TYPE_FRAME_END_INFO,
            next: null(),
            display_time: state.predicted_display_time,
            environment_blend_mode: XR_ENVIRONMENT_BLEND_MODE_OPAQUE,
            layer_count: if projection_views.is_empty() { 0 } else { 1 },
            layers: if projection_views.is_empty() {
                null()
            } else {
                &layer_ptr
            },
        };
        let end_result = unsafe { end(self.session, &end_info) };
        result?;
        check(end_result, "xrEndFrame")?;
        Ok(true)
    }

    fn poll_events(&mut self) -> Result<()> {
        let poll: PollEvent = unsafe { self.load(b"xrPollEvent\0")? };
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
            if event.ty == 17 {
                self.exit_requested = true;
            }
            if event.ty == XR_TYPE_EVENT_DATA_REFERENCE_SPACE_CHANGE_PENDING {
                let changed = unsafe {
                    &*(&event as *const _ as *const XrEventDataReferenceSpaceChangePending)
                };
                if changed.session == self.session {
                    self.floor.queue(changed);
                }
            }
            if event.ty == XR_TYPE_EVENT_DATA_INTERACTION_PROFILE_CHANGED {
                let changed = unsafe {
                    &*(&event as *const _ as *const XrEventDataInteractionProfileChanged)
                };
                if changed.session == self.session {
                    self.profiles_dirty = true;
                }
            }
            if event.ty == XR_TYPE_EVENT_DATA_SESSION_STATE_CHANGED {
                let changed =
                    unsafe { &*(&event as *const _ as *const XrEventDataSessionStateChanged) };
                if changed.session != self.session {
                    continue;
                }
                match changed.state {
                    XR_SESSION_STATE_READY => {
                        let begin: BeginSession = unsafe { self.load(b"xrBeginSession\0")? };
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
                        let end: EndSession = unsafe { self.load(b"xrEndSession\0")? };
                        check(unsafe { end(self.session) }, "xrEndSession")?;
                        self.session_running = false;
                        self.active_touch_hands = [false; 2];
                    }
                    XR_SESSION_STATE_EXITING | XR_SESSION_STATE_LOSS_PENDING => {
                        self.exit_requested = true;
                        self.active_touch_hands = [false; 2];
                    }
                    _ => {}
                }
            }
        }
    }

    fn locate_input(
        &mut self,
        time: i64,
        visible: bool,
    ) -> Result<([Option<Pose>; 2], Pose, Buttons)> {
        let sync: SyncActions = unsafe { self.load(b"xrSyncActions\0")? };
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
        if result == 0 && self.profiles_dirty {
            self.refresh_controllers();
            self.profiles_dirty = false;
        }
        let get_pose: GetActionStatePose = unsafe { self.load(b"xrGetActionStatePose\0")? };
        let locate: LocateSpace = unsafe { self.load(b"xrLocateSpace\0")? };
        let poses = |action: Handle, spaces: [Handle; 2]| -> Result<_> {
            let mut hands = [None, None];
            let mut tracked = [false; 2];
            for i in 0..2 {
                let get = XrActionStateGetInfo {
                    ty: XR_TYPE_ACTION_STATE_GET_INFO,
                    next: null(),
                    action,
                    subaction_path: if i == 0 {
                        self.actions.left
                    } else {
                        self.actions.right
                    },
                };
                let mut state = XrActionStatePose {
                    ty: XR_TYPE_ACTION_STATE_POSE,
                    next: null_mut(),
                    is_active: 0,
                };
                check(
                    unsafe { get_pose(self.session, &get, &mut state) },
                    "xrGetActionStatePose",
                )?;
                if state.is_active != 0 {
                    let mut loc = XrSpaceLocation {
                        ty: XR_TYPE_SPACE_LOCATION,
                        next: null_mut(),
                        location_flags: 0,
                        pose: XrPosef::default(),
                    };
                    check(
                        unsafe { locate(spaces[i], self.stage, time, &mut loc) },
                        "xrLocateSpace(controller)",
                    )?;
                    if loc.location_flags & POSE_VALID == POSE_VALID {
                        hands[i] = Some(from_xr_pose(loc.pose));
                        tracked[i] =
                            loc.location_flags & XR_SPACE_LOCATION_POSITION_TRACKED_BIT != 0;
                    }
                }
            }
            Ok((hands, tracked))
        };
        let mut head = Pose::default();
        let mut head_loc = XrSpaceLocation {
            ty: XR_TYPE_SPACE_LOCATION,
            next: null_mut(),
            location_flags: 0,
            pose: XrPosef::default(),
        };
        check(
            unsafe { locate(self.head, self.stage, time, &mut head_loc) },
            "xrLocateSpace(head)",
        )?;
        let head_valid = head_loc.location_flags & POSE_VALID == POSE_VALID;
        let tracked = visible
            && result == 0
            && head_valid
            && head_loc.location_flags & XR_SPACE_LOCATION_POSITION_TRACKED_BIT != 0;
        let local_y = if tracked && !self.local.is_null() {
            let mut loc = XrSpaceLocation {
                ty: XR_TYPE_SPACE_LOCATION,
                next: null_mut(),
                location_flags: 0,
                pose: XrPosef::default(),
            };
            let flags =
                XR_SPACE_LOCATION_POSITION_VALID_BIT | XR_SPACE_LOCATION_POSITION_TRACKED_BIT;
            let status = unsafe { locate(self.local, self.stage, time, &mut loc) };
            (status == 0 && loc.location_flags & flags == flags).then_some(loc.pose.position.y)
        } else {
            None
        };
        self.floor.frame(time, tracked, local_y);
        if head_valid {
            head = self.floor.pose(from_xr_pose(head_loc.pose));
        }

        let get_bool: GetActionStateBoolean = unsafe { self.load(b"xrGetActionStateBoolean\0")? };
        let get_float: GetActionStateFloat = unsafe { self.load(b"xrGetActionStateFloat\0")? };
        let get_vec: GetActionStateVector2f = unsafe { self.load(b"xrGetActionStateVector2f\0")? };
        let mut buttons = Buttons {
            head_tracked: tracked
                && head_loc.location_flags & XR_SPACE_LOCATION_ORIENTATION_TRACKED_BIT != 0,
            ..Default::default()
        };
        let mut stick_candidates = [(false, XrVector2f::default()); 2];
        for i in 0..2 {
            let subaction = if i == 0 {
                self.actions.left
            } else {
                self.actions.right
            };
            let select_info = XrActionStateGetInfo {
                ty: XR_TYPE_ACTION_STATE_GET_INFO,
                next: null(),
                action: self.actions.select,
                subaction_path: subaction,
            };
            let mut select = XrActionStateBoolean {
                ty: XR_TYPE_ACTION_STATE_BOOLEAN,
                next: null_mut(),
                current_state: 0,
                changed_since_last_sync: 0,
                last_change_time: 0,
                is_active: 0,
            };
            check(
                unsafe { get_bool(self.session, &select_info, &mut select) },
                "xrGetActionStateBoolean(select)",
            )?;
            buttons.select[i] = select.is_active != 0 && select.current_state != 0;
            let trigger_info = XrActionStateGetInfo {
                action: self.actions.trigger,
                ..select_info
            };
            let mut trigger = XrActionStateFloat {
                ty: XR_TYPE_ACTION_STATE_FLOAT,
                next: null_mut(),
                current_state: 0.,
                changed_since_last_sync: 0,
                last_change_time: 0,
                is_active: 0,
            };
            check(
                unsafe { get_float(self.session, &trigger_info, &mut trigger) },
                "xrGetActionStateFloat(trigger)",
            )?;
            buttons.select[i] |= trigger.is_active != 0 && trigger.current_state >= 0.5;
            let back_info = XrActionStateGetInfo {
                action: self.actions.back,
                ..select_info
            };
            let mut back = XrActionStateBoolean {
                ty: XR_TYPE_ACTION_STATE_BOOLEAN,
                next: null_mut(),
                current_state: 0,
                changed_since_last_sync: 0,
                last_change_time: 0,
                is_active: 0,
            };
            check(
                unsafe { get_bool(self.session, &back_info, &mut back) },
                "xrGetActionStateBoolean(back)",
            )?;
            buttons.back |= back.is_active != 0 && back.current_state != 0;
            let stick_info = XrActionStateGetInfo {
                action: self.actions.stick,
                ..select_info
            };
            let mut stick = XrActionStateVector2f {
                ty: XR_TYPE_ACTION_STATE_VECTOR2F,
                next: null_mut(),
                current_state: XrVector2f::default(),
                changed_since_last_sync: 0,
                last_change_time: 0,
                is_active: 0,
            };
            check(
                unsafe { get_vec(self.session, &stick_info, &mut stick) },
                "xrGetActionStateVector2f(thumbstick)",
            )?;
            stick_candidates[i] = (stick.is_active != 0, stick.current_state);
        }
        let (hand, selected_stick) = strongest_active_stick(stick_candidates);
        buttons.stick_hand = hand;
        buttons.x = selected_stick.x;
        buttons.y = selected_stick.y;
        let (hands, _) = poses(self.actions.aim, self.actions.spaces)?;
        let (grips, grip_tracked) = poses(self.actions.grip, self.actions.grip_spaces)?;
        let hands = hands.map(|hand| hand.map(|p| self.floor.pose(p)));
        buttons.grips = grips.map(|hand| hand.map(|p| self.floor.pose(p)));
        buttons.grip_tracked = grip_tracked.map(|active| active && tracked);
        Ok((hands, head, buttons))
    }

    fn ready_eyes(&self) -> Result<[ReadyEye; 2]> {
        let acquire: AcquireSwapchainImage = unsafe { self.load(b"xrAcquireSwapchainImage\0")? };
        let wait: WaitSwapchainImage = unsafe { self.load(b"xrWaitSwapchainImage\0")? };
        let release: ReleaseSwapchainImage = unsafe { self.load(b"xrReleaseSwapchainImage\0")? };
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
        eyes: &mut [ReadyEye; 2],
        draw: &mut impl FnMut(Pose, [f32; 4], i32, i32, Destination),
    ) -> Result<()> {
        let gl = self
            .gl
            .as_mut()
            .ok_or_else(|| anyhow!("OpenGL functions were not initialized"))?;
        // Reading GL state back here waits for the driver to catch up,
        // which costs tens of microseconds per frame. The app keeps the
        // window framebuffer bound between frames and every view sets its
        // own viewport, so neither is saved.
        let mut output = Ok(());
        for i in 0..2 {
            let sc = &mut self.swapchains[i];
            let index = eyes[i].index;
            unsafe {
                (gl.bind_framebuffer)(GL_FRAMEBUFFER, gl.framebuffer);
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
                    gl.depth[i],
                );
            }
            if !sc.complete[index] {
                let status = unsafe { (gl.check_framebuffer)(GL_FRAMEBUFFER) };
                if status != GL_FRAMEBUFFER_COMPLETE {
                    output = Err(anyhow!(
                        "OpenXR eye framebuffer is incomplete (0x{status:04x})"
                    ));
                    break;
                }
                sc.complete[index] = true;
            }
            unsafe {
                (gl.viewport)(0, 0, sc.width as i32, sc.height as i32);
            }
            let v = views[i];
            draw(
                // Adjust only the game camera. The compositor takes the original
                // view pose in the same space supplied to xrLocateViews.
                self.floor.pose(from_xr_pose(v.pose)),
                [
                    v.fov.angle_left,
                    v.fov.angle_right,
                    v.fov.angle_down,
                    v.fov.angle_up,
                ],
                sc.width as i32,
                sc.height as i32,
                Destination::Framebuffer {
                    id: gl.framebuffer,
                    srgb: sc.srgb,
                },
            );
            if let Err(error) = eyes[i].finish() {
                output = Err(error);
                break;
            }
        }
        unsafe {
            (gl.bind_framebuffer)(GL_FRAMEBUFFER, 0);
        }
        output
    }
}

impl Drop for Xr {
    fn drop(&mut self) {
        unsafe {
            if let Some(gl) = self.gl.as_mut() {
                if !wglGetCurrentContext().is_null() {
                    if gl.framebuffer != 0 {
                        (gl.delete_framebuffers)(1, &gl.framebuffer);
                    }
                    (gl.delete_renderbuffers)(2, gl.depth.as_ptr());
                }
            }
            if !self.instance.is_null() {
                if let Ok(destroy) = self.load::<DestroyHandle>(b"xrDestroySpace\0") {
                    for space in self
                        .actions
                        .spaces
                        .into_iter()
                        .chain(self.actions.grip_spaces)
                    {
                        if !space.is_null() {
                            let _ = destroy(space);
                        }
                    }
                    if !self.head.is_null() {
                        let _ = destroy(self.head);
                    }
                    if !self.local.is_null() {
                        let _ = destroy(self.local);
                    }
                    if !self.stage.is_null() {
                        let _ = destroy(self.stage);
                    }
                }
                if let Ok(destroy) = self.load::<DestroyHandle>(b"xrDestroySwapchain\0") {
                    for swapchain in self.swapchains.drain(..) {
                        if !swapchain.handle.is_null() {
                            let _ = destroy(swapchain.handle);
                        }
                    }
                }
                if !self.session.is_null() {
                    if let Ok(destroy) = self.load::<DestroyHandle>(b"xrDestroySession\0") {
                        let _ = destroy(self.session);
                    }
                }
                if !self.actions.set.is_null() {
                    if let Ok(destroy) = self.load::<DestroyActionSet>(b"xrDestroyActionSet\0") {
                        let _ = destroy(self.actions.set);
                    }
                }
                if let Ok(destroy) = self.load::<DestroyHandle>(b"xrDestroyInstance\0") {
                    let _ = destroy(self.instance);
                }
            }
            if !self.loader.is_null() {
                let _ = FreeLibrary(self.loader);
                self.loader = null_mut();
            }
        }
    }
}

fn haptic_duration_ns(seconds: f32) -> Option<i64> {
    if seconds.is_nan() || seconds <= 0.0 {
        return None;
    }
    if seconds.is_infinite() {
        return Some(XR_INFINITE_DURATION);
    }
    let nanoseconds = (seconds as f64 * 1_000_000_000.0).round();
    Some(nanoseconds.clamp(1.0, i64::MAX as f64) as i64)
}

fn strongest_active_stick(candidates: [(bool, XrVector2f); 2]) -> (usize, XrVector2f) {
    let mut selected = (0, XrVector2f::default());
    let mut greatest_deflection = -1.0;
    for (hand, (active, stick)) in candidates.into_iter().enumerate() {
        if !active {
            continue;
        }
        let deflection = stick.x * stick.x + stick.y * stick.y;
        if deflection.is_finite() && deflection > greatest_deflection {
            selected = (hand, stick);
            greatest_deflection = deflection;
        }
    }
    selected
}

fn is_touch_profile(touch_profiles: &[Path], profile: Path) -> bool {
    profile != 0 && touch_profiles.contains(&profile)
}

fn check(code: ResultCode, operation: &str) -> Result<()> {
    if code < 0 {
        Err(xr_error(code, operation))
    } else {
        Ok(())
    }
}
fn xr_error(code: ResultCode, operation: &str) -> anyhow::Error {
    match code { -51 => anyhow!("{operation}: XR_ERROR_RUNTIME_UNAVAILABLE (-51). Start the active PC OpenXR runtime and connect the headset."), -35 => anyhow!("{operation}: no headset is available to the OpenXR runtime (-35)"), _=> anyhow!("{operation} failed with OpenXR result {code}") }
}
fn copy_cstr<const N: usize>(dst: &mut [c_char; N], value: &str) {
    let bytes = value.as_bytes();
    for (to, from) in dst
        .iter_mut()
        .zip(bytes.iter().copied().take(N.saturating_sub(1)))
    {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, size_of, MaybeUninit};

    fn offset<T, U>(field: impl FnOnce(*const T) -> *const U) -> usize {
        let value = MaybeUninit::<T>::uninit();
        field(value.as_ptr()) as usize - value.as_ptr() as usize
    }

    #[test]
    fn haptic_structs_match_openxr_64_bit_abi() {
        assert_eq!(XR_TYPE_HAPTIC_ACTION_INFO, 59);
        assert_eq!(XR_TYPE_HAPTIC_VIBRATION, 13);
        assert_eq!(XR_ACTION_TYPE_VIBRATION_OUTPUT, 100);
        assert_eq!(XR_FREQUENCY_UNSPECIFIED, 0.0);
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(align_of::<XrHapticActionInfo>(), 8);
            assert_eq!(size_of::<XrHapticActionInfo>(), 32);
            assert_eq!(
                offset::<XrHapticActionInfo, _>(|p| unsafe { std::ptr::addr_of!((*p).next) }),
                8
            );
            assert_eq!(
                offset::<XrHapticActionInfo, _>(|p| unsafe { std::ptr::addr_of!((*p).action) }),
                16
            );
            assert_eq!(
                offset::<XrHapticActionInfo, _>(|p| unsafe {
                    std::ptr::addr_of!((*p).subaction_path)
                }),
                24
            );

            assert_eq!(align_of::<XrHapticVibration>(), 8);
            assert_eq!(size_of::<XrHapticVibration>(), 32);
            assert_eq!(
                offset::<XrHapticVibration, _>(|p| unsafe { std::ptr::addr_of!((*p).duration) }),
                16
            );
            assert_eq!(
                offset::<XrHapticVibration, _>(|p| unsafe { std::ptr::addr_of!((*p).frequency) }),
                24
            );
            assert_eq!(
                offset::<XrHapticVibration, _>(|p| unsafe { std::ptr::addr_of!((*p).amplitude) }),
                28
            );
        }
        let _: Option<ApplyHapticFeedback> = None;
        let _: Option<StopHapticFeedback> = None;
    }

    #[test]
    fn interaction_profile_query_structs_match_openxr_64_bit_abi() {
        assert_eq!(XR_TYPE_EVENT_DATA_INTERACTION_PROFILE_CHANGED, 52);
        assert_eq!(XR_TYPE_INTERACTION_PROFILE_STATE, 53);
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(align_of::<XrEventDataInteractionProfileChanged>(), 8);
            assert_eq!(size_of::<XrEventDataInteractionProfileChanged>(), 24);
            assert_eq!(
                offset::<XrEventDataInteractionProfileChanged, _>(|p| unsafe {
                    std::ptr::addr_of!((*p).session)
                }),
                16
            );

            assert_eq!(align_of::<XrInteractionProfileState>(), 8);
            assert_eq!(size_of::<XrInteractionProfileState>(), 24);
            assert_eq!(
                offset::<XrInteractionProfileState, _>(|p| unsafe {
                    std::ptr::addr_of!((*p).interaction_profile)
                }),
                16
            );
        }
        let _: Option<GetCurrentInteractionProfile> = None;
    }

    #[test]
    fn touch_profile_classification_rejects_generic_and_null_profiles() {
        let touch_profiles = [10, 20, 30];
        assert!(is_touch_profile(&touch_profiles, 20));
        assert!(!is_touch_profile(&touch_profiles, 40));
        assert!(!is_touch_profile(&touch_profiles, 0));
    }

    #[test]
    fn haptic_duration_is_converted_to_nanoseconds() {
        assert_eq!(haptic_duration_ns(0.25), Some(250_000_000));
        assert_eq!(haptic_duration_ns(0.000_000_000_4), Some(1));
        assert_eq!(haptic_duration_ns(0.0), None);
        assert_eq!(haptic_duration_ns(-0.1), None);
        assert_eq!(haptic_duration_ns(f32::NAN), None);
        assert_eq!(
            haptic_duration_ns(f32::INFINITY),
            Some(XR_INFINITE_DURATION)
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
fn empty_end_info(time: i64) -> XrFrameEndInfo {
    XrFrameEndInfo {
        ty: XR_TYPE_FRAME_END_INFO,
        next: null(),
        display_time: time,
        environment_blend_mode: XR_ENVIRONMENT_BLEND_MODE_OPAQUE,
        layer_count: 0,
        layers: null(),
    }
}

unsafe fn load_gl(loader: HMODULE) -> Result<Gl> {
    unsafe fn symbol<T: Copy>(loader: HMODULE, name: &'static [u8]) -> Result<T> {
        let mut ptr = wglGetProcAddress(name.as_ptr() as *const c_char) as *const c_void;
        if ptr.is_null() || ptr as usize <= 3 || ptr as isize == -1 {
            let p = GetProcAddress(loader, name.as_ptr() as *const c_char);
            if p.is_null() {
                bail!("OpenGL entry point missing");
            }
            ptr = p as *const c_void;
        }
        Ok(transmute_copy(&ptr))
    }
    let mut gl = Gl {
        get_integer: symbol(loader, b"glGetIntegerv\0")?,
        bind_framebuffer: symbol(loader, b"glBindFramebuffer\0")?,
        gen_framebuffers: symbol(loader, b"glGenFramebuffers\0")?,
        delete_framebuffers: symbol(loader, b"glDeleteFramebuffers\0")?,
        framebuffer_texture_2d: symbol(loader, b"glFramebufferTexture2D\0")?,
        check_framebuffer: symbol(loader, b"glCheckFramebufferStatus\0")?,
        gen_renderbuffers: symbol(loader, b"glGenRenderbuffers\0")?,
        bind_renderbuffer: symbol(loader, b"glBindRenderbuffer\0")?,
        renderbuffer_storage: symbol(loader, b"glRenderbufferStorage\0")?,
        framebuffer_renderbuffer: symbol(loader, b"glFramebufferRenderbuffer\0")?,
        delete_renderbuffers: symbol(loader, b"glDeleteRenderbuffers\0")?,
        viewport: symbol(loader, b"glViewport\0")?,
        framebuffer: 0,
        depth: [0; 2],
    };
    (gl.gen_framebuffers)(1, &mut gl.framebuffer);
    (gl.gen_renderbuffers)(2, gl.depth.as_mut_ptr());
    if gl.framebuffer == 0 || gl.depth[0] == 0 || gl.depth[1] == 0 {
        bail!("could not allocate OpenGL framebuffer/depth renderbuffers");
    }
    Ok(gl)
}
