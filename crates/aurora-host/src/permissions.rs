//! Process-startup permission bootstrap.
//!
//! Operating-system consent dialogs are requested once while the process is
//! starting. Runtime paths only query existing grants, so reconnecting a host
//! session or receiving the first remote input never opens another prompt.

use std::sync::Once;

/// Ask the OS for every permission this process may need.
///
/// The call is idempotent for the lifetime of the process. `screen_capture`
/// and `input_control` cover the macOS privacy grants; `elevated_input`
/// pre-starts the Windows UAC input helper.
pub fn request_startup_permissions(
    screen_capture: bool,
    input_control: bool,
    elevated_input: bool,
) {
    static REQUESTED: Once = Once::new();
    REQUESTED.call_once(|| {
        crate::platform::request_startup_access(screen_capture, input_control);
        #[cfg(windows)]
        if elevated_input {
            crate::elevated::request_startup();
            crate::secure::request_startup(true);
        }
        #[cfg(not(windows))]
        let _ = elevated_input;
    });
}
