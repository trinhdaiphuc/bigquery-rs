# Decisions: port floci-gcp BigQuery to Rust inside floci-duck

Reference: floci-gcp branch `perf-fixes` (403b8f70), no longer checked out; its translator changes and recorder are in `spec/translator/floci-gcp-oracle.patch`.

## ADR-001: Port only BigQuery
Status: accepted (2026-12-09)
Context: the bq-local kit disables every other floci-gcp service.
Decision: floci-duck becomes the BigQuery emulator; the other 28 floci-gcp services are dropped.
Consequences: floci-gcp is reference only once the port is done.

## ADR-002: Cut over in one switch
Status: accepted (2026-12-09)
Context: the user prefers rebuilding the docker stack once over running a proxying front door.
Decision: no front door. floci-duck serves the BigQuery REST API on :4588 itself; the kit compose switches when a wave passes the smoke.
Consequences: an unported route returns 501 instead of falling back to Java. Wave 1 still calls Java for SQL translation (ADR-003), so the stack keeps a floci-gcp container until wave 2.

## ADR-003: DuckDB is the primary store; port storage and queries first, the translator second
Status: accepted (2026-12-09)
Context: floci-gcp keeps every row in the JVM heap and re-stages tables into a fresh DuckDB per query.
Decision: one persistent DuckDB file per project, schema = dataset, table = table; metadata (schemas, options, jobs) in the `__floci` schema of the same file. Wave 1 ports the REST API, the query/script/DML engine and loads, and asks the Java translator through a small `/translate` endpoint (the translator reads no table data). Wave 2 ports `SqlDialectTranslator` with its 367 tests and the cost-dbt SQL corpus as cases.
Consequences: queries read tables in place, nothing is re-staged, the heap limit goes away.

## ADR-004: Equivalence bar
Status: accepted (2026-12-09)
Decision: responses equal after normalizing job ids, timestamps, etags and key order; errors match status code and `reason`, not message text.

## ADR-005: No data migration
Status: accepted (2026-12-09)
Decision: the new store starts empty; the kit re-seeds.

## ADR-006: Port by measured traffic
Status: accepted (2026-12-09)
Decision: routes the kit calls (floci-gcp request log during the smoke) first; the rest are decided at the end.

## ADR-007: Checkpoint after each wave
Status: accepted (2026-12-09)
Decision: stop after each wave with smoke and replay results for the user's go-ahead.
