//! Windows objects (COM) that clean up after themselves.

use std::{ffi::OsString, ops::Deref, os::windows::ffi::OsStringExt, ptr::null_mut, slice};
use winapi::{
    shared::{guiddef::GUID, ntdef::HRESULT, wtypesbase::CLSCTX_INPROC_SERVER},
    um::{
        combaseapi::{CoCreateInstance, CoInitializeEx, CoUninitialize},
        unknwnbase::IUnknown,
        winbase::lstrlenW,
    },
    Interface,
};

/// An object that is released when it goes out of scope.
pub struct Com<T: Interface>(*mut T);

impl<T: Interface> Com<T> {
    /// Take the object that a Windows function writes to its last parameter.
    pub unsafe fn new(make: impl FnOnce(*mut *mut T) -> HRESULT) -> Option<Self> {
        let mut object = null_mut();
        ok(make(&mut object)).map(|()| Self(object))
    }
    pub unsafe fn create(class: &GUID) -> Option<Self> {
        Self::new(|object| {
            let id = T::uuidof();
            CoCreateInstance(class, null_mut(), CLSCTX_INPROC_SERVER, &id, object.cast())
        })
    }
}

impl<T: Interface> Deref for Com<T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.0 }
    }
}

impl<T: Interface> Drop for Com<T> {
    fn drop(&mut self) {
        unsafe { (*self.0.cast::<IUnknown>()).Release() };
    }
}

pub fn ok(result: HRESULT) -> Option<()> {
    (result >= 0).then_some(())
}

/// Do some work on a thread that is set up for Windows objects.
pub fn with<R>(model: u32, work: impl FnOnce() -> R) -> R {
    // This fails on a thread that something else has set up in another way.
    let ours = unsafe { CoInitializeEx(null_mut(), model) } >= 0;
    let result = work();
    if ours {
        unsafe { CoUninitialize() };
    }
    result
}

/// Text from Windows, up to its final zero.
pub unsafe fn text(start: *const u16) -> OsString {
    OsString::from_wide(slice::from_raw_parts(start, lstrlenW(start) as usize))
}
