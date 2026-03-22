mod cache;
mod command;
mod protocol;
mod server;

use clap::Parser;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[derive(Parser)]
#[command(name = "rcache")]
#[command(about = "High-performance network cache server", long_about = None)]
#[command(version)]
struct Args {
    #[arg(short, long, default_value = "0.0.0.0:6379")]
    bind: String,

    #[arg(short = 'm', long, default_value = "256", value_name = "MB")]
    max_memory: usize,

    #[arg(short = 'e', long, default_value = "1000000")]
    max_entries: usize,

    #[arg(short, long, default_value = "info")]
    log_level: String,
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let args = Args::parse();

    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(&args.log_level));

    tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer())
        .init();

    let max_memory = args.max_memory * 1024 * 1024;

    tracing::info!(
        "Starting rcache server on {} (max_memory: {}MB, max_entries: {})",
        args.bind,
        args.max_memory,
        args.max_entries
    );

    server::run_server(&args.bind, max_memory, args.max_entries).await
}