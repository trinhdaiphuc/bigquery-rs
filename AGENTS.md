# Project Memory: bigquery-rs

## Project Vision
`bigquery-rs` is a local BigQuery emulator for running tests (dbt, Airflow, Cube against
`BIGQUERY_EMULATOR_HOST=http://localhost:4588`). It is a fork of `floci-duck` carrying only the
BigQuery part of `floci-gcp`, ported to Rust for local runs: BigQuery REST API in `src/bq/`, one
persistent DuckDB file per project, and the BigQuery SQL translator ported in-process to
`src/bq/translator/`. Port decisions: `rust/DECISIONS.md`; translator oracle: `rust/spec/translator/`.

The S3 sidecar inherited from floci-duck (`/execute`, `/query`) was removed. Names that stay
`floci`: the `floci_*` SQL helpers, the `__floci` metadata schema and the "floci BigQuery emulator"
error texts; the recorded translator cases depend on them, so do not rename them.

## Core Architecture
- **Web Layer:** Axum/Tokio, routes in `src/bq/{resources,tabledata,jobs}.rs` plus `GET /health`; body limit 256 MB.
- **Engine:** DuckDB (`bundled`), one store (`src/bq/store.rs`) that attaches one file per project; metadata in its `__floci` schema.
- **SQL:** `src/bq/translate.rs` calls the in-process translator `src/bq/translator/` (BigQuery SQL → DuckDB SQL).
- **Compat functions:** `src/executor.rs` opens connections and registers the BigQuery shims (FarmHash, NET.*, HLL++, `floci_to_json_string`, ...).

## Build & Deployment
- **Targets:** `x86_64-unknown-linux-gnu` (amd64) and `aarch64-unknown-linux-gnu` (arm64), built inside `rust:slim-trixie` to match the glibc version of the runtime image.
- **Base Image:** `gcr.io/distroless/cc-debian13` (minimal, non-root, includes glibc).
- **CI:** pushing an `X.Y.Z` tag runs `release.yml`, which builds amd64/arm64 binaries and pushes a multi-arch image to `ghcr.io/trinhdaiphuc/bigquery-rs:X.Y.Z` and `:latest`.

## Local Development Stack (`docker-compose.yml`)
One service, `bigquery`: the pinned release image on port 4588, data in `~/.local/share/bq-local`
(`BQ_LOCAL_DATA` overrides), 2 CPUs. `build` rebuilds it locally from `Dockerfile.stagecache` with `JOBS=2`.

## Environment Variables
- `BQ_PORT`: HTTP port (default: 4588).
- `BQ_DATA`: directory for the DuckDB files, one per project; unset keeps them in memory.
- `BQ_LOG`: log filter (default: `info`).
- `BQ_EXT_DIR`: local DuckDB extension directory (offline use).

## Testing Strategy
- `cargo test -j 2` replays `rust/spec/translator/cases.jsonl` (6085 Java translator calls) and must match exactly.
- Unit tests in `src/executor.rs` cover the compat functions; `src/bq/` has tests per module.
