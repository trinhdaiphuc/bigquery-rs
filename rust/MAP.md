# Port map

Goal: floci-duck serves BigQuery on a persistent DuckDB store; floci-gcp kept as reference.
Decisions: [DECISIONS.md](DECISIONS.md) (ADR-001..007).

## Traffic measured (smoke 2026-12-09, partial)
GET tables list 24, POST jobs 15, GET datasets 13, POST queries 10, GET table 6, GET queries/{id} 3,
POST upload jobs 1, POST datasets 1. No Storage Read/Write gRPC seen.

## Wave 1: store + REST + query engine (translator stays Java)
| Unit | Java source | State |
|---|---|---|
| store: DuckDB file per project, `__floci` metadata | new | open |
| types: BigQuery schema <-> DuckDB, RowCodec, DuckTypes | RowCodec, DuckTypes, model/* | ported |
| datasets + tables REST | BigQueryController, BigQueryService 152-520 | ported |
| insertAll + tabledata.list | BigQueryService 520-720 | ported (partition decorator open) |
| query/jobs: queries, jobs insert/get/list, getQueryResults | BigQueryService 720-1000, 7268-7400 | ported |
| script engine + DML + DDL | BigQueryService 1000-6350 | ported (ALTER SET OPTIONS with literal values); ALTER option expressions, EXECUTE IMMEDIATE, _SESSION open |
| load via multipart / resumable upload | BigQueryUploadController, BigQueryService runLoad, BigQueryLoadFiles | ported: src/bq/jobs/load.rs |
| copy + load from gs:// sourceUris | BigQueryService 6446-7268 | open (unported error; needs GCS) |
| INFORMATION_SCHEMA | InformationSchema | ported (src/bq/infoschema.rs) |
| translate seam: Java `/translate` endpoint | new in floci-gcp | done (BigQueryTranslateController) |

## Wave 2: translator
| SqlDialectTranslator (19k lines, 367 tests) | open |

## Wave 3: decide
Storage Read/Write gRPC, Avro/Arrow export: no measured traffic yet.

## Out of scope
Every non-BigQuery floci-gcp service (ADR-001).

## Known translator bugs (smoke run floci_smoke_1, from claude-14)

| # | Symptom | Fix | Models |
|---|---|---|---|
| T1 | `a, b LEFT JOIN c` binds as `a, (b LEFT JOIN c)` in DuckDB: "Non-inner join on correlated columns" | rewrite top-level `,` to `CROSS JOIN` | 2 private dbt models |
| T2 | `SAFE_DIVIDE(SUM(p) OVER (PARTITION BY c), 1)` over a CTE doing `vp.*` + LEFT JOIN: "<column> is ambiguous" | qualify window refs inside the SAFE_DIVIDE rewrite | 1 private dbt model |
| T3 | `CREATE OR REPLACE TABLE FUNCTION` unsupported | translate to a DuckDB table macro | 1 private dbt post-hook |

## Status (2026-12-09)
Replay: 1616 match / 310 diff (1926 exchanges with uploads); each remaining category is listed in spec/known-diffs.md.
