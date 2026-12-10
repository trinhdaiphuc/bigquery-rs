use super::engine;
use super::meta::{Obj, quote_ident, quote_literal};
use super::{BqError, store};
use crate::executor::Database;
use serde_json::Value;
use tracing::info;

pub const SCHEMA: &str = "_floci_information_schema";

const VIEWS: &[(&str, &[&str])] = &[
    (
        "SCHEMATA",
        &[
            "catalog_name STRING",
            "schema_name STRING",
            "schema_owner STRING",
            "creation_time TIMESTAMP",
            "last_modified_time TIMESTAMP",
            "location STRING",
            "ddl STRING",
            "default_collation_name STRING",
            "sync_status JSON",
        ],
    ),
    (
        "TABLES",
        &[
            "table_catalog STRING",
            "table_schema STRING",
            "table_name STRING",
            "table_type STRING",
            "managed_table_type STRING",
            "is_insertable_into STRING",
            "is_fine_grained_mutations_enabled STRING",
            "is_typed STRING",
            "is_change_history_enabled STRING",
            "creation_time TIMESTAMP",
            "base_table_catalog STRING",
            "base_table_schema STRING",
            "base_table_name STRING",
            "snapshot_time_ms TIMESTAMP",
            "replica_source_catalog STRING",
            "replica_source_schema STRING",
            "replica_source_name STRING",
            "replication_status STRING",
            "replication_error STRING",
            "ddl STRING",
            "default_collation_name STRING",
            "sync_status JSON",
            "upsert_stream_apply_watermark TIMESTAMP",
        ],
    ),
    (
        "COLUMNS",
        &[
            "table_catalog STRING",
            "table_schema STRING",
            "table_name STRING",
            "column_name STRING",
            "ordinal_position INTEGER",
            "is_nullable STRING",
            "data_type STRING",
            "is_generated STRING",
            "generation_expression STRING",
            "is_stored STRING",
            "is_hidden STRING",
            "is_updatable STRING",
            "is_system_defined STRING",
            "is_partitioning_column STRING",
            "clustering_ordinal_position INTEGER",
            "collation_name STRING",
            "column_default STRING",
            "rounding_mode STRING",
            "policy_tags STRING REPEATED",
            "is_identity STRING",
            "identity_generation STRING",
            "identity_start INTEGER",
            "identity_increment INTEGER",
            "identity_maximum INTEGER",
            "identity_minimum INTEGER",
            "identity_cycle STRING",
        ],
    ),
    (
        "COLUMN_FIELD_PATHS",
        &[
            "table_catalog STRING",
            "table_schema STRING",
            "table_name STRING",
            "column_name STRING",
            "field_path STRING",
            "data_type STRING",
            "description STRING",
            "collation_name STRING",
            "rounding_mode STRING",
            "policy_tags STRING REPEATED",
        ],
    ),
    (
        "TABLE_OPTIONS",
        &[
            "table_catalog STRING",
            "table_schema STRING",
            "table_name STRING",
            "option_name STRING",
            "option_type STRING",
            "option_value STRING",
        ],
    ),
    (
        "VIEWS",
        &[
            "table_catalog STRING",
            "table_schema STRING",
            "table_name STRING",
            "view_definition STRING",
            "check_option STRING",
            "use_standard_sql STRING",
        ],
    ),
    (
        "PARTITIONS",
        &[
            "table_catalog STRING",
            "table_schema STRING",
            "table_name STRING",
            "partition_id STRING",
            "total_rows INTEGER",
            "total_logical_bytes INTEGER",
            "total_billable_bytes INTEGER",
            "last_modified_time TIMESTAMP",
            "storage_tier STRING",
        ],
    ),
];

#[derive(Clone)]
enum Cell {
    Null,
    Str(String),
    Int(i64),
    Millis(Option<i64>),
    EmptyList,
}

