# Project Memory: bigquery-rs

## Project Vision
`bigquery-rs` is a local BigQuery emulator for running tests (dbt, Airflow, Cube against
`BIGQUERY_EMULATOR_HOST=http://localhost:4588`). It is a fork of `floci-duck` carrying only the
BigQuery part of `floci-gcp`, ported to Rust for local runs: BigQuery REST API in `src/bq/`, one
persistent DuckDB file per project, and the BigQuery SQL translator ported in-process to
`src/bq/translator/`. Port decisions: `rust/DECISIONS.md`; translator oracle: `rust/spec/translator/`.

The original floci-duck sidecar (AWS Athena/Firehose emulation over S3, `/execute` and `/query`)
is still in the binary; the sections below about it are inherited from floci-duck.

## Core Architecture
- **Web Layer:** Axum/Tokio HTTP server handling POST requests.
- **Engine:** DuckDB (using the `bundled` feature for a zero-dependency static build).
- **Isolation:** Each request uses a unique `Connection::open_in_memory()` to ensure strict query isolation.
- **S3 Compatibility:** Uses the `httpfs` extension to interact with S3-compatible storage (like Floci).
- **Concurrency:** DuckDB queries run in `tokio::task::spawn_blocking` to avoid blocking the async runtime.

## API Interface
- **Endpoint:** `POST /execute`
- **Body limit:** 1 MB
- **Headers:**
  - `X-Correlation-ID` (optional): propagated through all logs for the request; auto-generated (UUID v4) if absent.
- **Payload Schema:**
  ```json
  {
    "sql": "string",
    "s3_endpoint": "string",
    "s3_region": "string (optional)",
    "s3_access_key": "string (optional)",
    "s3_secret_key": "string (optional)",
    "s3_use_ssl": "bool (optional)",
    "s3_url_style": "string (optional)",
    "output_s3_path": "string (optional)",
    "setup_sql": "string (optional)",
    "typed_values": "bool (optional, /query)",
    "followup_sql": "string (optional, /query)",
    "arrow_ipc": "bool (optional, /query)",
    "variables": { "key": "value" }
  }
  ```
- **Athena Mode:** Triggered by `output_s3_path`. Automatically wraps the SQL in a `COPY (...) TO 'path' (FORMAT CSV, HEADER);` statement.
- **Firehose Mode:** Triggered when `output_s3_path` is absent. Executes the SQL exactly as provided.
- **`/query` results:** responses list `columns` (name and exact DuckDB type from `DESCRIBE`). `typed_values` encodes values losslessly, `followup_sql` runs a second statement in the same session and returns it as `followup`, and `arrow_ipc` returns base64 Arrow IPC messages in `arrow` instead of JSON rows. See the README for the encodings.
- **Variable substitution:** `{{key}}` placeholders in `sql` and `setup_sql` are replaced with values from the `variables` map before execution.

## Build & Deployment
- **Targets:** `x86_64-unknown-linux-gnu` (amd64) and `aarch64-unknown-linux-gnu` (arm64), built inside `rust:slim-bookworm` to match the glibc version of the runtime image.
- **Base Image:** `gcr.io/distroless/cc-debian12` (minimal, non-root, includes glibc).
- **CI:** pushing an `X.Y.Z` tag runs `release.yml`, which builds amd64/arm64 binaries and pushes a multi-arch image to `ghcr.io/trinhdaiphuc/bigquery-rs:X.Y.Z` and `:latest`.

## Local Development Stack (`docker-compose.yml`)
One service, `bigquery`: the pinned release image on port 4588, data in `~/.local/share/bq-local`
(`BQ_LOCAL_DATA` overrides), 2 CPUs. `build` rebuilds it locally from `Dockerfile.stagecache` with `JOBS=2`.

## Environment Variables
- `FLOCI_DUCK_PORT`: HTTP server port (default: 3000; compose uses 4588).
- `FLOCI_DUCK_DATA`: directory for the BigQuery DuckDB files, one per project.
- `FLOCI_DUCK_EXT_DIR`: Path to a local directory for DuckDB extensions (for offline use).
- `FLOCI_DUCK_LOG`: Logging level (e.g., `info`, `debug`).
- `FLOCI_DUCK_S3_REGION`: Default S3 region (default: `us-east-1`).
- `FLOCI_DUCK_S3_ACCESS_KEY`: Default S3 access key (default: `flociadmin`).
- `FLOCI_DUCK_S3_SECRET_KEY`: Default S3 secret key (default: `flociadmin`).
- `FLOCI_DUCK_S3_USE_SSL`: Default S3 SSL usage (default: derived from endpoint scheme).
- `FLOCI_DUCK_S3_URL_STYLE`: Default S3 URL style (default: `path`).

## Testing Strategy
- `cargo test` replays `rust/spec/translator/cases.jsonl` (6085 Java translator calls) and must match exactly.
- Unit tests in `src/executor.rs` verify SQL wrapping, variable substitution, and SQL escaping.
- `local/test_floci.sh` provides a CLI-based integration test for both Firehose and Athena modes.
