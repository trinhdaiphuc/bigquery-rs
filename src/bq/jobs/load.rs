use super::super::meta::{Obj, duck_type, normalize_schema, quote_ident, quote_literal};
use super::super::resources::{dataset_or_404, now_ms, stored_table};
use super::super::tabledata::fields_of;
use super::super::{BqError, State, blocking, engine};
use super::{Job, Location, Options, build_job, reserve, save, str_field, write_destination};
use crate::executor::Database;
use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State as AxState},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use engine::Column;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use tracing::{info, warn};

const _FORMATS: [&str; 3] = ["CSV", "NEWLINE_DELIMITED_JSON", "PARQUET"];

struct Session {
    project: String,
    job: Obj,
    data: Vec<u8>,
    total: Option<u64>,
}

static _SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

static _CONTENT_RANGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^bytes (?:(\*)|(\d+)-(\d+))/(\*|\d+)$").expect("static regex"));

fn sessions() -> Result<MutexGuard<'static, HashMap<String, Session>>, BqError> {
    _SESSIONS
        .lock()
        .map_err(|_| BqError::from(anyhow::anyhow!("upload session lock poisoned")))
}

#[derive(Deserialize)]
pub struct UploadParams {
    #[serde(rename = "uploadType")]
    upload_type: Option<String>,
    upload_id: Option<String>,
}

fn session_missing(id: &str) -> BqError {
    BqError::not_found(format!("Not found: upload session {id}"))
}

fn incomplete(received: u64) -> Response {
    let mut r = StatusCode::PERMANENT_REDIRECT.into_response();
    if received > 0
        && let Ok(v) = format!("bytes=0-{}", received - 1).parse()
    {
        r.headers_mut().insert(header::RANGE, v);
    }
    r
}

