use super::engine::{self, Column};
use super::meta::{Obj, quote_ident};
use super::resources::{
    body_obj, dataset_or_404, etag, insert_dataset, insert_table, now_ms, remove_dataset,
    stored_table, sync_data_table, table_or_404,
};
use super::tabledata::{DataParams, encode_row, fields_of, page, read_rows, ts_format};
use super::translate::{self, Request};
use super::{BqError, State, blocking, store, unported};
use crate::executor::Database;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, Query, State as AxState},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::LazyLock;
use tracing::{info, warn};

const _ANON: &str = "_floci_anon";

mod load;
mod script;

pub fn routes() -> Router<State> {
    Router::new()
        .route("/bigquery/v2/projects/{p}/queries", post(query))
        .route(
            "/bigquery/v2/projects/{p}/queries/{job}",
            get(query_results),
        )
        .route(
            "/bigquery/v2/projects/{p}/jobs",
            post(insert_job).get(list_jobs),
        )
        .route("/bigquery/v2/projects/{p}/jobs/{job}", get(get_job))
        .route(
            "/bigquery/v2/projects/{p}/jobs/{job}/cancel",
            post(cancel_job),
        )
        .route(
            "/bigquery/v2/projects/{p}/jobs/{job}/delete",
            axum::routing::delete(delete_job),
        )
        .route(
            "/upload/bigquery/v2/projects/{p}/jobs",
            post(load::upload).put(load::chunk).delete(load::cancel),
        )
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
struct Job {
    project_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    job_id: Option<String>,
    location: String,
    job_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    query: Option<String>,
    state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    creation_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    statement_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_bytes_processed: Option<String>,
    #[serde(default)]
    dry_run: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    schema: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    destination_dataset_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    destination_table_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    num_dml_affected_rows: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dml_stats: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ddl_operation_performed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ddl_target_table: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ddl_target_dataset: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    load_configuration: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    load_statistics: Option<Value>,
}

impl Job {
    fn failed(&self) -> bool {
        self.error_reason.is_some()
    }
}

fn save(db: &Database, job: &Job) -> Result<(), BqError> {
    let Some(id) = &job.job_id else { return Ok(()) };
    let created = job
        .creation_time
        .as_deref()
        .and_then(|c| c.parse().ok())
        .unwrap_or_default();
    store::put_job(
        db,
        id,
        created,
        &serde_json::to_string(job).map_err(anyhow::Error::from)?,
    )?;
    Ok(())
}

fn load(db: &Database, id: &str) -> Result<Option<Job>, BqError> {
    match store::get_job(db, id)? {
        Some(body) => Ok(Some(
            serde_json::from_str(&body).map_err(anyhow::Error::from)?,
        )),
        None => Ok(None),
    }
}

fn job_or_404(db: &Database, p: &str, id: &str, location: Option<&str>) -> Result<Job, BqError> {
    let located = location.filter(|l| !l.trim().is_empty());
    match load(db, id)? {
        Some(job) if located.is_none_or(|l| l.eq_ignore_ascii_case(&job.location)) => Ok(job),
        _ => Err(BqError::not_found(format!(
            "Not found: Job {p}:{}{id}",
            located.map(|l| format!("{l}.")).unwrap_or_default()
        ))),
    }
}

#[derive(Clone)]
struct Options {
    sql: String,
    default_dataset: Option<String>,
    default_project: Option<String>,
    params: Vec<Value>,
    mode: Option<String>,
    legacy: Option<bool>,
    destination: Option<(Option<String>, Option<String>, Option<String>)>,
    write: Option<String>,
    create: Option<String>,
    schema_updates: Vec<String>,
    time_partitioning: Option<Value>,
    range_partitioning: Option<Value>,
    script_incompatible: bool,
}

fn string(v: Option<&Value>, field: &str) -> Result<Option<String>, BqError> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        _ => Err(BqError::invalid_query(format!("{field} must be a string"))),
    }
}

fn disposition(
    v: Option<&Value>,
    field: &str,
    allowed: &[&str],
) -> Result<Option<String>, BqError> {
    let value = string(v, field)?;
    if let Some(x) = &value
        && !allowed.contains(&x.as_str())
    {
        return Err(BqError::invalid(format!("Invalid value for {field}: {x}")));
    }
    Ok(value)
}

fn object(v: Option<&Value>, field: &str) -> Result<Option<Value>, BqError> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(o @ Value::Object(_)) => Ok(Some(o.clone())),
        _ => Err(BqError::invalid_query(format!("{field} must be an object"))),
    }
}

fn query_options(c: &Obj) -> Result<Options, BqError> {
    let dd = c.get("defaultDataset").filter(|v| v.is_object());
    let default_dataset = dd
        .map(|d| string(d.get("datasetId"), "defaultDataset.datasetId"))
        .transpose()?
        .flatten();
    let default_project = dd
        .map(|d| string(d.get("projectId"), "defaultDataset.projectId"))
        .transpose()?
        .flatten();
    let destination = c
        .get("destinationTable")
        .filter(|v| v.is_object())
        .map(|d| -> Result<_, BqError> {
            Ok((
                string(d.get("projectId"), "destinationTable.projectId")?,
                string(d.get("datasetId"), "destinationTable.datasetId")?,
                string(d.get("tableId"), "destinationTable.tableId")?,
            ))
        })
        .transpose()?;
    let sql = string(c.get("query"), "query")?;
    let params = match c.get("queryParameters") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => {
            if a.iter().any(|e| !e.is_object()) {
                return Err(BqError::invalid_query(
                    "Each entry of queryParameters must be an object",
                ));
            }
            a.clone()
        }
        _ => return Err(BqError::invalid_query("queryParameters must be an array")),
    };
    let mode = string(c.get("parameterMode"), "parameterMode")?;
    let write = disposition(
        c.get("writeDisposition"),
        "writeDisposition",
        &[
            "WRITE_TRUNCATE",
            "WRITE_TRUNCATE_DATA",
            "WRITE_APPEND",
            "WRITE_EMPTY",
        ],
    )?;
    let create = disposition(
        c.get("createDisposition"),
        "createDisposition",
        &["CREATE_IF_NEEDED", "CREATE_NEVER"],
    )?;
    let schema_updates = match c.get("schemaUpdateOptions") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|e| string(Some(e), "schemaUpdateOptions entry").map(Option::unwrap_or_default))
            .collect::<Result<_, _>>()?,
        _ => {
            return Err(BqError::invalid_query(
                "schemaUpdateOptions must be an array",
            ));
        }
    };
    Ok(Options {
        sql: script::quote_dashed(&sql.unwrap_or_default()),
        default_dataset,
        default_project,
        params,
        mode,
        legacy: c.get("useLegacySql").and_then(Value::as_bool),
        destination,
        write,
        create,
        schema_updates,
        time_partitioning: object(c.get("timePartitioning"), "timePartitioning")?,
        range_partitioning: object(c.get("rangePartitioning"), "rangePartitioning")?,
        script_incompatible: [
            "clustering",
            "destinationEncryptionConfiguration",
            "userDefinedFunctionResources",
        ]
        .iter()
        .any(|k| c.contains_key(*k)),
    })
}