type Row = Vec<(&'static str, Cell)>;

fn s(v: impl Into<String>) -> Cell {
    Cell::Str(v.into())
}

fn opt(v: Option<&str>) -> Cell {
    v.map_or(Cell::Null, s)
}

fn millis(o: &Obj, k: &str) -> Cell {
    Cell::Millis(o.get(k).and_then(|v| {
        v.as_str()
            .and_then(|t| t.parse().ok())
            .or_else(|| v.as_i64())
    }))
}

fn quote(v: &str) -> String {
    format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
}

fn location(ds: &Obj) -> String {
    ds.get("location")
        .and_then(Value::as_str)
        .filter(|l| !l.trim().is_empty())
        .unwrap_or("US")
        .to_string()
}

fn fields(table: &Obj) -> Vec<Value> {
    table
        .get("schema")
        .and_then(|s| s["fields"].as_array())
        .cloned()
        .unwrap_or_default()
}

fn view_def(table: &Obj) -> Option<&Value> {
    table
        .get("view")
        .or_else(|| table.get("materializedView"))
        .filter(|v| v.is_object())
}

fn view_query(table: &Obj) -> Option<&str> {
    view_def(table).and_then(|v| v["query"].as_str())
}

fn data_type(f: &Value) -> String {
    let element = match f["type"].as_str().unwrap_or("STRING") {
        "INTEGER" | "INT64" => "INT64".to_string(),
        "FLOAT" | "FLOAT64" => "FLOAT64".to_string(),
        "BOOLEAN" | "BOOL" => "BOOL".to_string(),
        "RECORD" | "STRUCT" => format!(
            "STRUCT<{}>",
            f["fields"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| format!("{} {}", c["name"].as_str().unwrap_or(""), data_type(c)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => other.to_string(),
    };
    if f["mode"] == "REPEATED" {
        format!("ARRAY<{element}>")
    } else {
        element
    }
}

fn partition_field(table: &Obj) -> Option<&str> {
    ["timePartitioning", "rangePartitioning"]
        .iter()
        .find_map(|k| table.get(*k).and_then(|p| p["field"].as_str()))
}

fn ingestion_time(table: &Obj) -> bool {
    table
        .get("timePartitioning")
        .is_some_and(|p| p.is_object() && p.get("field").is_none())
}

fn base(p: &str, d: &str, t: &str) -> Row {
    vec![
        ("table_catalog", s(p)),
        ("table_schema", s(d)),
        ("table_name", s(t)),
    ]
}

fn table_ddl(p: &str, d: &str, t: &str, table: &Obj) -> String {
    let name = format!("`{p}.{d}.{t}`");
    if let Some(q) = view_query(table) {
        let kind = if table.get("type").and_then(Value::as_str) == Some("MATERIALIZED_VIEW") {
            "MATERIALIZED VIEW"
        } else {
            "VIEW"
        };
        return format!("CREATE {kind} {name}\nAS {q};");
    }
    let fs = fields(table);
    let mut ddl = format!("CREATE TABLE {name}");
    if !fs.is_empty() {
        ddl.push_str("\n(\n");
        for (i, f) in fs.iter().enumerate() {
            ddl.push_str(&format!(
                "  {} {}",
                f["name"].as_str().unwrap_or(""),
                data_type(f)
            ));
            if f["mode"] == "REQUIRED" {
                ddl.push_str(" NOT NULL");
            }
            if let Some(desc) = f["description"].as_str() {
                ddl.push_str(&format!(" OPTIONS(description={})", quote(desc)));
            }
            ddl.push_str(if i + 1 < fs.len() { ",\n" } else { "\n" });
        }
        ddl.push(')');
    }
    if let Some(tp) = table.get("timePartitioning").filter(|v| v.is_object()) {
        let ty = tp["type"]
            .as_str()
            .map_or("null".to_string(), str::to_string);
        ddl.push_str("\nPARTITION BY ");
        match tp["field"].as_str() {
            None if ty == "DAY" => ddl.push_str("_PARTITIONDATE"),
            None => ddl.push_str(&format!("TIMESTAMP_TRUNC(_PARTITIONTIME, {ty})")),
            Some(field) => {
                let sf = fs.iter().find(|c| {
                    c["name"]
                        .as_str()
                        .is_some_and(|n| n.eq_ignore_ascii_case(field))
                });
                let actual = sf.and_then(|c| c["name"].as_str()).unwrap_or(field);
                match sf.and_then(|c| c["type"].as_str()).unwrap_or("") {
                    "DATE" if ty == "DAY" => ddl.push_str(actual),
                    "DATE" => ddl.push_str(&format!("DATE_TRUNC({actual}, {ty})")),
                    "DATETIME" => ddl.push_str(&format!("DATETIME_TRUNC({actual}, {ty})")),
                    _ => ddl.push_str(&format!("TIMESTAMP_TRUNC({actual}, {ty})")),
                }
            }
        }
    } else if let Some(rp) = table.get("rangePartitioning")
        && let (Some(field), Some(r)) = (
            rp["field"].as_str(),
            rp.get("range").filter(|r| r.is_object()),
        )
    {
        let n = |k: &str| match &r[k] {
            Value::String(x) => x.clone(),
            Value::Null => "null".into(),
            v => v.to_string(),
        };
        ddl.push_str(&format!(
            "\nPARTITION BY RANGE_BUCKET({field}, GENERATE_ARRAY({}, {}, {}))",
            n("start"),
            n("end"),
            n("interval")
        ));
    }
    ddl.push(';');
    ddl
}

fn schemata_row(p: &str, ds: &Obj, d: &str) -> Row {
    let mut ddl = format!("CREATE SCHEMA `{p}.{d}`\nOPTIONS(\n");
    if let Some(desc) = ds.get("description").and_then(Value::as_str) {
        ddl.push_str(&format!("  description={},\n", quote(desc)));
    }
    ddl.push_str(&format!(
        "  location={}\n);",
        quote(&location(ds).to_lowercase())
    ));
    vec![
        ("catalog_name", s(p)),
        ("schema_name", s(d)),
        ("schema_owner", Cell::Null),
        ("creation_time", millis(ds, "creationTime")),
        ("last_modified_time", millis(ds, "lastModifiedTime")),
        ("location", s(location(ds))),
        ("ddl", s(ddl)),
        ("default_collation_name", Cell::Null),
        ("sync_status", Cell::Null),
    ]
}

fn tables_row(p: &str, d: &str, t: &str, table: &Obj) -> Row {
    let view = view_query(table).is_some();
    let kind = match table.get("type").and_then(Value::as_str).unwrap_or("TABLE") {
        "VIEW" => "VIEW",
        "MATERIALIZED_VIEW" => "MATERIALIZED VIEW",
        "EXTERNAL" => "EXTERNAL",
        "SNAPSHOT" => "SNAPSHOT",
        _ => "BASE TABLE",
    };
    let mut row = base(p, d, t);
    row.extend([
        ("table_type", s(kind)),
        (
            "managed_table_type",
            if view { Cell::Null } else { s("NATIVE") },
        ),
        ("is_insertable_into", s(if view { "NO" } else { "YES" })),
        ("is_fine_grained_mutations_enabled", s("NO")),
        ("is_typed", s("NO")),
        ("is_change_history_enabled", s("NO")),
        ("creation_time", millis(table, "creationTime")),
        ("ddl", s(table_ddl(p, d, t, table))),
    ]);
    row
}

#[expect(
    clippy::too_many_arguments,
    reason = "mirrors one INFORMATION_SCHEMA.COLUMNS row"
)]
fn column_row(
    p: &str,
    d: &str,
    t: &str,
    name: &str,
    ordinal: Option<i64>,
    nullable: &str,
    ty: String,
    system: bool,
    partitioning: bool,
) -> Row {
    let yes = |b| s(if b { "YES" } else { "NO" });
    let mut row = base(p, d, t);
    row.extend([
        ("column_name", s(name)),
        ("ordinal_position", ordinal.map_or(Cell::Null, Cell::Int)),
        ("is_nullable", s(nullable)),
        ("data_type", s(ty)),
        ("is_generated", s("NEVER")),
        ("is_hidden", yes(system)),
        ("is_system_defined", yes(system)),
        ("is_partitioning_column", yes(partitioning)),
        ("policy_tags", Cell::EmptyList),
        ("is_identity", s("NO")),
    ]);
    row
}

fn column_rows(p: &str, d: &str, t: &str, table: &Obj) -> Vec<Row> {
    let pf = partition_field(table);
    let mut rows: Vec<Row> = fields(table)
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let name = f["name"].as_str().unwrap_or("");
            let part = pf.is_some_and(|x| x.eq_ignore_ascii_case(name));
            column_row(
                p,
                d,
                t,
                name,
                Some(i as i64 + 1),
                if f["mode"] == "REQUIRED" { "NO" } else { "YES" },
                data_type(f),
                false,
                part,
            )
        })
        .collect();
    if ingestion_time(table) {
        rows.push(column_row(
            p,
            d,
            t,
            "_PARTITIONTIME",
            None,
            "YES",
            "TIMESTAMP".into(),
            true,
            true,
        ));
        let day = table["timePartitioning"]["type"]
            .as_str()
            .is_some_and(|x| x.eq_ignore_ascii_case("DAY"));
        if day {
            rows.push(column_row(
                p,
                d,
                t,
                "_PARTITIONDATE",
                None,
                "YES",
                "DATE".into(),
                true,
                true,
            ));
        }
    }
    rows
}