pub async fn upload(
    AxState(s): AxState<State>,
    Path(p): Path<String>,
    Query(q): Query<UploadParams>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, BqError> {
    let kind = q.upload_type.clone().unwrap_or_default().to_lowercase();
    match kind.as_str() {
        "multipart" => {
            let ct = headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default();
            let (meta, media) = multipart(ct, &body)?;
            let job = run(s, p, read_job(meta)?, media.to_vec()).await?;
            Ok(Json(build_job(&job)).into_response())
        }
        "resumable" => {
            let job = read_job(&body)?;
            let id = uuid::Uuid::new_v4().simple().to_string();
            let host = headers
                .get(header::HOST)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("localhost");
            let location = format!(
                "http://{host}/upload/bigquery/v2/projects/{p}/jobs?uploadType=resumable&upload_id={id}"
            );
            sessions()?.insert(
                id.clone(),
                Session {
                    project: p.clone(),
                    job,
                    data: Vec::new(),
                    total: None,
                },
            );
            info!(project = %p, upload_id = %id, "resumable load upload started");
            Ok(([(header::LOCATION, location)], StatusCode::OK).into_response())
        }
        _ => Err(BqError::invalid(format!(
            "Unsupported uploadType {}; use multipart or resumable",
            q.upload_type.as_deref().unwrap_or("null")
        ))),
    }
}

pub async fn chunk(
    AxState(s): AxState<State>,
    Query(q): Query<UploadParams>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, BqError> {
    let id = q.upload_id.unwrap_or_default();
    let range = headers
        .get(header::CONTENT_RANGE)
        .map(|v| v.to_str().unwrap_or_default().to_string());
    let session = {
        let mut all = sessions()?;
        let session = all.get_mut(&id).ok_or_else(|| session_missing(&id))?;
        match range {
            None => {
                session.data.extend_from_slice(&body);
                session.total = Some(session.data.len() as u64);
            }
            Some(r) => {
                let (start, total) = content_range(&r, body.len() as u64)?;
                let held = session.data.len() as u64;
                if let Some(t) = total {
                    if session.total.is_some_and(|st| st != t) {
                        return Err(BqError::invalid(format!(
                            "Content-Range total {t} does not match the declared total {}",
                            session.total.unwrap_or_default()
                        )));
                    }
                    if start.is_none() && t < held {
                        return Err(BqError::invalid(format!(
                            "Content-Range total {t} is smaller than the {held} bytes already received"
                        )));
                    }
                }
                if start.is_some_and(|st| st > held) {
                    return Ok(incomplete(held));
                }
                if total.is_some() {
                    session.total = total;
                }
                if let Some(st) = start {
                    session.data.truncate(st as usize);
                    session.data.extend_from_slice(&body);
                }
            }
        }
        let received = session.data.len() as u64;
        match session.total {
            Some(t) if received > t => {
                return Err(BqError::invalid(format!(
                    "Received {received} bytes, more than the declared total {t}"
                )));
            }
            Some(t) if received == t => all.remove(&id).ok_or_else(|| session_missing(&id))?,
            _ => return Ok(incomplete(received)),
        }
    };
    let job = run(s, session.project, session.job, session.data).await?;
    Ok(Json(build_job(&job)).into_response())
}

pub async fn cancel(Query(q): Query<UploadParams>) -> Result<StatusCode, BqError> {
    let id = q.upload_id.unwrap_or_default();
    sessions()?
        .remove(&id)
        .ok_or_else(|| session_missing(&id))?;
    info!(upload_id = %id, "load upload cancelled");
    Ok(StatusCode::NO_CONTENT)
}

fn content_range(h: &str, len: u64) -> Result<(Option<u64>, Option<u64>), BqError> {
    let malformed = || BqError::invalid(format!("Malformed Content-Range: {h}"));
    let c = _CONTENT_RANGE.captures(h.trim()).ok_or_else(malformed)?;
    let num = |i: usize| -> Result<Option<u64>, BqError> {
        match c.get(i).map(|m| m.as_str()) {
            None | Some("*") => Ok(None),
            Some(n) => n.parse().map(Some).map_err(|_| malformed()),
        }
    };
    let total = num(4)?;
    let (Some(start), Some(end)) = (num(2)?, num(3)?) else {
        if len > 0 {
            return Err(BqError::invalid(format!(
                "A Content-Range of bytes */{} cannot carry data",
                &c[4]
            )));
        }
        return Ok((None, total));
    };
    if end < start || end - start + 1 != len {
        return Err(BqError::invalid(format!(
            "Content-Range {h} does not match the {len} bytes in the request"
        )));
    }
    if total.is_some_and(|t| end >= t) {
        return Err(BqError::invalid(format!(
            "Content-Range {h} ends past the declared total"
        )));
    }
    Ok((Some(start), total))
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|i| i + from)
}

fn part_content(part: &[u8]) -> &[u8] {
    let start = find(part, b"\r\n\r\n", 0).map_or(0, |i| i + 4);
    &part[start..]
}

fn multipart<'a>(ct: &str, body: &'a [u8]) -> Result<(&'a [u8], &'a [u8]), BqError> {
    let boundary = ct
        .split(';')
        .map(str::trim)
        .find_map(|p| {
            p.get(..9)
                .filter(|k| k.eq_ignore_ascii_case("boundary="))
                .and_then(|_| p.get(9..))
        })
        .map(|b| b.trim_matches('"'))
        .ok_or_else(|| BqError::invalid("multipart upload without a boundary"))?;
    let delim = format!("--{boundary}").into_bytes();
    let mut parts = Vec::new();
    let mut at = find(body, &delim, 0);
    while let Some(pos) = at {
        let start = pos + delim.len();
        if body.get(start..start + 2) == Some(b"--") {
            break;
        }
        let mut line = b"\r\n".to_vec();
        line.extend_from_slice(&delim);
        let Some(next) = find(body, &line, start) else {
            break;
        };
        parts.push(part_content(&body[start..next]));
        at = Some(next + 2);
    }
    match parts.as_slice() {
        [meta, media, ..] => Ok((meta, media)),
        _ => Err(BqError::invalid(
            "A multipart upload needs the job resource and the data",
        )),
    }
}

fn read_job(json: &[u8]) -> Result<Obj, BqError> {
    if json.is_empty() {
        return Err(BqError::invalid("Missing job resource in upload request"));
    }
    serde_json::from_slice(json).map_err(|e| BqError::invalid(format!("Invalid job resource: {e}")))
}

