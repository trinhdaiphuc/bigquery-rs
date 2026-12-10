mod bq;
mod executor;
mod telemetry;

use axum::{Router, extract::DefaultBodyLimit, routing::get};
use std::env;
use std::net::SocketAddr;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    let filter = EnvFilter::try_from_env("BQ_LOG").unwrap_or_else(|_| EnvFilter::new("info"));

    tracing_subscriber::fmt()
        .fmt_fields(telemetry::CorrelationFields)
        .with_env_filter(filter)
        .init();

    let store = std::sync::Arc::new(bq::Store::open().expect("could not open the BigQuery store"));
    let app = Router::new()
        .route("/health", get(|| async { "OK" }))
        .merge(bq::router(store))
        .layer(DefaultBodyLimit::max(256 * 1024 * 1024));

    let port = env::var("BQ_PORT").unwrap_or_else(|_| "4588".to_string());
    let addr: SocketAddr = format!("0.0.0.0:{}", port)
        .parse()
        .expect("Invalid address");

    if let Err(e) = executor::preflight() {
        tracing::warn!(
            "Preflight failed, DuckDB extensions will be installed on first use: {:?}",
            e
        );
    }

    info!("Starting bigquery-rs on {}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
