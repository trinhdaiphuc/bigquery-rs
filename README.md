# bigquery-rs

A local BigQuery emulator for running tests: point a BigQuery client (dbt, Airflow, Cube, the
Google SDKs) at `http://localhost:4588` with `BIGQUERY_EMULATOR_HOST` and it serves the BigQuery
REST API on DuckDB. It is a test tool, not a BigQuery replacement: fixture-sized data, one
process, no auth (any token is accepted).

> **Origin.** This is a fork of [floci-duck](https://github.com/floci-io/floci-duck) that carries
> only the BigQuery part of [floci-gcp](https://github.com/floci-io/floci-gcp), ported to Rust for
> running locally. The other floci-gcp services (Pub/Sub, GCS, IAM, ...) are not ported, the
> Java translator is replaced by an in-process Rust port, and floci-duck's S3 sidecar API
> (`/execute`, `/query`, Athena/Firehose modes) is removed. The `floci_*` SQL helpers, the
> `__floci` metadata schema and the "floci BigQuery emulator" error texts keep their names because
> the recorded translator cases depend on them.

## What it serves

- `/bigquery/v2/projects/{p}/datasets`, `.../datasets/{d}`, `.../datasets/{d}/tables`, `.../tables/{t}`
- `.../tables/{t}/insertAll`, `.../tables/{t}/data`
- `.../queries`, `.../queries/{job}`, `.../jobs` (insert, list), `.../jobs/{job}` (get, cancel, delete)
- `/upload/bigquery/v2/projects/{p}/jobs` (load jobs, multipart and resumable)
- Scripts, DML, DDL, `MERGE`, `INFORMATION_SCHEMA`, dbt's `insert_overwrite` and `priority` options.

Storage is one DuckDB file per project under `BQ_DATA` (dataset = schema, table = table),
so data survives restarts. BigQuery SQL is translated to DuckDB SQL in-process
(`src/bq/translator`). Known gaps: `copy` jobs and loads from `gs://`, Storage Read/Write gRPC;
`NUMERIC / INT64` returns FLOAT64, so money digits differ past ~15 significant digits.

## Run

```bash
docker compose -p bq-local up -d bigquery     # ghcr.io/trinhdaiphuc/bigquery-rs:<tag>, :4588
export BIGQUERY_EMULATOR_HOST=http://localhost:4588
```

Data lives in `~/.local/share/bq-local` (`BQ_LOCAL_DATA` overrides). Delete `<project>.duckdb*`
there to start from zero. Release images are built by `.github/workflows/release.yml` on a
`X.Y.Z` tag and published to `ghcr.io/trinhdaiphuc/bigquery-rs`.

From source (needs `protoc`, from the `protobuf-compiler` package, for `zetasketch-rs`):

```bash
cargo build --release -j 2
BQ_DATA=$HOME/.local/share/bq-local ./target/release/bigquery-rs
```

## Tests

- `cargo test`: unit tests, plus `golden_cases`, which replays the 6085 calls recorded from the
  Java translator in `rust/spec/translator/cases.jsonl` and requires an exact match. How to
  record them again: `rust/spec/translator/README.md`.
- `TRANSLATOR_GOLDEN_PRIVATE=<file> cargo test golden_private_corpus` replays a private corpus of
  real queries kept outside this repository.

## Configuration

| Variable | Default | Meaning |
| :--- | :--- | :--- |
| `BQ_PORT` | `4588` | HTTP port. |
| `BQ_DATA` | in-memory | Directory for the DuckDB files, one per project. Unset keeps everything in memory. |
| `BQ_LOG` | `info` | Log filter (`tracing` `EnvFilter` syntax, e.g. `debug`). |
| `BQ_EXT_DIR` | DuckDB default | DuckDB extension directory, for offline use. |

## SQL compatibility helpers

Every DuckDB connection the store opens registers these helpers; the translator emits them for
the BigQuery functions DuckDB lacks. Function names are case-insensitive, as in DuckDB.

| Helper | Inputs and behavior |
| :--- | :--- |
| `farm_fingerprint(value)` | FarmHash Fingerprint64 for `VARCHAR` or `BLOB`; returns signed `BIGINT`, matching BigQuery `FARM_FINGERPRINT`. |
| `floci_length(value)` | Character count for `VARCHAR`; byte count for `BLOB`. |
| `floci_byte_length(value)` | Byte count for `VARCHAR` or `BLOB`. |
| `ip_from_string(text)`, `safe_ip_from_string(text)` | Parse IPv4 or IPv6 text into a 4- or 16-byte `BLOB`. The `safe_` form returns `NULL` for invalid input; the other form errors with BigQuery's `NET.IP_FROM_STRING() encountered an unparseable IP-address: <text>`. |
| `ip_to_string(bytes)` | Render a 4- or 16-byte IP `BLOB`; other widths are errors quoting BigQuery's message. |
| `ip_trunc(bytes, prefix_length)` | Zero host bits in a 4- or 16-byte IP `BLOB`; validates the address width and prefix length with BigQuery's messages. |
| `BLOB << BIGINT`, `BLOB & BLOB` | Fixed-width, big-endian byte shift and bitwise AND. Shifts must be non-negative; AND operands must have equal widths. |
| `bit_count(BLOB)`, `repeat(BLOB, BIGINT)`, `concat(BLOB, ...)` | Byte-oriented versions of these helpers. `repeat` rejects negative counts; `concat` accepts two through eight `BLOB` arguments. |
| `floci_hll_init(value[, precision])` | Aggregate that builds a BigQuery-compatible ZetaSketch HLL++ `BLOB` as rows arrive, over `VARCHAR`, `BLOB` or signed integer values, with BigQuery's precision range of 10 to 24 (the sketch bytes match the ones BigQuery produces for the same input). The precision defaults to 15. An all-`NULL` group produces `NULL`; `DECIMAL` values are rejected. |
| `floci_hll_extract(sketch)` | Returns the approximate cardinality of an HLL++ sketch; `NULL` returns `0`. |
| `floci_hll_merge(sketch)`, `floci_hll_merge_partial(sketch)` | Aggregates that merge the HLL++ `BLOB` of each row as it arrives, returning the estimate or a serialized merged sketch. A group with no sketch yields `0` and `NULL`, respectively, and sketches of incompatible types are rejected rather than merged into a partial answer. |
| `json_extract_array(input[, path])` | Returns a list suitable for `UNNEST`; a `VARCHAR` input returns `VARCHAR[]` and a `JSON` input returns `JSON[]`. The default path is `$`. |
| `floci_to_json_string(value[, pretty_print])` | Serializes scalars and nested DuckDB values to JSON. `TIMESTAMPTZ` values are UTC ISO-8601 strings; `TIMESTAMP` values have no offset; `DECIMAL` values follow BigQuery, as a JSON string with the trailing zeros dropped when the value has a fractional part and as a JSON number when it is integral, quoted when a JSON number cannot hold it exactly (an absolute value beyond 2^53). A `NULL` value serializes as the JSON text `null`; a `NULL` `pretty_print` returns `NULL`. |

For example:

```sql
SELECT
  farm_fingerprint('1footrue'),
  ip_to_string(ip_from_string('192.0.2.1')),
  floci_to_json_string({'at': TIMESTAMPTZ '2024-01-02 03:04:05+00'});
```

## License

This project is licensed under the MIT License - see the [LICENSE](LICENSE) file for details (or MIT if not present).