async fn run(s: State, p: String, job: Obj, data: Vec<u8>) -> Result<Job, BqError> {
    let Some(config) = job
        .get("configuration")
        .and_then(|c| c.get("load"))
        .and_then(Value::as_object)
        .cloned()
    else {
        return Err(BqError::invalid(
            "Media uploads are only supported for load jobs",
        ));
    };
    let reference = job.get("jobReference");
    let job_id = reference
        .and_then(|r| str_field(r, "jobId"))
        .map(str::to_string);
    let location = reference
        .and_then(|r| str_field(r, "location"))
        .map(str::to_string);
    blocking(move || {
        let db = s.project(&p)?;
        load(&db, &p, location, job_id, config, &data)
    })
    .await
}

fn load(
    db: &Database,
    p: &str,
    location: Option<String>,
    job_id: Option<String>,
    mut config: Obj,
    data: &[u8],
) -> Result<Job, BqError> {
    let mut dest = config
        .get("destinationTable")
        .and_then(Value::as_object)
        .cloned()
        .ok_or_else(|| BqError::invalid("Required parameter is missing: destinationTable"))?;
    dest.entry("projectId").or_insert_with(|| p.into());
    config.insert("destinationTable".into(), Value::Object(dest.clone()));
    if let Some(Value::String(s)) = config.get("skipLeadingRows") {
        let n: i64 = s.parse().map_err(|_| {
            BqError::invalid(format!(
                "Invalid value at 'job.configuration.load.skip_leading_rows.value' (TYPE_INT32), \"{s}\""
            ))
        })?;
        config.insert("skipLeadingRows".into(), n.into());
    }
    let id = reserve(db, p, job_id.as_deref())?;
    let mut loc = Location(location.filter(|l| !l.trim().is_empty()));
    let mut job = Job {
        project_id: p.to_string(),
        job_id: Some(id.clone()),
        job_type: "LOAD".into(),
        state: "DONE".into(),
        creation_time: Some(now_ms().to_string()),
        ..Job::default()
    };
    match run_load(db, p, &config, &dest, data, &mut loc, &id) {
        Ok(stats) => {
            info!(project = %p, job = %id, stats = %stats, "load job done");
            job.load_statistics = Some(stats);
        }
        Err(e) => {
            warn!(project = %p, job = %id, reason = %e.reason, message = %e.message, "load job failed");
            job.error_reason = Some(match e.reason.as_str() {
                "invalidQuery" | "" => "invalid".into(),
                r => r.to_string(),
            });
            job.error_message = Some(e.message);
        }
    }
    job.load_configuration = Some(Value::Object(config));
    job.location = loc.resolved();
    save(db, &job)?;
    Ok(job)
}