impl Options {
    fn data_project(&self, p: &str) -> String {
        match (&self.default_dataset, &self.default_project) {
            (Some(_), Some(dp)) if !dp.trim().is_empty() => dp.clone(),
            _ => p.to_string(),
        }
    }

    fn request(&self, op: &'static str, sql: &str, p: &str, params: Vec<Value>) -> Request {
        Request {
            op,
            sql: sql.to_string(),
            project_id: self.data_project(p),
            job_project_id: p.to_string(),
            default_dataset_id: self.default_dataset.clone(),
            query_parameters: params,
            parameter_mode: self.mode.clone(),
        }
    }

    fn positional(&self) -> bool {
        self.mode
            .as_deref()
            .is_some_and(|m| m.eq_ignore_ascii_case("POSITIONAL"))
            || self
                .params
                .first()
                .is_some_and(|p| p.get("name").is_none_or(Value::is_null))
    }
}

#[derive(Clone)]
struct Location(Option<String>);

impl Location {
    fn admit(&mut self, db: &Database, p: &str, d: &str) -> Result<(), BqError> {
        let Some(ds) = store::get_dataset(db, d)? else {
            return Ok(());
        };
        let at = ds
            .get("location")
            .and_then(Value::as_str)
            .unwrap_or("US")
            .to_string();
        match &self.0 {
            None => self.0 = Some(at),
            Some(l) if !l.eq_ignore_ascii_case(&at) => {
                return Err(BqError::not_found(format!(
                    "Not found: Dataset {p}:{d} was not found in location {l}"
                )));
            }
            _ => {}
        }
        Ok(())
    }

    fn resolved(&self) -> String {
        self.0.clone().unwrap_or_else(|| "US".into())
    }
}

fn reserve(db: &Database, p: &str, id: Option<&str>) -> Result<String, BqError> {
    let id = match id.filter(|i| !i.trim().is_empty()) {
        Some(i) => i.to_string(),
        None => format!("job_{}", uuid::Uuid::new_v4().simple()),
    };
    if store::get_job(db, &id)?.is_some() {
        return Err(BqError::duplicate(format!("Already Exists: Job {p}:{id}")));
    }
    Ok(id)
}

fn str_field<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

fn target_of(statement: &Value) -> Option<(String, String)> {
    let t = statement.get("target")?;
    Some((
        str_field(t, "datasetId")?.to_string(),
        str_field(t, "tableId")?.to_string(),
    ))
}

