//! Login auto-start registration for the desktop client.
//!
//! The app registers itself to launch hidden (`--hidden`) when the user logs
//! in, landing in the tray alongside any persisted share session behavior.

/// Applies the login auto-start registration to match `enabled`. Idempotent;
/// failures are reported so the UI can surface them without crashing.
pub fn apply(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let _ = enabled;
        return Ok(());
    }
    #[cfg(not(target_os = "android"))]
    {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let mut builder = auto_launch::AutoLaunchBuilder::new();
        builder
            .set_app_name("Aurora Desk")
            .set_app_path(&executable.to_string_lossy())
            .set_args(&["--hidden"]);
        let launcher = builder.build().map_err(|error| error.to_string())?;
        let result = if enabled {
            launcher.enable()
        } else {
            launcher.disable()
        };
        result.map_err(|error| error.to_string())
    }
}
