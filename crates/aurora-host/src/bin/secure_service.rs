#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    std::process::exit(aurora_host::secure::service_cli());
}

#[cfg(not(windows))]
fn main() {
    eprintln!("aurora-secure-service is only available on Windows");
    std::process::exit(1);
}