async fn run_query(
    s: State,
    p: String,
    o: Options,
    job_id: Option<String>,
    location: Option<String>,
    dry_run: bool,
) -> Result<Job, BqError> {
    let mut job = Job {
        project_id: p.clone(),
        job_type: "QUERY".into(),
        query: Some(o.sql.clone()),
        state: "DONE".into(),
        dry_run,
        ..Job::default()
    };
    if !dry_run {
        let (s2, p2) = (s.clone(), p.clone());
        job.job_id =
            Some(blocking(move || reserve(&*s2.project(&p2)?, &p2, job_id.as_deref())).await?);
    }
    if o.legacy == Some(true) {
        return Err(BqError::invalid_query(
            "Legacy SQL is not supported by the floci BigQuery emulator; set useLegacySql to false to run GoogleSQL.",
        ));
    }
    let classified = translate::call(&s, &o.request("classify", &o.sql, &p, Vec::new())).await?;
    if classified["script"].as_bool() == Some(true) {
        let has_options = o.destination.is_some()
            || o.write.is_some()
            || o.create.is_some()
            || !o.schema_updates.is_empty()
            || o.time_partitioning.is_some()
            || o.range_partitioning.is_some()
            || o.script_incompatible;
        if has_options {
            return Err(BqError::invalid_query(
                "Destination, disposition, schema update, partitioning, clustering, encryption, and user-defined function resource options cannot be set for multi-statement queries.",
            ));
        }
        if o.positional() && !o.params.is_empty() {
            return Err(BqError::invalid_query(
                "Positional query parameters are not supported in multi-statement scripts.",
            ));
        }
        job.statement_type = Some("SCRIPT".into());
        job.creation_time = Some(now_ms().to_string());
        job.total_bytes_processed = Some("0".into());
        let loc = Location(location.filter(|l| !l.trim().is_empty()));
        let items = classified["procedural"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let job = script::run(s.clone(), p.clone(), o, items, job, loc, dry_run).await?;
        return persist(s, p, job).await;
    }
    let statement = classified["statement"].clone();
    job.creation_time = Some(now_ms().to_string());
    job.total_bytes_processed = Some("0".into());
    let loc = Location(location.filter(|l| !l.trim().is_empty()));
    let (job, _) = run_statement(
        s.clone(),
        p.clone(),
        o,
        statement,
        String::new(),
        job,
        loc,
        dry_run,
        false,
    )
    .await?;
    if dry_run {
        return Ok(job);
    }
    persist(s, p, job).await
}

async fn persist(s: State, p: String, job: Job) -> Result<Job, BqError> {
    if job.dry_run {
        return Ok(job);
    }
    blocking(move || {
        save(&*s.project(&p)?, &job)?;
        info!(project = %p, job = ?job.job_id, statement = ?job.statement_type, "query job saved");
        Ok(job)
    })
    .await
}

#[expect(
    clippy::too_many_arguments,
    reason = "the shared tail of a query and a script leaf"
)]
async fn run_statement(
    s: State,
    p: String,
    o: Options,
    statement: Value,
    setup: String,
    mut job: Job,
    mut loc: Location,
    dry_run: bool,
    leaf: bool,
) -> Result<(Job, Location), BqError> {
    let kind = str_field(&statement, "kind").unwrap_or("QUERY").to_string();
    if !leaf {
        job.statement_type = str_field(&statement, "statementType").map(str::to_string);
    }
    info!(project = %p, job = ?job.job_id, kind = %kind, dry_run, leaf, "statement started");
    match kind.as_str() {
        "QUERY" => {
            let tr = translate::call(&s, &o.request("script", &o.sql, &p, o.params.clone())).await?;
            blocking(move || {
                let db = s.project(&p)?;
                if let Some((_, Some(d), _)) = &o.destination {
                    loc.admit(&db, &p, d)?;
                }
                for t in tr["translation"]["tables"].as_array().into_iter().flatten() {
                    if str_field(t, "projectId").is_none_or(|tp| tp == p)
                        && let Some(d) = str_field(t, "datasetId")
                    {
                        loc.admit(&db, &p, d)?;
                    }
                }
                for r in tr["translation"]["informationSchema"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    match (str_field(r, "dataset"), str_field(r, "region")) {
                        (Some(d), _) => loc.admit(&db, &p, d)?,
                        (None, Some(region)) if loc.0.is_none() => {
                            loc.0 = Some(region.to_uppercase())
                        }
                        _ => {}
                    }
                }
                job.location = loc.resolved();
                let staged = Staged::new(&db, &tr)?;
                let columns = engine::columns(&engine::describe(&db, &staged.sql)?)?;
                job.schema = Some(engine::schema_of(&columns));
                if dry_run {
                    return Ok((job, loc));
                }
                let id = job.job_id.clone().unwrap_or_default();
                match &o.destination {
                    Some(dest) => {
                        let (d, t) =
                            write_destination(&db, &p, &o, dest, &staged.sql, &columns, &id)?;
                        job.destination_dataset_id = Some(d);
                        job.destination_table_id = Some(t);
                    }
                    None => {
                        let t = format!("anon_{id}");
                        store::create_schema(&db, _ANON)?;
                        db.execute_batch(&format!(
                            "DROP TABLE IF EXISTS {}.{};",
                            quote_ident(_ANON),
                            quote_ident(&t)
                        ))
                        .map_err(engine::sql_error)?;
                        engine::materialize(&db, &staged.sql, _ANON, &t, &columns)?;
                        put_anon(&db, &p, &t, engine::schema_of(&columns))?;
                        job.destination_dataset_id = Some(_ANON.into());
                        job.destination_table_id = Some(t);
                    }
                }
                drop(staged);
                info!(project = %p, job = %id, "query done");
                Ok((job, loc))
            })
            .await
        }
        "INSERT" | "UPDATE" | "DELETE" | "MERGE" => {
            let tr = translate::call(&s, &o.request("script", &o.sql, &p, o.params.clone())).await?;
            blocking(move || {
                let db = s.project(&p)?;
                let (d, t) = target_of(&tr["translation"]["finalStatement"])
                    .ok_or_else(|| BqError::invalid_query("A DML script must end with INSERT, UPDATE, DELETE or MERGE."))?;
                loc.admit(&db, &p, &d)?;
                job.location = loc.resolved();
                let mut table = table_or_404(&db, &p, &d, &t)?;
                if table.get("type").and_then(Value::as_str) != Some("TABLE") {
                    return Err(BqError::invalid_query(format!(
                        "Cannot run {} on view {p}:{d}.{t}",
                        job.statement_type.as_deref().unwrap_or(&kind)
                    )));
                }
                let staged = Staged::new(&db, &tr)?;
                if dry_run {
                    db.execute_batch(&format!("EXPLAIN {}", staged.sql)).map_err(engine::sql_error)?;
                    return Ok((job, loc));
                }
                let (ins, upd, del) = run_dml(&db, &kind, &staged.sql)?;
                drop(staged);
                let mut stats = Obj::new();
                if matches!(kind.as_str(), "INSERT" | "MERGE") {
                    stats.insert("insertedRowCount".into(), ins.to_string().into());
                }
                if matches!(kind.as_str(), "UPDATE" | "MERGE") {
                    stats.insert("updatedRowCount".into(), upd.to_string().into());
                }
                if matches!(kind.as_str(), "DELETE" | "MERGE") {
                    stats.insert("deletedRowCount".into(), del.to_string().into());
                }
                job.num_dml_affected_rows = Some((ins + upd + del).to_string());
                job.dml_stats = Some(Value::Object(stats));
                touch(&db, &d, &t, &mut table)?;
                info!(project = %p, job = ?job.job_id, dataset = %d, table = %t, affected = ins + upd + del, "DML done");
                Ok((job, loc))
            })
            .await
        }
        _ => {
            let body = match (kind.as_str(), str_field(&statement, "querySql")) {
                ("CREATE_TABLE" | "CREATE_VIEW" | "CREATE_TABLE_FUNCTION", Some(q)) => {
                    let params = match statement["queryFirstParameter"].as_u64() {
                        Some(n) if o.positional() => {
                            o.params.iter().skip(n as usize).cloned().collect()
                        }
                        _ => o.params.clone(),
                    };
                    Some(
                        translate::call(&s, &o.request("script", &format!("{setup}{q}"), &p, params))
                            .await?,
                    )
                }
                _ => None,
            };
            blocking(move || {
                let db = s.project(&p)?;
                let admitted = match (kind.as_str(), target_of(&statement)) {
                    ("CREATE_SCHEMA" | "DROP_SCHEMA", _) => str_field(&statement, "datasetTarget").map(str::to_string),
                    (_, Some((d, _))) => Some(d),
                    _ => None,
                };
                if let Some(d) = &admitted {
                    loc.admit(&db, &p, d)?;
                }
                job.location = loc.resolved();
                if dry_run {
                    return Ok((job, loc));
                }
                execute_statement(&db, &p, &kind, &statement, body.as_ref(), &mut job)?;
                info!(project = %p, job = ?job.job_id, kind = %kind, ddl = ?job.ddl_operation_performed, "statement done");
                Ok((job, loc))
            })
            .await
        }
    }
}

fn put_anon(db: &Database, p: &str, t: &str, schema: Value) -> Result<(), BqError> {
    let mut table = Obj::new();
    table.insert("kind".into(), "bigquery#table".into());
    table.insert("id".into(), format!("{p}:{_ANON}.{t}").into());
    table.insert(
        "tableReference".into(),
        json!({"projectId": p, "datasetId": _ANON, "tableId": t}),
    );
    table.insert("type".into(), "TABLE".into());
    table.insert("schema".into(), schema);
    table.insert("creationTime".into(), now_ms().to_string().into());
    touch(db, _ANON, t, &mut table)
}

fn touch(db: &Database, d: &str, t: &str, table: &mut Obj) -> Result<(), BqError> {
    let count: i64 = db
        .query_row(
            &format!("SELECT count(*) FROM {}.{}", quote_ident(d), quote_ident(t)),
            [],
            |r| r.get(0),
        )
        .map_err(engine::sql_error)?;
    table.insert("numRows".into(), count.to_string().into());
    table.insert("lastModifiedTime".into(), now_ms().to_string().into());
    table.insert("etag".into(), etag().into());
    store::put_table(db, d, t, table)?;
    Ok(())
}

fn run_dml(db: &Database, kind: &str, sql: &str) -> Result<(u64, u64, u64), BqError> {
    if kind != "MERGE" {
        let n = db.execute(sql, []).map_err(engine::sql_error)? as u64;
        return Ok(match kind {
            "INSERT" => (n, 0, 0),
            "UPDATE" => (0, n, 0),
            _ => (0, 0, n),
        });
    }
    let mut st = db.prepare(sql).map_err(engine::sql_error)?;
    let actions = st
        .query_map([], |r| r.get::<_, String>("merge_action"))
        .map_err(engine::sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(engine::sql_error)?;
    let count = |a: &str| actions.iter().filter(|x| *x == a).count() as u64;
    Ok((count("INSERT"), count("UPDATE"), count("DELETE")))
}

static _STAGED_VIEW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^CREATE (?:OR REPLACE )?VIEW ("(?:[^"]|"")+")\.("(?:[^"]|"")+") AS"#)
        .expect("static regex")
});

