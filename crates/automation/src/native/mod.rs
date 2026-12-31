pub(crate) mod desktop;
mod locator;
mod player;
pub(crate) mod recorder;
pub(crate) mod security;
pub(crate) mod vault;
pub(crate) mod window;

use std::ffi::c_void;
use windows_sys::Win32::Foundation::LocalFree;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Buffers returned by GetSecurityInfo, DPAPI and ConvertSidToStringSidW.
struct LocalBlock(*mut c_void);
impl Drop for LocalBlock {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // Each LocalBlock owns exactly one Win32 allocation.
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}