fn field_paths(
    rows: &mut Vec<Row>,
    p: &str,
    d: &str,
    t: &str,
    column: &str,
    prefix: &str,
    f: &Value,
) {
    let name = f["name"].as_str().unwrap_or("");
    let path = if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}.{name}")
    };
    let mut row = base(p, d, t);
    row.extend([
        ("column_name", s(column)),
        ("field_path", s(path.clone())),
        ("data_type", s(data_type(f))),
        ("description", opt(f["description"].as_str())),
        ("policy_tags", Cell::EmptyList),
    ]);
    rows.push(row);
    if f["type"] == "RECORD" {
        for c in f["fields"].as_array().into_iter().flatten() {
            field_paths(rows, p, d, t, column, &path, c);
        }
    }
}

fn option_rows(db: &Database, p: &str, d: &str, t: &str, table: &Obj) -> Result<Vec<Row>, BqError> {
    let mut rows = Vec::new();
    let mut add = |name: &str, ty: &str, value: String| {
        let mut row = base(p, d, t);
        row.extend([
            ("option_name", s(name)),
            ("option_type", s(ty)),
            ("option_value", s(value)),
        ]);
        rows.push(row);
    };
    if let Some(v) = table.get("description").and_then(Value::as_str) {
        add("description", "STRING", quote(v));
    }
    if let Some(v) = table.get("friendlyName").and_then(Value::as_str) {
        add("friendly_name", "STRING", quote(v));
    }
    if let Some(l) = table
        .get("labels")
        .and_then(Value::as_object)
        .filter(|l| !l.is_empty())
    {
        let items: Vec<_> = l
            .iter()
            .map(|(k, v)| format!("STRUCT({}, {})", quote(k), quote(v.as_str().unwrap_or(""))))
            .collect();
        add(
            "labels",
            "ARRAY<STRUCT<STRING, STRING>>",
            format!("[{}]", items.join(", ")),
        );
    }
    let exp = table.get("expirationTime").and_then(|v| {
        v.as_str()
            .and_then(|x| x.parse::<i64>().ok())
            .or_else(|| v.as_i64())
    });
    if let Some(ms) = exp {
        let ts: String = db
            .query_row(
                &format!("SELECT strftime(epoch_ms({ms}::BIGINT), '%Y-%m-%dT%H:%M:%S.%gZ')"),
                [],
                |r| r.get(0),
            )
            .map_err(engine::sql_error)?;
        add(
            "expiration_timestamp",
            "TIMESTAMP",
            format!("TIMESTAMP {}", quote(&ts)),
        );
    }
    Ok(rows)
}