fn replaceable(sql: &str) -> String {
    sql.replace(
        "CREATE TEMP TABLE _floci_unicode_casefold(",
        "CREATE OR REPLACE TEMP TABLE _floci_unicode_casefold(",
    )
    .replace(
        "CREATE MACRO _floci_nfkc_casefold(",
        "CREATE OR REPLACE TEMP MACRO _floci_nfkc_casefold(",
    )
}

struct Staged<'a> {
    db: &'a Database,
    views: Vec<String>,
    sql: String,
}

impl<'a> Staged<'a> {
    fn new(db: &'a Database, tr: &Value) -> Result<Self, BqError> {
        let mut staged = Staged {
            db,
            views: Vec::new(),
            sql: String::new(),
        };
        for ddl in tr["stage"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let ddl = match ddl.strip_prefix("CREATE VIEW ") {
                Some(rest) => format!("CREATE OR REPLACE VIEW {rest}"),
                None => replaceable(ddl),
            };
            if let Some(c) = _STAGED_VIEW.captures(&ddl) {
                staged.views.push(format!("{}.{}", &c[1], &c[2]));
            }
            db.execute_batch(&ddl).map_err(engine::sql_error)?;
        }
        let t = &tr["translation"];
        super::infoschema::stage(
            db,
            t["informationSchema"]
                .as_array()
                .map_or(&[][..], Vec::as_slice),
        )?;
        if let Some(setup) = t["setupSql"].as_str().filter(|s| !s.trim().is_empty()) {
            db.execute_batch(&replaceable(setup))
                .map_err(engine::sql_error)?;
        }
        staged.sql = engine::trim_sql(t["sql"].as_str().unwrap_or_default()).to_string();
        Ok(staged)
    }

    fn cleanup(&self) -> anyhow::Result<()> {
        super::infoschema::cleanup(self.db)?;
        for v in &self.views {
            self.db
                .execute_batch(&format!("DROP VIEW IF EXISTS {v};"))?;
        }
        let names = |q: &str| -> anyhow::Result<Vec<String>> {
            let mut st = self.db.prepare(q)?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?;
            Ok(rows.collect::<Result<_, _>>()?)
        };
        for t in names("SELECT table_name FROM duckdb_tables() WHERE temporary")? {
            self.db
                .execute_batch(&format!("DROP TABLE IF EXISTS temp.{};", quote_ident(&t)))?;
        }
        for v in names("SELECT view_name FROM duckdb_views() WHERE temporary AND NOT internal")? {
            self.db
                .execute_batch(&format!("DROP VIEW IF EXISTS temp.{};", quote_ident(&v)))?;
        }
        for m in names(
            "SELECT function_name FROM duckdb_functions() WHERE database_name = 'temp' AND function_type = 'macro' AND NOT internal",
        )? {
            self.db.execute_batch(&format!(
                "DROP MACRO IF EXISTS temp.main.{};",
                quote_ident(&m)
            ))?;
        }
        for m in names(
            "SELECT function_name FROM duckdb_functions() WHERE database_name = 'temp' AND function_type = 'table_macro' AND NOT internal",
        )? {
            self.db.execute_batch(&format!(
                "DROP MACRO TABLE IF EXISTS temp.main.{};",
                quote_ident(&m)
            ))?;
        }
        Ok(())
    }
}

impl Drop for Staged<'_> {
    fn drop(&mut self) {
        if let Err(e) = self.cleanup() {
            warn!(error = %e, "staged query cleanup failed");
        }
    }
}

fn write_destination(
    db: &Database,
    p: &str,
    o: &Options,
    dest: &(Option<String>, Option<String>, Option<String>),
    sql: &str,
    columns: &[Column],
    id: &str,
) -> Result<(String, String), BqError> {
    let (dp, d, t) = dest;
    if dp.as_deref().is_some_and(|dp| dp != p) {
        return Err(BqError::invalid_query(
            "Cross-project destination tables are not supported by the floci BigQuery emulator",
        ));
    }
    let d = d
        .clone()
        .filter(|d| !d.trim().is_empty())
        .ok_or_else(|| BqError::invalid("destinationTable.datasetId is required"))?;
    let t = t
        .clone()
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| BqError::invalid("destinationTable.tableId is required"))?;
    if t.contains('$') {
        return Err(BqError::raw(
            501,
            "UNIMPLEMENTED".into(),
            "notImplemented",
            "partition decorator destinations are not ported yet",
        ));
    }
    dataset_or_404(db, p, &d)?;
    let scratch = format!("w_{id}");
    store::create_schema(db, _ANON)?;
    engine::materialize(db, sql, _ANON, &scratch, columns)?;
    let result = write_scratch(db, p, o, &d, &t, &scratch, columns);
    store::drop_table(db, _ANON, &scratch)?;
    result?;
    Ok((d, t))
}

fn write_scratch(
    db: &Database,
    p: &str,
    o: &Options,
    d: &str,
    t: &str,
    scratch: &str,
    columns: &[Column],
) -> Result<(), BqError> {
    let schema = engine::schema_of(columns);
    let target = format!("{}.{}", quote_ident(d), quote_ident(t));
    let copy = |by_name: bool| -> Result<(), BqError> {
        db.execute_batch(&format!(
            "INSERT INTO {target} {}SELECT * FROM {}.{};",
            if by_name { "BY NAME " } else { "" },
            quote_ident(_ANON),
            quote_ident(scratch)
        ))
        .map_err(engine::sql_error)
    };
    let Some(mut table) = stored_table(db, d, t)? else {
        if o.create.as_deref() == Some("CREATE_NEVER") {
            return Err(BqError::not_found(format!("Not found: Table {p}:{d}.{t}")));
        }
        if o.time_partitioning.is_some() && o.range_partitioning.is_some() {
            return Err(BqError::invalid(
                "timePartitioning and rangePartitioning are mutually exclusive",
            ));
        }
        let mut body = Obj::new();
        body.insert(
            "tableReference".into(),
            json!({"projectId": p, "datasetId": d, "tableId": t}),
        );
        body.insert("schema".into(), schema);
        for (k, v) in [
            ("timePartitioning", &o.time_partitioning),
            ("rangePartitioning", &o.range_partitioning),
        ] {
            if let Some(v) = v {
                body.insert(k.into(), v.clone());
            }
        }
        let mut table = insert_table(db, p, d, &body)?;
        if !columns.is_empty() {
            copy(false)?;
        }
        return touch(db, d, t, &mut table);
    };
    if table.get("type").and_then(Value::as_str) != Some("TABLE") {
        return Err(BqError::invalid_query(format!(
            "Cannot write query results to view {p}:{d}.{t}"
        )));
    }
    let write = o.write.as_deref().unwrap_or("WRITE_EMPTY");
    if write == "WRITE_TRUNCATE" {
        db.execute_batch(&format!("DROP TABLE IF EXISTS {target};"))
            .map_err(engine::sql_error)?;
        table.insert("schema".into(), schema);
        sync_data_table(db, d, t, &table)?;
        if !columns.is_empty() {
            copy(false)?;
        }
        return touch(db, d, t, &mut table);
    }
    let existing: Vec<String> = fields_of(&table)
        .iter()
        .filter_map(|f| f["name"].as_str().map(str::to_lowercase))
        .collect();
    for c in columns {
        let name = c.field["name"].as_str().unwrap_or_default();
        if !existing.contains(&name.to_lowercase()) {
            return Err(BqError::invalid_query(format!(
                "Provided Schema does not match Table {p}:{d}.{t}. Cannot add fields (field: {name})"
            )));
        }
    }
    match write {
        "WRITE_TRUNCATE_DATA" => {
            db.execute_batch(&format!("DELETE FROM {target};"))
                .map_err(engine::sql_error)?;
        }
        "WRITE_APPEND" => {}
        _ => {
            let n: i64 = db
                .query_row(&format!("SELECT count(*) FROM {target}"), [], |r| r.get(0))
                .map_err(engine::sql_error)?;
            if n > 0 {
                return Err(BqError::duplicate(format!(
                    "Already Exists: Table {p}:{d}.{t}"
                )));
            }
        }
    }
    if !columns.is_empty() {
        copy(true)?;
    }
    touch(db, d, t, &mut table)
}