fn run_load(
    db: &Database,
    p: &str,
    config: &Obj,
    dest: &Obj,
    data: &[u8],
    loc: &mut Location,
    id: &str,
) -> Result<Value, BqError> {
    let format = config
        .get("sourceFormat")
        .and_then(Value::as_str)
        .unwrap_or("CSV")
        .to_uppercase();
    if !_FORMATS.contains(&format.as_str()) {
        return Err(BqError::invalid(format!(
            "Source format {format} is not supported by the floci BigQuery emulator; use CSV, NEWLINE_DELIMITED_JSON or PARQUET"
        )));
    }
    let dp = dest.get("projectId").and_then(Value::as_str);
    if dp.is_some_and(|dp| dp != p) {
        return Err(BqError::invalid(
            "Cross-project load destinations are not supported by the floci BigQuery emulator",
        ));
    }
    let d = dest
        .get("datasetId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let t = dest
        .get("tableId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    dataset_or_404(db, p, d)?;
    loc.admit(db, p, d)?;

    let autodetect = config.get("autodetect").and_then(Value::as_bool) == Some(true);
    let explicit = match config.get("schema").filter(|s| s.is_object()) {
        Some(s) => Some(
            normalize_schema(s)?
                .get("fields")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        ),
        None => None,
    };
    let fields = match explicit {
        Some(f) => Some(f),
        None if autodetect || format == "PARQUET" => None,
        None => match stored_table(db, d, t)?.map(|t| fields_of(&t)) {
            Some(f) if !f.is_empty() => Some(f),
            _ => return Err(BqError::invalid("No schema specified on job or table.")),
        },
    };

    let file = std::env::temp_dir().join(format!("floci_load_{id}"));
    std::fs::write(&file, data).map_err(anyhow::Error::from)?;
    let path = quote_literal(&file.to_string_lossy());
    let result = read_and_write(db, p, config, &format, &path, fields, d, t, id);
    if let Err(e) = std::fs::remove_file(&file) {
        warn!(project = %p, job = %id, error = %e, "could not remove load file");
    }
    let (rows, bytes) = result?;
    Ok(json!({
        "inputFiles": "1",
        "inputFileBytes": data.len().to_string(),
        "outputRows": rows.to_string(),
        "outputBytes": bytes.to_string(),
        "badRecords": "0",
    }))
}

#[expect(
    clippy::too_many_arguments,
    reason = "one load request split into its parts"
)]
fn read_and_write(
    db: &Database,
    p: &str,
    config: &Obj,
    format: &str,
    path: &str,
    fields: Option<Vec<Value>>,
    d: &str,
    t: &str,
    id: &str,
) -> Result<(i64, i64), BqError> {
    let sql = match (format, &fields) {
        ("CSV", Some(f)) => csv_with_schema(path, config, f)?,
        ("CSV", None) => format!(
            "SELECT * FROM read_csv({path}{}{}, auto_detect = true)",
            csv_options(config),
            header_options(config)
        ),
        ("NEWLINE_DELIMITED_JSON", Some(f)) => {
            let (columns, projection) = staged(f);
            format!(
                "SELECT {projection} FROM read_json({path}, format = 'newline_delimited', columns = {{{columns}}})"
            )
        }
        ("NEWLINE_DELIMITED_JSON", None) => {
            format!("SELECT * FROM read_json({path}, format = 'newline_delimited')")
        }
        _ => format!("SELECT * FROM read_parquet({path})"),
    };
    let read_error = |e: BqError| {
        BqError::invalid(format!(
            "Error while reading data, error message: {}",
            e.message
        ))
    };
    let described = engine::describe(db, &sql).map_err(read_error)?;
    let columns: Vec<Column> = match fields {
        Some(f) if f.len() == described.len() => f
            .into_iter()
            .map(|field| Column {
                ty: engine::parse_type(&duck_type(&field)),
                field,
            })
            .collect(),
        _ => engine::columns(&described)?,
    };
    let (rows, bytes): (i64, i64) = db
        .query_row(
            &format!(
                "SELECT count(*), coalesce(sum(octet_length(encode(to_json(_q)::VARCHAR))), 0)::BIGINT FROM ({sql}) AS _q"
            ),
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| read_error(engine::sql_error(e)))?;
    let partitioning = |k: &str| config.get(k).filter(|v| v.is_object()).cloned();
    let o = Options {
        sql: String::new(),
        default_dataset: None,
        default_project: None,
        params: Vec::new(),
        mode: None,
        legacy: None,
        destination: None,
        write: Some(
            config
                .get("writeDisposition")
                .and_then(Value::as_str)
                .unwrap_or("WRITE_APPEND")
                .to_string(),
        ),
        create: config
            .get("createDisposition")
            .and_then(Value::as_str)
            .map(str::to_string),
        schema_updates: Vec::new(),
        time_partitioning: partitioning("timePartitioning"),
        range_partitioning: partitioning("rangePartitioning"),
        script_incompatible: false,
    };
    let dest = (
        Some(p.to_string()),
        Some(d.to_string()),
        Some(t.to_string()),
    );
    write_destination(db, p, &o, &dest, &sql, &columns, id)?;
    Ok((rows, bytes))
}

fn staged_as_text(field: &Value) -> bool {
    field["mode"] != "REPEATED"
        && matches!(
            field["type"].as_str().unwrap_or("STRING"),
            "TIMESTAMP"
                | "BYTES"
                | "NUMERIC"
                | "BIGNUMERIC"
                | "JSON"
                | "DATE"
                | "TIME"
                | "DATETIME"
        )
}

fn convert_text(field: &Value, col: &str) -> String {
    match field["type"].as_str().unwrap_or_default() {
        "TIMESTAMP" => format!(
            "CASE WHEN {col} IS NULL THEN NULL WHEN regexp_full_match({col}, '-?[0-9]+(\\.[0-9]*)?([eE][-+]?[0-9]+)?') THEN make_timestamptz(CAST(round(CAST({col} AS DOUBLE) * 1000000) AS BIGINT)) ELSE CAST({col} AS TIMESTAMPTZ) END"
        ),
        "BYTES" => format!("from_base64({col})"),
        _ => format!("CAST({col} AS {})", duck_type(field)),
    }
}

