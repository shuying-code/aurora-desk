use aurora_host::run::{self, Args};
use clap::Parser;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "aurora_host=info,warn".into()),
        )
        .init();
    let args = Args::parse();
    run::run(args).await
}