fn execute_statement(
    db: &Database,
    p: &str,
    kind: &str,
    st: &Value,
    query: Option<&Value>,
    job: &mut Job,
) -> Result<(), BqError> {
    let target = target_of(st);
    let table_ref = |d: &str, t: &str| json!({"projectId": p, "datasetId": d, "tableId": t});
    match kind {
        "TRUNCATE" => {
            let (d, t) =
                target.ok_or_else(|| BqError::invalid_query("TRUNCATE needs a target table"))?;
            let mut table = table_or_404(db, p, &d, &t)?;
            if table.get("type").and_then(Value::as_str) != Some("TABLE") {
                return Err(BqError::invalid_query(format!(
                    "Cannot truncate view {p}:{d}.{t}"
                )));
            }
            let removed = if store::data_columns(db, &d, &t)?.is_empty() {
                0
            } else {
                db.execute(
                    &format!("DELETE FROM {}.{}", quote_ident(&d), quote_ident(&t)),
                    [],
                )
                .map_err(engine::sql_error)?
            };
            job.dml_stats = Some(json!({"deletedRowCount": removed.to_string()}));
            if removed > 0 || table.get("numRows").and_then(Value::as_str) != Some("0") {
                table.insert("numRows".into(), "0".into());
                table.insert("lastModifiedTime".into(), now_ms().to_string().into());
                store::put_table(db, &d, &t, &table)?;
            }
        }
        "DROP_TABLE" | "DROP_VIEW" => {
            let (d, t) =
                target.ok_or_else(|| BqError::invalid_query("DROP needs a target table"))?;
            job.ddl_target_table = Some(table_ref(&d, &t));
            let Some(existing) = stored_table(db, &d, &t)? else {
                if st["ifExists"].as_bool() != Some(true) {
                    return Err(BqError::not_found(format!("Not found: Table {p}:{d}.{t}")));
                }
                job.ddl_operation_performed = Some("SKIP".into());
                return Ok(());
            };
            let is_view = existing.get("view").is_some();
            if is_view != (kind == "DROP_VIEW") {
                return Err(BqError::invalid_query(format!(
                    "{p}:{d}.{t} is {}",
                    if is_view {
                        "a view; use DROP VIEW"
                    } else {
                        "a table; use DROP TABLE"
                    }
                )));
            }
            store::drop_table(db, &d, &t)?;
            job.ddl_operation_performed = Some("DROP".into());
        }
        "CREATE_SCHEMA" => {
            let d = str_field(st, "datasetTarget").unwrap_or_default();
            job.ddl_target_dataset = Some(json!({"projectId": p, "datasetId": d}));
            if store::get_dataset(db, d)?.is_some() {
                if st["ifNotExists"].as_bool() == Some(true) {
                    job.ddl_operation_performed = Some("SKIP".into());
                    return Ok(());
                }
                return Err(BqError::duplicate(format!(
                    "Already Exists: Dataset {p}:{d}"
                )));
            }
            let body = json!({"datasetReference": {"projectId": p, "datasetId": d}, "location": job.location});
            insert_dataset(db, p, body.as_object().unwrap_or(&Obj::new()))?;
            job.ddl_operation_performed = Some("CREATE".into());
        }
        "DROP_SCHEMA" => {
            let d = str_field(st, "datasetTarget").unwrap_or_default();
            job.ddl_target_dataset = Some(json!({"projectId": p, "datasetId": d}));
            if store::get_dataset(db, d)?.is_none() {
                if st["ifExists"].as_bool() != Some(true) {
                    return Err(BqError::not_found(format!("Not found: Dataset {p}:{d}")));
                }
                job.ddl_operation_performed = Some("SKIP".into());
                return Ok(());
            }
            remove_dataset(db, p, d, st["cascade"].as_bool() == Some(true))?;
            job.ddl_operation_performed = Some("DROP".into());
        }
        "CREATE_TABLE" | "CREATE_VIEW" => {
            let (d, t) =
                target.ok_or_else(|| BqError::invalid_query("CREATE needs a target table"))?;
            create_from_statement(db, p, &d, &t, kind, st, query, job)?;
        }
        "CREATE_TABLE_FUNCTION" => {
            let (d, t) = target
                .ok_or_else(|| BqError::invalid_query("CREATE TABLE FUNCTION needs a name"))?;
            dataset_or_404(db, p, &d)?;
            let tr = query
                .ok_or_else(|| BqError::invalid_query("CREATE TABLE FUNCTION needs a query"))?;
            let staged = Staged::new(db, tr)?;
            let params = st["columns"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| str_field(c, "name"))
                .map(quote_ident)
                .collect::<Vec<_>>()
                .join(", ");
            let flag = |k: &str| st[k].as_bool() == Some(true);
            let create = match (flag("orReplace"), flag("ifNotExists")) {
                (true, _) => "CREATE OR REPLACE MACRO",
                (_, true) => "CREATE MACRO IF NOT EXISTS",
                _ => "CREATE MACRO",
            };
            // Stored as a DuckDB table macro; BigQuery-side calls and routines.* are not ported yet.
            db.execute_batch(&format!(
                "{create} {}.{}({params}) AS TABLE {};",
                quote_ident(&d),
                quote_ident(&t),
                staged.sql
            ))
            .map_err(engine::sql_error)?;
            job.ddl_operation_performed = Some(if flag("orReplace") { "REPLACE" } else { "CREATE" }.into());
        }
        "ALTER_TABLE" | "ALTER_VIEW" => {
            let (d, t) =
                target.ok_or_else(|| BqError::invalid_query("ALTER needs a target table"))?;
            job.ddl_target_table = Some(table_ref(&d, &t));
            let Some(mut table) = stored_table(db, &d, &t)? else {
                if st["ifExists"].as_bool() != Some(true) {
                    return Err(BqError::not_found(format!("Not found: Table {p}:{d}.{t}")));
                }
                job.ddl_operation_performed = Some("SKIP".into());
                return Ok(());
            };
            let view = table.get("type").and_then(Value::as_str) == Some("VIEW");
            if view != (kind == "ALTER_VIEW") {
                let (form, kinds, is) = if view {
                    ("TABLE", "tables", "view")
                } else {
                    ("VIEW", "views", "table")
                };
                return Err(BqError::invalid_query(format!(
                    "ALTER {form} SET OPTIONS only supports setting options for {kinds}, while {t} is a(n) {is}"
                )));
            }
            let options = st["options"].as_object().cloned().unwrap_or_default();
            apply_table_options(&mut table, &options)?;
            table.insert("lastModifiedTime".into(), now_ms().to_string().into());
            table.insert("etag".into(), etag().into());
            store::put_table(db, &d, &t, &table)?;
            job.ddl_operation_performed = Some("ALTER".into());
        }
        _ => {
            return Err(BqError::invalid_query(format!(
                "Unsupported statement {}",
                str_field(st, "statementType").unwrap_or(kind)
            )));
        }
    }
    Ok(())
}

