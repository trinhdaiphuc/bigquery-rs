# Known diffs: Rust BigQuery vs Java floci-gcp

The `java-http.jsonl` file records Java's HTTP traffic. Replaying it against the Rust server gives **1616 matching exchanges and 310 diffs** (1926 exchanges, including the 31 `/upload/bigquery` ones; a few `bq-duck-it` and `bq-is-it` query cases (random UUIDs, current time, unordered rows) flip between runs, so the match count moves within about 1614–1618). Every diff falls into one of the categories below. Many diffs are knock-on effects: an earlier unported call means a later GET or query on the same resource fails.

| Count | Category | Reason |
|---|---|---|
| ~8 | `INFORMATION_SCHEMA` views | Ported in `src/bq/infoschema.rs`. Remaining diffs: `creation_time` reflects when the replay ran; dataset order in SCHEMATA (Rust sorts by id); `expiration_timestamp` and other OPTIONS that Rust does not apply; and PARTITIONS on ingestion-time tables (see the next row). |
| ~25 | `_PARTITIONTIME` / `_PARTITIONDATE` pseudo-columns | Ingestion-time partition pseudo-columns are not stored. Queries that filter or insert on them return 400, and partition counts differ. |
| ~20 | `ALTER … SET OPTIONS` with expression values | `ALTER TABLE/VIEW … SET OPTIONS` with literal values (description, friendly_name, labels, expiration_timestamp) is ported. Option values that are expressions or query parameters (`CONCAT(?, ?)`, `TIMESTAMP_ADD(...)`), and their type checks, return the `unported` error. |
| 19 + 6 | Load jobs from `gs://` sourceUris, and copy jobs | Not ported: GCS is out of scope. Uploaded loads (multipart and resumable `/upload/bigquery`) are ported in `src/bq/jobs/load.rs`. |
| 2 | Load `statistics.load.outputBytes` | Java sums the Jackson JSON size of each row; Rust sums DuckDB `to_json`, so TIMESTAMP and NUMERIC rows differ by a few bytes. |
| 1 | Resumable session idle timeout | Rust keeps upload sessions until they finish or are cancelled; Java's reaper expires idle ones (404). |
| 4 | Partition decorator (`t$2026…`) on tabledata and load destinations | Not ported. |
| ~45 | Java 400, Rust 200 | Rust skips some validation: table and column OPTIONS, `NOT NULL` on temp tables, a duplicate or parameterless temp function, a duplicate `CLUSTER BY`, `require_partition_filter`, `partition_expiration_days`. |
| ~40 | `error.message` text | The error happens in both, but DuckDB's message is passed through instead of Java's rewording. |
| ~35 | Row values | Mostly comes from the partition pseudo-columns and the unported ALTER/load paths that seed those tables. The rest is DuckDB function semantics, such as `EXCEPT` and `EXCLUDE` on a struct `*`. |
| ~20 | `EXECUTE IMMEDIATE` and `_SESSION` in scripts | Dynamic SQL and session tables are not ported. Tables those scripts create are later a 404. |
| 11 | `destinationTable` on GET job | DDL and DML jobs in Java report a destination table. Rust only reports one for SELECT. |
| 10 | `friendlyName` | Taken from `CREATE TABLE … OPTIONS(friendly_name=…)`. Table OPTIONS are not applied. |
| 10 | `numLongTermBytes` | Java omits it on tables created through DDL. Rust always returns `"0"`. |
| 6 | `jobReference.location` on dryRun and failed jobs | Rust only resolves the location when the job runs, so DML errors and dry-run scripts report `US` or `""`. |
| ~10 | `schema`, `description`, `totalRows`, `expirationTime`, and similar | Comes from the unported OPTIONS and ALTER paths. |

Scope: the cost-dbt smoke does not use any of these paths. Its BigQuery traffic is queries, scripts, DDL and DML, `insertAll`, `tabledata`, and multipart uploads from `dbt seed`. The categories above matter only for broader BigQuery API parity.
