use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE,
};
use windows::Win32::Graphics::Gdi::{DeleteObject, HBRUSH, HFONT};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, DestroyMenu, HICON, HMENU};

pub struct OwnedHandle(HANDLE);

impl OwnedHandle {
    pub fn new(h: HANDLE) -> Option<Self> {
        (!h.is_invalid()).then_some(Self(h))
    }

    pub fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub struct OwnedIcon(HICON);

impl OwnedIcon {
    pub fn new(h: HICON) -> Option<Self> {
        (!h.is_invalid()).then_some(Self(h))
    }

    pub fn raw(&self) -> HICON {
        self.0
    }
}

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        let _ = unsafe { DestroyIcon(self.0) };
    }
}

pub struct OwnedMenu(HMENU);

impl OwnedMenu {
    pub fn new(h: HMENU) -> Option<Self> {
        (!h.is_invalid()).then_some(Self(h))
    }

    pub fn raw(&self) -> HMENU {
        self.0
    }
}

impl Drop for OwnedMenu {
    fn drop(&mut self) {
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

pub struct OwnedBrush(HBRUSH);

impl OwnedBrush {
    pub fn new(h: HBRUSH) -> Option<Self> {
        (!h.is_invalid()).then_some(Self(h))
    }

    pub fn raw(&self) -> HBRUSH {
        self.0
    }
}

impl Drop for OwnedBrush {
    fn drop(&mut self) {
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

pub struct OwnedFont(HFONT);

impl OwnedFont {
    pub fn new(h: HFONT) -> Option<Self> {
        (!h.is_invalid()).then_some(Self(h))
    }

    pub fn raw(&self) -> HFONT {
        self.0
    }
}

impl Drop for OwnedFont {
    fn drop(&mut self) {
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

pub struct OwnedMutex {
    handle: HANDLE,
    pub already_exists: bool,
}

impl OwnedMutex {
    pub(crate) fn new(h: HANDLE, already_exists: bool) -> Option<Self> {
        (!h.is_invalid()).then_some(Self {
            handle: h,
            already_exists,
        })
    }

    pub fn create_named(name: &str) -> Option<Self> {
        if name.is_empty() || name.contains('\0') {
            return None;
        }
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe { SetLastError(ERROR_SUCCESS) };
        let handle = unsafe { CreateMutexW(None, false, PCWSTR(wide.as_ptr())) }.ok()?;
        let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        Self::new(handle, already_exists)
    }

    #[cfg(test)]
    pub fn raw(&self) -> HANDLE {
        self.handle
    }
}

impl Drop for OwnedMutex {
    fn drop(&mut self) {
        // Presence-only mutex created with bInitialOwner=false; only CloseHandle is needed.
        let _ = unsafe { CloseHandle(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn owned_handle_rejects_null_and_invalid() {
        assert!(OwnedHandle::new(HANDLE(ptr::null_mut())).is_none());
        assert!(OwnedHandle::new(HANDLE(-1isize as *mut core::ffi::c_void)).is_none());
        assert!(OwnedMutex::new(HANDLE(ptr::null_mut()), false).is_none());
        assert!(OwnedMutex::new(HANDLE(-1isize as *mut core::ffi::c_void), true).is_none());
    }

    #[test]
    fn owned_gdi_and_ui_guards_reject_null_and_invalid() {
        let invalid = -1isize as *mut core::ffi::c_void;
        assert!(OwnedIcon::new(HICON(ptr::null_mut())).is_none());
        assert!(OwnedIcon::new(HICON(invalid)).is_none());
        assert!(OwnedMenu::new(HMENU(ptr::null_mut())).is_none());
        assert!(OwnedMenu::new(HMENU(invalid)).is_none());
        assert!(OwnedBrush::new(HBRUSH(ptr::null_mut())).is_none());
        assert!(OwnedBrush::new(HBRUSH(invalid)).is_none());
        assert!(OwnedFont::new(HFONT(ptr::null_mut())).is_none());
        assert!(OwnedFont::new(HFONT(invalid)).is_none());
    }

    #[test]
    fn owned_mutex_detects_already_exists_and_closes_on_drop() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let name = format!("Local\\OffCcdHandleTest_{}_{}", std::process::id(), stamp);

        assert!(OwnedMutex::create_named("").is_none());
        assert!(OwnedMutex::create_named("bad\0name").is_none());

        let first = OwnedMutex::create_named(&name).expect("create first mutex");
        assert!(!first.already_exists);
        assert!(!first.raw().is_invalid());

        let second = OwnedMutex::create_named(&name).expect("open existing mutex");
        assert!(second.already_exists);
        assert!(!second.raw().is_invalid());

        drop(second);
        drop(first);

        let recreated = OwnedMutex::create_named(&name).expect("recreate mutex after close");
        assert!(!recreated.already_exists);
        assert!(!recreated.raw().is_invalid());
    }
}