fn apply_table_options(table: &mut Obj, options: &Obj) -> Result<(), BqError> {
    for (option, field) in [
        ("description", "description"),
        ("friendly_name", "friendlyName"),
        ("expiration_timestamp", "expirationTime"),
        ("labels", "labels"),
    ] {
        let value = match options.get(option) {
            None => continue,
            Some(v) if v.is_object() && option != "labels" => {
                return Err(BqError::raw(
                    501,
                    "UNIMPLEMENTED".into(),
                    "notImplemented",
                    format!("ALTER SET OPTIONS {option} given as an expression is not ported yet"),
                ));
            }
            Some(Value::Number(n)) => Value::String(n.to_string()),
            Some(Value::Object(l)) if l.is_empty() => Value::Null,
            Some(v) => v.clone(),
        };
        if value.is_null() {
            table.remove(field);
        } else {
            table.insert(field.into(), value);
        }
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "one call site; mirrors the Java createFromStatement"
)]
fn create_from_statement(
    db: &Database,
    p: &str,
    d: &str,
    t: &str,
    kind: &str,
    st: &Value,
    query: Option<&Value>,
    job: &mut Job,
) -> Result<(), BqError> {
    dataset_or_404(db, p, d)?;
    job.ddl_target_table = Some(json!({"projectId": p, "datasetId": d, "tableId": t}));
    let existing = stored_table(db, d, t)?;
    let flag = |k: &str| st[k].as_bool() == Some(true);
    if existing.is_some() {
        if flag("ifNotExists") {
            job.ddl_operation_performed = Some("SKIP".into());
            return Ok(());
        }
        if !flag("orReplace") {
            return Err(BqError::duplicate(format!(
                "Already Exists: Table {p}:{d}.{t}"
            )));
        }
    }
    let mut body = Obj::new();
    body.insert(
        "tableReference".into(),
        json!({"projectId": p, "datasetId": d, "tableId": t}),
    );
    let mut scratch = None;
    if kind == "CREATE_VIEW" {
        let tr = query.ok_or_else(|| BqError::invalid_query("CREATE VIEW needs a query"))?;
        let staged = Staged::new(db, tr)?;
        let columns = engine::columns(&engine::describe(db, &staged.sql)?)?;
        let q = str_field(st, "querySql")
            .unwrap_or_default()
            .trim()
            .to_string();
        if flag("materialized") {
            body.insert("materializedView".into(), json!({"query": q}));
        } else {
            body.insert("view".into(), json!({"query": q, "useLegacySql": false}));
        }
        body.insert("schema".into(), engine::schema_of(&columns));
    } else if let Some(src) = st.get("copySource").filter(|v| v.is_object()) {
        let (sd, stid) = (
            str_field(src, "datasetId").unwrap_or_default(),
            str_field(src, "tableId").unwrap_or_default(),
        );
        let source = table_or_404(db, p, sd, stid)?;
        if source.get("type").and_then(Value::as_str) != Some("TABLE") {
            return Err(BqError::invalid_query(
                "CREATE TABLE COPY source must be a table, clone, or snapshot",
            ));
        }
        for k in [
            "schema",
            "description",
            "friendlyName",
            "labels",
            "timePartitioning",
            "rangePartitioning",
            "clustering",
        ] {
            if let Some(v) = source.get(k) {
                body.insert(k.into(), v.clone());
            }
        }
        scratch = Some(format!("{}.{}", quote_ident(sd), quote_ident(stid)));
    } else if let Some(tr) = query {
        let staged = Staged::new(db, tr)?;
        let columns = engine::columns(&engine::describe(db, &staged.sql)?)?;
        let name = format!("c_{}", job.job_id.as_deref().unwrap_or("dry"));
        store::create_schema(db, _ANON)?;
        engine::materialize(db, &staged.sql, _ANON, &name, &columns)?;
        body.insert("schema".into(), engine::schema_of(&columns));
        scratch = Some(format!("{}.{}", quote_ident(_ANON), quote_ident(&name)));
    } else if let Some(cols) = st.get("columns").filter(|v| v.is_array()) {
        body.insert("schema".into(), json!({"fields": cols}));
    }
    for k in ["timePartitioning", "rangePartitioning"] {
        if let Some(v) = st.get(k).filter(|v| v.is_object()) {
            body.insert(k.into(), v.clone());
        }
    }
    if let Some(c) = st.get("clusteringFields").filter(|v| v.is_array()) {
        body.insert("clustering".into(), json!({"fields": c}));
    }
    let result = replace_and_create(db, p, d, t, existing, &body, scratch.as_deref(), job);
    if let Some(s) = scratch.filter(|s| s.starts_with(&quote_ident(_ANON))) {
        db.execute_batch(&format!("DROP TABLE IF EXISTS {s};"))
            .map_err(engine::sql_error)?;
    }
    result
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal helper split from create_from_statement"
)]
fn replace_and_create(
    db: &Database,
    p: &str,
    d: &str,
    t: &str,
    existing: Option<Obj>,
    body: &Obj,
    rows_from: Option<&str>,
    job: &mut Job,
) -> Result<(), BqError> {
    if let Some(old) = &existing
        && !super::meta::same_partitioning(old, body)
    {
        return Err(BqError::invalid_query(
            "CREATE OR REPLACE TABLE cannot change the partitioning specification",
        ));
    }
    if existing.is_some() {
        store::drop_table(db, d, t)?;
    }
    let mut table = insert_table(db, p, d, body)?;
    if let Some(src) = rows_from
        && !store::data_columns(db, d, t)?.is_empty()
    {
        db.execute_batch(&format!(
            "INSERT INTO {}.{} SELECT * FROM {src};",
            quote_ident(d),
            quote_ident(t)
        ))
        .map_err(engine::sql_error)?;
        touch(db, d, t, &mut table)?;
    }
    job.ddl_operation_performed = Some(
        if existing.is_some() {
            "REPLACE"
        } else {
            "CREATE"
        }
        .into(),
    );
    Ok(())
}

