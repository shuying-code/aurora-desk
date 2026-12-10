#[cfg(not(target_os = "android"))]
fn main() {
    let mut args = std::env::args();
    let _bin = args.next();
    let subcommand = args.next();

    match subcommand.as_deref() {
        Some("host") => cli::run_host(args.collect()),
        Some("probe") => cli::run_probe(args.collect()),
        _ => {
            if let Err(err) = run_gui() {
                eprintln!("aurora-desk error: {err}");
                std::process::exit(1);
            }
        }
    }
}

#[cfg(target_os = "android")]
fn main() {
    if let Err(err) = run_gui() {
        eprintln!("aurora-desk error: {err}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "android"))]
mod cli;

fn run_gui() -> eframe::Result {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("aurora_client=info,warn"),
    )
    .init();
    for gpu in aurora_video::gpus() {
        log::info!("GPU: {gpu}");
    }

    // `--hidden` starts the process as a pure background worker: the browser
    // UI stays usable without the native window ever appearing. The global
    // hotkey and the browser UI's "召唤客户端" can still bring it up.
    let start_hidden = std::env::args().any(|arg| arg == "--hidden" || arg == "--background");

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let _guard = runtime.enter();

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Aurora Desk")
            .with_inner_size([1100.0, 700.0])
            .with_min_inner_size([820.0, 560.0])
            .with_clamp_size_to_monitor_size(true)
            .with_transparent(true)
            .with_app_id("aurora-desk"),
        ..Default::default()
    };
    eframe::run_native(
        "Aurora Desk",
        options,
        Box::new(|cc| {
            Ok(Box::new(aurora_client::AuroraApp::new(
                cc,
                runtime.handle().clone(),
                start_hidden,
            )))
        }),
    )
}
