//! Query the runtime only when bindings change. Missing device names must
//! never interfere with tracking, input or haptics.
use super::*;

#[repr(C)]
struct BoundSourcesInfo {
    ty: i32,
    next: *const c_void,
    action: Handle,
}
#[repr(C)]
struct LocalizedNameInfo {
    ty: i32,
    next: *const c_void,
    source: Path,
    components: u64,
}
type Enumerate = unsafe extern "system" fn(
    Handle,
    *const BoundSourcesInfo,
    u32,
    *mut u32,
    *mut Path,
) -> ResultCode;
type LocalizedName = unsafe extern "system" fn(
    Handle,
    *const LocalizedNameInfo,
    u32,
    *mut u32,
    *mut c_char,
) -> ResultCode;
type PathToString =
    unsafe extern "system" fn(Handle, Path, u32, *mut u32, *mut c_char) -> ResultCode;

fn read_name(call: impl FnOnce(u32, *mut u32, *mut c_char) -> ResultCode) -> Option<String> {
    let mut buf = [0u8; 512];
    let mut count = 0;
    if call(buf.len() as u32, &mut count, buf.as_mut_ptr().cast()) < 0 {
        return None;
    }
    let bytes = buf.get(..count as usize)?.strip_suffix(&[0])?;
    let name = std::str::from_utf8(bytes).ok()?.trim();
    (!name.is_empty()
        && !name.eq_ignore_ascii_case("unknown")
        && !name.chars().any(char::is_control))
    .then(|| name.to_owned())
}

fn controller_names(
    sources: &[Path],
    path_name: impl Fn(Path) -> Option<String>,
    localized: impl Fn(Path) -> Option<String>,
) -> [String; 2] {
    let mut names = <[String; 2]>::default();
    for &source in sources {
        let Some(path) = path_name(source) else {
            continue;
        };
        let hand = if path.starts_with("/user/hand/left/") {
            0
        } else if path.starts_with("/user/hand/right/") {
            1
        } else {
            continue;
        };
        if let Some(name) = localized(source) {
            names[hand] = name;
        }
    }
    names
}

// ScoreSaber's VRDevices reads Unity XRNode names. Unity OpenXR registers
// these device names per interaction profile, independent of the OS locale.
fn profile_label(path: &str) -> Option<&'static str> {
    Some(match path.strip_prefix("/interaction_profiles/")? {
        "oculus/touch_controller"
        | "meta/touch_controller_rift_cv1"
        | "meta/touch_controller_quest_1_rift_s"
        | "meta/touch_controller_quest_2" => "Oculus Touch Controller OpenXR",
        "meta/touch_pro_controller" | "facebook/touch_controller_pro" => {
            "Meta Quest Pro Touch Controller OpenXR"
        }
        "meta/touch_plus_controller" | "meta/touch_controller_plus" => {
            "Meta Quest Touch Plus Controller OpenXR"
        }
        "valve/index_controller" => "Index Controller OpenXR",
        "htc/vive_controller" => "HTC Vive Controller OpenXR",
        "microsoft/motion_controller" => "Windows MR Controller OpenXR",
        "hp/mixed_reality_controller" => "HP Reverb G2 Controller OpenXR",
        "khr/simple_controller" => "KHR Simple Controller OpenXR",
        _ => return None,
    })
}

fn last_known_hmd(data: &[u8]) -> Option<[String; 2]> {
    use serde_json::Value;
    fn field<'a>(object: &'a Value, key: &str) -> Option<&'a Value> {
        let mut fields = object.as_object()?.iter();
        fields
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value)
    }
    let settings = serde_json::from_slice(data).ok()?;
    let last = field(&settings, "LastKnown")?;
    let names = ["HMDManufacturer", "HMDModel"].map(|key| {
        let name = field(last, key).and_then(Value::as_str);
        name.unwrap_or_default().trim().to_owned()
    });
    (!names.iter().all(String::is_empty)
        && names
            .iter()
            .all(|s| s.len() <= 256 && !s.chars().any(char::is_control)))
    .then_some(names)
}

// Same registry location and SteamVR LastKnown values as SteamSettings.cs.
pub(super) fn steam_hmd() -> Option<[String; 2]> {
    use winapi::um::winreg::HKEY_LOCAL_MACHINE;
    let steam = r"SOFTWARE\WOW6432Node\Valve\Steam";
    let folder = crate::library::registry_text(HKEY_LOCAL_MACHINE, steam, "InstallPath")?;
    let file = std::path::Path::new(&folder).join("config/steamvr.vrsettings");
    last_known_hmd(&std::fs::read(file).ok()?)
}