/// /jobs records a failure as a DONE job with an error; duplicate ids and dry runs still raise.
async fn insert_query(
    s: State,
    p: String,
    o: Options,
    job_id: Option<String>,
    location: Option<String>,
    dry_run: bool,
) -> Result<Job, BqError> {
    let query = o.sql.clone();
    match run_query(
        s.clone(),
        p.clone(),
        o,
        job_id.clone(),
        location.clone(),
        dry_run,
    )
    .await
    {
        Ok(job) => Ok(job),
        Err(e) if dry_run || (e.code == 409 && e.message.starts_with("Already Exists: Job ")) => {
            Err(e)
        }
        Err(e) => {
            warn!(project = %p, reason = %e.reason, message = %e.message, "query job failed");
            blocking(move || {
                let db = s.project(&p)?;
                let id = reserve(&db, &p, job_id.as_deref())?;
                let reason = match (e.reason.as_str(), e.code) {
                    ("", 404) => "notFound".to_string(),
                    ("", 409) => "duplicate".to_string(),
                    ("", _) => "invalidQuery".to_string(),
                    (r, _) => r.to_string(),
                };
                let job = Job {
                    project_id: p.clone(),
                    job_id: Some(id),
                    location: location
                        .filter(|l| !l.trim().is_empty())
                        .unwrap_or_else(|| "US".into()),
                    job_type: "QUERY".into(),
                    query: Some(query),
                    state: "DONE".into(),
                    creation_time: Some(now_ms().to_string()),
                    error_reason: Some(reason),
                    error_message: Some(e.message),
                    ..Job::default()
                };
                save(&db, &job)?;
                Ok(job)
            })
            .await
        }
    }
}

fn job_reference(job: &Job) -> Value {
    let mut r = json!({"projectId": job.project_id});
    if let Some(id) = &job.job_id {
        r["jobId"] = id.clone().into();
    }
    r["location"] = job.location.clone().into();
    r
}

fn error_proto(job: &Job, location: Option<&str>) -> Value {
    let mut e = json!({"reason": job.error_reason});
    if let Some(l) = location {
        e["location"] = l.into();
    }
    e["message"] = job.error_message.clone().into();
    e
}

fn build_job(job: &Job) -> Value {
    let mut out = json!({"kind": "bigquery#job"});
    if let Some(id) = &job.job_id {
        out["id"] = format!("{}:{}.{id}", job.project_id, job.location).into();
    }
    out["jobReference"] = job_reference(job);
    if job.job_type == "LOAD" {
        out["configuration"] = json!({"jobType": "LOAD", "load": job.load_configuration});
        let mut status = json!({"state": job.state});
        if job.failed() {
            let e = error_proto(job, None);
            status["errorResult"] = e.clone();
            status["errors"] = json!([e]);
        }
        out["status"] = status;
        let c = &job.creation_time;
        let mut stats = json!({"creationTime": c, "startTime": c, "endTime": c});
        if let Some(l) = &job.load_statistics {
            stats["load"] = l.clone();
        }
        out["statistics"] = stats;
        return out;
    }
    let mut q = json!({"query": job.query, "useLegacySql": false});
    if let (Some(d), Some(t)) = (&job.destination_dataset_id, &job.destination_table_id) {
        q["destinationTable"] = json!({"projectId": job.project_id, "datasetId": d, "tableId": t});
    } else if let Some(t) = &job.ddl_target_table {
        q["destinationTable"] = t.clone();
    }
    let mut config = json!({"jobType": "QUERY", "query": q});
    if job.dry_run {
        config["dryRun"] = true.into();
    }
    out["configuration"] = config;
    let mut status = json!({"state": job.state});
    if job.failed() {
        let e = error_proto(job, Some("query"));
        status["errorResult"] = e.clone();
        status["errors"] = json!([e]);
    }
    out["status"] = status;
    if let Some(c) = &job.creation_time {
        let bytes = job
            .total_bytes_processed
            .clone()
            .unwrap_or_else(|| "0".into());
        let mut qs = json!({"totalBytesProcessed": bytes, "statementType": job.statement_type.as_deref().unwrap_or("SELECT")});
        if job.dry_run
            && let Some(s) = &job.schema
        {
            qs["schema"] = s.clone();
        }
        for (k, v) in [
            (
                "numDmlAffectedRows",
                job.num_dml_affected_rows.clone().map(Value::from),
            ),
            ("dmlStats", job.dml_stats.clone()),
            (
                "ddlOperationPerformed",
                job.ddl_operation_performed.clone().map(Value::from),
            ),
            ("ddlTargetTable", job.ddl_target_table.clone()),
            ("ddlTargetDataset", job.ddl_target_dataset.clone()),
        ] {
            if let Some(v) = v {
                qs[k] = v;
            }
        }
        out["statistics"] = json!({
            "creationTime": c, "startTime": c, "endTime": c, "totalBytesProcessed": bytes, "query": qs,
        });
    }
    out
}

fn dry_run_response(job: &Job) -> Value {
    json!({
        "kind": "bigquery#queryResponse",
        "jobReference": {"projectId": job.project_id, "location": job.location},
        "jobComplete": true,
        "schema": job.schema,
        "cacheHit": false,
        "totalBytesProcessed": job.total_bytes_processed.as_deref().unwrap_or("0"),
    })
}

