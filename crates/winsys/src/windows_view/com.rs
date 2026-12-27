//! COM on a thread that needs it.

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

/// COM for this thread while it lives. S_OK and S_FALSE both need a matching
/// CoUninitialize; a thread already in another mode still works.
pub(super) struct Com(bool);

impl Com {
    pub(super) fn init() -> Self {
        // SAFETY: balanced by the drop below when it succeeded.
        Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: this thread's own initialisation, ended once.
            unsafe { CoUninitialize() };
        }
    }
}
