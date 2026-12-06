fn main() -> eframe::Result {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("aurora_client=info,warn"),
    )
    .init();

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
            )))
        }),
    )
}