fn query_response(db: &Database, job: &Job, kind: &str, q: &DataParams) -> Result<Value, BqError> {
    let mut resp = json!({"kind": kind, "jobReference": job_reference(job), "jobComplete": true});
    if job.failed() {
        resp["errors"] = json!([error_proto(job, None)]);
        return Ok(resp);
    }
    let (Some(d), Some(t)) = (&job.destination_dataset_id, &job.destination_table_id) else {
        resp["totalRows"] = "0".into();
        resp["cacheHit"] = false.into();
        resp["totalBytesProcessed"] = job.total_bytes_processed.as_deref().unwrap_or("0").into();
        if let Some(n) = &job.num_dml_affected_rows {
            resp["numDmlAffectedRows"] = n.clone().into();
        }
        if let Some(s) = &job.dml_stats {
            resp["dmlStats"] = s.clone();
        }
        return Ok(resp);
    };
    let (schema, fields) = if d == _ANON {
        let schema = job.schema.clone().unwrap_or_else(|| json!({"fields": []}));
        let fields = schema["fields"].as_array().cloned().unwrap_or_default();
        (schema, fields)
    } else {
        let table = table_or_404(db, &job.project_id, d, t)?;
        (
            table.get("schema").cloned().unwrap_or(Value::Null),
            fields_of(&table),
        )
    };
    let rows = read_rows(db, d, t, &fields)?;
    let (lo, hi, next) = page(rows.len(), q);
    let fmt = ts_format(q);
    resp["schema"] = schema;
    if lo < hi {
        resp["rows"] = rows[lo..hi]
            .iter()
            .map(|r| encode_row(&fields, r, fmt))
            .collect();
    }
    resp["totalRows"] = rows.len().to_string().into();
    if let Some(n) = next {
        resp["pageToken"] = n.into();
    }
    resp["cacheHit"] = false.into();
    resp["totalBytesProcessed"] = job.total_bytes_processed.as_deref().unwrap_or("0").into();
    Ok(resp)
}

async fn query(
    AxState(s): AxState<State>,
    Path(p): Path<String>,
    body: Bytes,
) -> Result<Json<Value>, BqError> {
    let body = body_obj(&body)?;
    let o = query_options(&body)?;
    let dry_run = body.get("dryRun").and_then(Value::as_bool) == Some(true);
    let location = string(body.get("location"), "location")?;
    let format = body.get("formatOptions").cloned().unwrap_or(Value::Null);
    let q = DataParams {
        max_results: body
            .get("maxResults")
            .and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse().ok())),
        use_int64: format.get("useInt64Timestamp").and_then(Value::as_bool),
        ts_format: format
            .get("timestampOutputFormat")
            .and_then(Value::as_str)
            .map(str::to_string),
        ..DataParams::default()
    };
    let job = run_query(s.clone(), p.clone(), o, None, location, dry_run).await?;
    if dry_run {
        return Ok(Json(dry_run_response(&job)));
    }
    blocking(move || {
        Ok(Json(query_response(
            &*s.project(&p)?,
            &job,
            "bigquery#queryResponse",
            &q,
        )?))
    })
    .await
}

#[derive(Deserialize)]
struct LocationParam {
    location: Option<String>,
}

async fn query_results(
    AxState(s): AxState<State>,
    Path((p, id)): Path<(String, String)>,
    Query(loc): Query<LocationParam>,
    Query(q): Query<DataParams>,
) -> Result<Json<Value>, BqError> {
    blocking(move || {
        let db = s.project(&p)?;
        let job = job_or_404(&db, &p, &id, loc.location.as_deref())?;
        Ok(Json(query_response(
            &db,
            &job,
            "bigquery#getQueryResultsResponse",
            &q,
        )?))
    })
    .await
}

async fn insert_job(
    AxState(s): AxState<State>,
    Path(p): Path<String>,
    body: Bytes,
) -> Result<Response, BqError> {
    let body = body_obj(&body)?;
    let config = body
        .get("configuration")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if config.contains_key("load") {
        return Ok(unported("load jobs"));
    }
    if config.contains_key("copy") {
        return Ok(unported("copy jobs"));
    }
    let Some(qc) = config
        .get("query")
        .and_then(Value::as_object)
        .filter(|q| q.get("query").is_some())
    else {
        return Err(BqError::raw(
            400,
            "INVALID_ARGUMENT".into(),
            "invalidArgument",
            "Only QUERY, LOAD, and COPY jobs are supported by the floci BigQuery emulator",
        ));
    };
    let o = query_options(qc)?;
    let dry_run = config.get("dryRun").and_then(Value::as_bool) == Some(true);
    let reference = body.get("jobReference");
    let job_id = reference
        .and_then(|r| str_field(r, "jobId"))
        .map(str::to_string);
    let location = reference
        .and_then(|r| str_field(r, "location"))
        .map(str::to_string);
    let job = insert_query(s, p, o, job_id, location, dry_run).await?;
    Ok(Json(build_job(&job)).into_response())
}

async fn get_job(
    AxState(s): AxState<State>,
    Path((p, id)): Path<(String, String)>,
    Query(loc): Query<LocationParam>,
) -> Result<Json<Value>, BqError> {
    blocking(move || {
        Ok(Json(build_job(&job_or_404(
            &*s.project(&p)?,
            &p,
            &id,
            loc.location.as_deref(),
        )?)))
    })
    .await
}

async fn cancel_job(
    AxState(s): AxState<State>,
    Path((p, id)): Path<(String, String)>,
    Query(loc): Query<LocationParam>,
) -> Result<Json<Value>, BqError> {
    blocking(move || {
        let job = job_or_404(&*s.project(&p)?, &p, &id, loc.location.as_deref())?;
        Ok(Json(
            json!({"kind": "bigquery#jobCancelResponse", "job": build_job(&job)}),
        ))
    })
    .await
}

async fn delete_job(
    AxState(s): AxState<State>,
    Path((p, id)): Path<(String, String)>,
    Query(loc): Query<LocationParam>,
) -> Result<StatusCode, BqError> {
    blocking(move || {
        let db = s.project(&p)?;
        let job = job_or_404(&db, &p, &id, loc.location.as_deref())?;
        if let (Some(_ANON), Some(t)) = (
            job.destination_dataset_id.as_deref(),
            &job.destination_table_id,
        ) {
            store::drop_table(&db, _ANON, t)?;
        }
        store::delete_job(&db, &id)?;
        info!(project = %p, job = %id, "Job deleted");
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ListJobParams {
    max_results: Option<i64>,
    page_token: Option<String>,
}

async fn list_jobs(
    AxState(s): AxState<State>,
    Path(p): Path<String>,
    Query(q): Query<ListJobParams>,
) -> Result<Json<Value>, BqError> {
    blocking(move || {
        let db = s.project(&p)?;
        let jobs: Vec<Value> = store::list_jobs(&db)?
            .iter()
            .map(|b| serde_json::from_str::<Job>(b).map(|j| build_job(&j)))
            .collect::<Result<_, _>>()
            .map_err(anyhow::Error::from)?;
        let objs = jobs
            .into_iter()
            .filter_map(|j| j.as_object().cloned())
            .collect();
        let (items, next) = super::resources::paginate(
            objs,
            &super::resources::ListParams {
                max_results: q.max_results,
                page_token: q.page_token,
            },
        );
        let mut resp = json!({"kind": "bigquery#jobList"});
        if !items.is_empty() {
            resp["jobs"] = items.into_iter().map(Value::Object).collect();
        }
        if let Some(n) = next {
            resp["nextPageToken"] = n.into();
        }
        Ok(Json(resp))
    })
    .await
}