impl Xr {
    fn path_name(&self, path: Path) -> Option<String> {
        let get = unsafe { self.load::<PathToString>(c"xrPathToString").ok()? };
        read_name(|len, count, buf| unsafe { get(self.instance, path, len, count, buf) })
    }

    fn bound_controller_names(&self) -> Option<[String; 2]> {
        let sources = unsafe {
            self.load::<Enumerate>(c"xrEnumerateBoundSourcesForAction")
                .ok()?
        };
        let get = unsafe {
            self.load::<LocalizedName>(c"xrGetInputSourceLocalizedName")
                .ok()?
        };
        let info = BoundSourcesInfo {
            ty: 62, // XR_TYPE_BOUND_SOURCES_FOR_ACTION_ENUMERATE_INFO
            next: null(),
            action: self.actions.grip,
        };
        let mut paths = [0; 16];
        let mut count = 0;
        let result = unsafe {
            sources(
                self.session,
                &info,
                paths.len() as u32,
                &mut count,
                paths.as_mut_ptr(),
            )
        };
        if result < 0 {
            return None;
        }
        Some(controller_names(
            paths.get(..count as usize)?,
            |p| self.path_name(p),
            |source| {
                let query = LocalizedNameInfo {
                    ty: 63, // XR_TYPE_INPUT_SOURCE_LOCALIZED_NAME_GET_INFO
                    next: null(),
                    source,
                    components: 2, // XR_INPUT_SOURCE_LOCALIZED_NAME_INTERACTION_PROFILE_BIT
                };
                read_name(|len, count, buf| unsafe { get(self.session, &query, len, count, buf) })
            },
        ))
    }

    pub(super) fn refresh_controllers(&mut self) {
        self.touch_hands = [false; 2];
        self.device.controllers = self.bound_controller_names().unwrap_or_default();
        let Ok(get) = (unsafe {
            self.load::<GetCurrentInteractionProfile>(c"xrGetCurrentInteractionProfile")
        }) else {
            return;
        };
        for (i, hand) in self.actions.hands.into_iter().enumerate() {
            let mut state = XrInteractionProfileState {
                ty: XR_TYPE_INTERACTION_PROFILE_STATE,
                next: null_mut(),
                interaction_profile: 0,
            };
            let result = unsafe { get(self.session, hand, &mut state) };
            let profile = state.interaction_profile;
            if result < 0 || profile == 0 {
                continue;
            }
            let touch = self.touch_profiles.iter().position(|&p| p == profile);
            self.touch_hands[i] = touch.is_some();
            let path = touch
                .map(|n| TOUCH_PROFILE_PATHS[n].to_owned())
                .or_else(|| self.path_name(profile));
            if let Some(name) = path.as_deref().and_then(profile_label) {
                self.device.controllers[i] = name.to_owned();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grip_sources_can_arrive_out_of_order_or_without_localized_names() {
        let path = |p| {
            Some(
                match p {
                    1 => "/user/hand/left/input/grip/pose",
                    2 => "/user/hand/right/input/grip/pose",
                    _ => "/user/head/input/pose",
                }
                .to_owned(),
            )
        };
        let names = controller_names(&[2, 3, 1], path, |p| Some(format!("Controller {p}")));
        assert_eq!(names, ["Controller 1", "Controller 2"]);
        let names = controller_names(&[2, 1], path, |p| (p == 1).then(|| "Touch".to_owned()));
        assert_eq!(names, ["Touch", ""]);
        assert_eq!(
            profile_label("/interaction_profiles/meta/touch_controller_plus"),
            profile_label("/interaction_profiles/meta/touch_plus_controller")
        );
        assert_eq!(
            profile_label("/interaction_profiles/facebook/touch_controller_pro"),
            Some("Meta Quest Pro Touch Controller OpenXR")
        );
        assert_eq!(
            profile_label("/interaction_profiles/oculus/touch_controller"),
            Some("Oculus Touch Controller OpenXR")
        );
        assert_eq!(profile_label("/interaction_profiles/vendor/unknown"), None);
        assert_eq!(
            last_known_hmd(br#"{"lastknown":{"hmdmanufacturer":"Valve","HMDModel":"Index"}}"#),
            Some(["Valve".into(), "Index".into()])
        );
        assert_eq!(last_known_hmd(b"{}"), None);
    }
}