fn partition_rows(
    db: &Database,
    p: &str,
    d: &str,
    t: &str,
    table: &Obj,
) -> Result<Vec<Row>, BqError> {
    if view_query(table).is_some() {
        return Ok(Vec::new());
    }
    let src = format!("{}.{}", quote_ident(d), quote_ident(t));
    let col = |f: &str| {
        let actual = fields(table)
            .iter()
            .filter_map(|c| c["name"].as_str().map(str::to_string))
            .find(|n| n.eq_ignore_ascii_case(f))
            .unwrap_or_else(|| f.to_string());
        quote_ident(&actual)
    };
    let tp = table.get("timePartitioning").filter(|v| v.is_object());
    let rp = table.get("rangePartitioning").filter(|v| v.is_object());
    let id = match (tp, rp) {
        (None, None) => "NULL".to_string(),
        (Some(tp), _) if tp["field"].is_string() => {
            let f = col(tp["field"].as_str().unwrap_or_default());
            let fmt = match tp["type"].as_str().unwrap_or("DAY").to_uppercase().as_str() {
                "HOUR" => "%Y%m%d%H",
                "MONTH" => "%Y%m",
                "YEAR" => "%Y",
                _ => "%Y%m%d",
            };
            format!(
                "CASE WHEN {f} IS NULL THEN '__NULL__' WHEN {f}::DATE < DATE '1960-01-01' OR {f}::DATE > DATE '2159-12-31' THEN '__UNPARTITIONED__' ELSE strftime({f}::TIMESTAMP, '{fmt}') END"
            )
        }
        (_, Some(rp)) if rp["field"].is_string() => {
            let f = col(rp["field"].as_str().unwrap_or_default());
            let n = |k: &str| match &rp["range"][k] {
                Value::String(x) => x.parse::<i64>().ok(),
                v => v.as_i64(),
            };
            match (n("start"), n("end"), n("interval")) {
                (Some(a), Some(b), Some(i)) if i > 0 => format!(
                    "CASE WHEN {f} IS NULL THEN '__NULL__' WHEN {f} < {a} OR {f} >= {b} THEN '__UNPARTITIONED__' ELSE ({a} + ({f} - {a}) // {i} * {i})::VARCHAR END"
                ),
                _ => format!("CASE WHEN {f} IS NULL THEN '__NULL__' ELSE '__UNPARTITIONED__' END"),
            }
        }
        _ => "'__UNPARTITIONED__'".to_string(),
    };
    let unpartitioned = tp.is_none() && rp.is_none();
    let sql = format!(
        "SELECT {id} AS pid, count(*)::BIGINT, coalesce(sum(octet_length(encode(to_json(s)::VARCHAR))), 0)::BIGINT FROM {src} s GROUP BY pid ORDER BY min(s.rowid)"
    );
    let mut st = db.prepare(&sql).map_err(engine::sql_error)?;
    let found = st
        .query_map([], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .map_err(engine::sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(engine::sql_error)?;
    let found = if unpartitioned && found.is_empty() {
        vec![(None, 0, 0)]
    } else {
        found
    };
    Ok(found
        .into_iter()
        .map(|(pid, n, bytes)| {
            let mut row = base(p, d, t);
            row.extend([
                ("partition_id", opt(pid.as_deref())),
                ("total_rows", Cell::Int(n)),
                ("total_logical_bytes", Cell::Int(bytes)),
                ("total_billable_bytes", Cell::Int(bytes)),
                ("last_modified_time", millis(table, "lastModifiedTime")),
                ("storage_tier", s("ACTIVE")),
            ]);
            row
        })
        .collect())
}

fn rows(
    db: &Database,
    p: &str,
    view: &str,
    dataset: Option<&str>,
    region: Option<&str>,
) -> Result<Vec<Row>, BqError> {
    let datasets: Vec<(String, Obj)> = match dataset {
        Some(d) => {
            let ds = store::get_dataset(db, d)?
                .ok_or_else(|| BqError::not_found(format!("Not found: Dataset {p}:{d}")))?;
            vec![(d.to_string(), ds)]
        }
        None => store::list_datasets(db)?
            .into_iter()
            .filter(|ds| region.is_none_or(|r| location(ds).eq_ignore_ascii_case(r)))
            .filter_map(|ds| {
                ds["datasetReference"]["datasetId"]
                    .as_str()
                    .map(|id| (id.to_string(), ds.clone()))
            })
            .collect(),
    };
    let mut out = Vec::new();
    for (d, ds) in &datasets {
        if view == "SCHEMATA" {
            out.push(schemata_row(p, ds, d));
            continue;
        }
        for table in store::list_tables(db, d)? {
            let t = table["tableReference"]["tableId"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            match view {
                "TABLES" => out.push(tables_row(p, d, &t, &table)),
                "COLUMNS" => out.extend(column_rows(p, d, &t, &table)),
                "COLUMN_FIELD_PATHS" => {
                    for f in fields(&table) {
                        field_paths(&mut out, p, d, &t, f["name"].as_str().unwrap_or(""), "", &f);
                    }
                }
                "TABLE_OPTIONS" => out.extend(option_rows(db, p, d, &t, &table)?),
                "VIEWS" => {
                    if let Some(q) = view_query(&table) {
                        let legacy = view_def(&table).is_some_and(|v| v["useLegacySql"] == true);
                        let mut row = base(p, d, &t);
                        row.extend([
                            ("view_definition", s(q)),
                            ("check_option", Cell::Null),
                            ("use_standard_sql", s(if legacy { "NO" } else { "YES" })),
                        ]);
                        out.push(row);
                    }
                }
                _ => out.extend(partition_rows(db, p, d, &t, &table)?),
            }
        }
    }
    Ok(out)
}

fn literal(cell: &Cell, ty: &str) -> String {
    match cell {
        Cell::Null | Cell::Millis(None) => format!("NULL::{ty}"),
        Cell::Str(v) => quote_literal(v),
        Cell::Int(n) => n.to_string(),
        Cell::Millis(Some(ms)) => format!("epoch_ms({ms})::TIMESTAMPTZ"),
        Cell::EmptyList => "[]::VARCHAR[]".into(),
    }
}

fn duck(ty: &str, repeated: bool) -> String {
    let base = match ty {
        "INTEGER" => "BIGINT",
        "TIMESTAMP" => "TIMESTAMPTZ",
        "JSON" => "JSON",
        _ => "VARCHAR",
    };
    if repeated {
        format!("{base}[]")
    } else {
        base.into()
    }
}

pub fn stage(db: &Database, refs: &[Value]) -> Result<(), BqError> {
    if refs.is_empty() {
        return Ok(());
    }
    let p: String = db
        .query_row("SELECT current_database()", [], |r| r.get(0))
        .map_err(engine::sql_error)?;
    db.execute_batch(&format!(
        "CREATE SCHEMA IF NOT EXISTS {};",
        quote_ident(SCHEMA)
    ))
    .map_err(engine::sql_error)?;
    for r in refs {
        let view = r["view"].as_str().unwrap_or_default();
        let Some((_, cols)) = VIEWS.iter().find(|(v, _)| *v == view) else {
            return Err(BqError::not_found(format!(
                "Not found: INFORMATION_SCHEMA.{view}"
            )));
        };
        let (dataset, region) = (r["dataset"].as_str(), r["region"].as_str());
        let scope = match dataset {
            Some(d) => format!("ds_{d}"),
            None => format!("region_{}", region.unwrap_or("us")),
        };
        let name = format!(
            "{}__{}",
            view.to_lowercase(),
            scope
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '_' {
                    c
                } else {
                    '_'
                })
                .collect::<String>()
        );
        let defs: Vec<(&str, String)> = cols
            .iter()
            .map(|c| {
                let parts: Vec<&str> = c.split(' ').collect();
                (parts[0], duck(parts[1], parts.len() > 2))
            })
            .collect();
        let target = format!("{}.{}", quote_ident(SCHEMA), quote_ident(&name));
        let ddl = defs
            .iter()
            .map(|(n, t)| format!("{} {t}", quote_ident(n)))
            .collect::<Vec<_>>()
            .join(", ");
        db.execute_batch(&format!("CREATE OR REPLACE TABLE {target} ({ddl});"))
            .map_err(engine::sql_error)?;
        let found = rows(db, &p, view, dataset, region)?;
        let count = found.len();
        for chunk in found.chunks(500) {
            let values: Vec<String> = chunk
                .iter()
                .map(|row| {
                    let cells: Vec<String> = defs
                        .iter()
                        .map(|(n, t)| {
                            row.iter()
                                .find(|(k, _)| k == n)
                                .map_or_else(|| format!("NULL::{t}"), |(_, c)| literal(c, t))
                        })
                        .collect();
                    format!("({})", cells.join(", "))
                })
                .collect();
            db.execute_batch(&format!(
                "INSERT INTO {target} VALUES {};",
                values.join(", ")
            ))
            .map_err(engine::sql_error)?;
        }
        info!(project = %p, view, dataset = ?dataset, region = ?region, rows = count, "INFORMATION_SCHEMA staged");
    }
    Ok(())
}

pub fn cleanup(db: &Database) -> anyhow::Result<()> {
    db.execute_batch(&format!(
        "DROP SCHEMA IF EXISTS {} CASCADE;",
        quote_ident(SCHEMA)
    ))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn renders_types_and_ddl() {
        let rec = json!({"name": "r", "type": "RECORD", "mode": "REPEATED", "fields": [{"name": "a", "type": "INTEGER"}]});
        assert_eq!(data_type(&rec), "ARRAY<STRUCT<a INT64>>");
        let table = json!({
            "schema": {"fields": [{"name": "id", "type": "INTEGER", "mode": "REQUIRED"}, {"name": "d", "type": "DATE", "description": "x\"y"}]},
            "timePartitioning": {"type": "DAY", "field": "d"}
        });
        let Value::Object(t) = table else {
            unreachable!()
        };
        assert_eq!(
            table_ddl("p", "ds", "t", &t),
            "CREATE TABLE `p.ds.t`\n(\n  id INT64 NOT NULL,\n  d DATE OPTIONS(description=\"x\\\"y\")\n)\nPARTITION BY d;"
        );
    }
}