fn staged(fields: &[Value]) -> (String, String) {
    let mut columns = Vec::new();
    let mut projection = Vec::new();
    for f in fields {
        let name = f["name"].as_str().unwrap_or_default();
        let col = quote_ident(name);
        let text = staged_as_text(f);
        let ty = if text { "VARCHAR".into() } else { duck_type(f) };
        columns.push(format!("{}: {}", quote_literal(name), quote_literal(&ty)));
        projection.push(if text {
            format!("{} AS {col}", convert_text(f, &col))
        } else {
            col
        });
    }
    (columns.join(", "), projection.join(", "))
}

fn csv_with_schema(path: &str, config: &Obj, fields: &[Value]) -> Result<String, BqError> {
    if let Some(f) = fields
        .iter()
        .find(|f| f["type"] == "RECORD" || f["mode"] == "REPEATED")
    {
        return Err(BqError::invalid(format!(
            "CSV load jobs cannot load nested or repeated field {}",
            f["name"].as_str().unwrap_or_default()
        )));
    }
    let (columns, projection) = staged(fields);
    let nulls = match config.get("nullMarker").and_then(Value::as_str) {
        Some(m) => format!(", nullstr = {}", quote_literal(m)),
        None => {
            let keep: Vec<String> = fields
                .iter()
                .filter(|f| f["type"] == "STRING")
                .filter_map(|f| f["name"].as_str().map(quote_literal))
                .collect();
            if keep.is_empty() {
                String::new()
            } else {
                format!(", force_not_null = [{}]", keep.join(", "))
            }
        }
    };
    let skip = config
        .get("skipLeadingRows")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    Ok(format!(
        "SELECT {projection} FROM read_csv({path}{}, header = false, skip = {skip}, columns = {{{columns}}}{nulls})",
        csv_options(config)
    ))
}

fn csv_options(config: &Obj) -> String {
    let mut o = String::new();
    if let Some(d) = config
        .get("fieldDelimiter")
        .and_then(Value::as_str)
        .filter(|d| !d.is_empty())
    {
        let d = if d == "\\t" || d.eq_ignore_ascii_case("tab") {
            "\t"
        } else {
            d
        };
        o += &format!(", delim = {}", quote_literal(d));
    }
    if let Some(q) = config.get("quote").and_then(Value::as_str) {
        let q = quote_literal(q.get(..1).unwrap_or(""));
        o += &format!(", quote = {q}, escape = {q}");
    }
    if config.get("allowJaggedRows").and_then(Value::as_bool) == Some(true) {
        o += ", null_padding = true";
    }
    if config
        .get("maxBadRecords")
        .and_then(Value::as_i64)
        .is_some_and(|n| n > 0)
    {
        o += ", ignore_errors = true";
    }
    if config
        .get("encoding")
        .and_then(Value::as_str)
        .is_some_and(|e| e.eq_ignore_ascii_case("ISO-8859-1"))
    {
        o += ", encoding = 'latin-1'";
    }
    o
}

fn header_options(config: &Obj) -> String {
    match config.get("skipLeadingRows").and_then(Value::as_i64) {
        None => String::new(),
        Some(0) => ", header = false".into(),
        Some(n) => format!(", skip = {}", n - 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multipart_and_ranges() {
        let body = b"--b\r\nContent-Type: application/json\r\n\r\n{\"a\":1}\r\n--b\r\nContent-Type: text/csv\r\n\r\nx,y\n1,2\n\r\n--b--";
        let (meta, media) =
            multipart("multipart/related; boundary=\"b\"", body).unwrap_or_default();
        assert_eq!(meta, b"{\"a\":1}");
        assert_eq!(media, b"x,y\n1,2\n");
        let inner = b"--b\r\n\r\n{}\r\n--b\r\n\r\nx--by\n\r\n--b--";
        let (_, media) = multipart("multipart/related; boundary=b", inner).unwrap_or_default();
        assert_eq!(media, b"x--by\n");
        assert!(content_range("bytes 0-3/4", 4).is_ok_and(|r| r == (Some(0), Some(4))));
        assert!(content_range("bytes */4", 0).is_ok_and(|r| r == (None, Some(4))));
        assert!(content_range("bytes 0-3/*", 3).is_err());
    }
}
