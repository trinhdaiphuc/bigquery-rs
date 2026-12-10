use super::meta::{self, Obj, quote_ident};
use super::{BqError, State, blocking, store};
use crate::executor::Database;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, Query, State as AxState},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::info;

const DATASET_TYPED: &[&str] = &[
    "kind",
    "id",
    "etag",
    "selfLink",
    "datasetReference",
    "friendlyName",
    "description",
    "location",
    "labels",
    "creationTime",
    "lastModifiedTime",
    "access",
    "type",
];
const TABLE_TYPED: &[&str] = &[
    "kind",
    "id",
    "etag",
    "selfLink",
    "tableReference",
    "friendlyName",
    "description",
    "type",
    "schema",
    "labels",
    "numRows",
    "numBytes",
    "creationTime",
    "lastModifiedTime",
    "location",
    "numLongTermBytes",
];

pub fn routes() -> Router<State> {
    let base = "/bigquery/v2/projects/{p}";
    Router::new()
        .route(
            &format!("{base}/datasets"),
            get(list_datasets).post(create_dataset),
        )
        .route(
            &format!("{base}/datasets/{{d}}"),
            get(get_dataset)
                .patch(patch_dataset)
                .put(update_dataset)
                .post(override_dataset)
                .delete(delete_dataset),
        )
        .route(
            &format!("{base}/datasets/{{d}}/tables"),
            get(list_tables).post(create_table),
        )
        .route(
            &format!("{base}/datasets/{{d}}/tables/{{t}}"),
            get(get_table)
                .patch(patch_table)
                .put(update_table)
                .post(override_table)
                .delete(delete_table),
        )
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ListParams {
    pub(super) max_results: Option<i64>,
    pub(super) page_token: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ModeParams {
    update_mode: Option<String>,
    #[serde(default, deserialize_with = "super::meta::query_flag")]
    delete_contents: bool,
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub fn etag() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

fn self_link(p: &str, d: &str, t: Option<&str>) -> String {
    let base = std::env::var("FLOCI_BASE_URL").unwrap_or_else(|_| "http://localhost:4588".into());
    let table = t.map(|t| format!("/tables/{t}")).unwrap_or_default();
    format!("{base}/bigquery/v2/projects/{p}/datasets/{d}{table}")
}

pub fn body_obj(bytes: &[u8]) -> Result<Obj, BqError> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Obj::new());
    }
    match serde_json::from_slice(bytes) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(Value::Null) => Ok(Obj::new()),
        Ok(_) => Err(BqError::invalid("request body must be a JSON object")),
        Err(e) => Err(BqError::invalid(format!("malformed JSON body: {e}"))),
    }
}

fn split(resource: &Obj, typed: &[&str]) -> Obj {
    resource
        .iter()
        .filter(|(k, _)| !typed.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn set_or_remove(target: &mut Obj, key: &str, value: Option<&Value>) {
    match value.filter(|v| !v.is_null()) {
        Some(v) => target.insert(key.into(), v.clone()),
        None => target.remove(key),
    };
}

fn set_present(target: &mut Obj, key: &str, value: Option<&Value>) {
    if let Some(v) = value.filter(|v| !v.is_null()) {
        target.insert(key.into(), v.clone());
    }
}

fn replace_extra(resource: &mut Obj, typed: &[&str], extra: Obj) {
    resource.retain(|k, _| typed.contains(&k.as_str()));
    resource.extend(extra);
}

pub(super) fn paginate(all: Vec<Obj>, params: &ListParams) -> (Vec<Obj>, Option<String>) {
    let size = params.max_results.unwrap_or(0);
    if size <= 0 {
        return (all, None);
    }
    let b64 = base64::engine::general_purpose::STANDARD;
    let offset = params
        .page_token
        .as_deref()
        .and_then(|t| b64.decode(t).ok())
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|s| s.split(':').next()?.parse::<usize>().ok())
        .unwrap_or(0);
    if offset >= all.len() {
        return (Vec::new(), None);
    }
    let end = (offset + size as usize).min(all.len());
    let next = (end < all.len()).then(|| b64.encode(end.to_string()));
    (all[offset..end].to_vec(), next)
}

fn update_mode(raw: Option<&str>) -> Result<(bool, bool), BqError> {
    match raw.map(|s| s.trim().to_uppercase()).as_deref() {
        None | Some("") | Some("UPDATE_FULL") | Some("UPDATE_MODE_UNSPECIFIED") => Ok((true, true)),
        Some("UPDATE_METADATA") => Ok((true, false)),
        Some("UPDATE_ACL") => Ok((false, true)),
        Some(_) => Err(BqError::invalid(format!(
            "Invalid value for updateMode: {}",
            raw.unwrap_or_default()
        ))),
    }
}

pub(super) fn dataset_or_404(db: &Database, p: &str, d: &str) -> Result<Obj, BqError> {
    store::get_dataset(db, d)?
        .ok_or_else(|| BqError::not_found(format!("Not found: Dataset {p}:{d}")))
}

fn fill_dataset_outputs(ds: &mut Obj) {
    let ty = if ds.contains_key("externalDatasetReference") {
        "EXTERNAL"
    } else if ds.contains_key("linkedDatasetSource") {
        "LINKED"
    } else {
        "DEFAULT"
    };
    ds.insert("type".into(), ty.into());
    if ds
        .get("location")
        .and_then(Value::as_str)
        .is_none_or(|l| l.trim().is_empty())
    {
        ds.insert("location".into(), "US".into());
    }
    ds.entry("maxTimeTravelHours")
        .or_insert_with(|| "168".into());
}

async fn create_dataset(
    AxState(s): AxState<State>,
    Path(p): Path<String>,
    body: Bytes,
) -> Result<Json<Obj>, BqError> {
    blocking(move || {
        Ok(Json(insert_dataset(
            &*s.project(&p)?,
            &p,
            &body_obj(&body)?,
        )?))
    })
    .await
}

pub(super) fn insert_dataset(db: &Database, p: &str, body: &Obj) -> Result<Obj, BqError> {
    let d = body
        .get("datasetReference")
        .and_then(|r| r.get("datasetId"))
        .and_then(Value::as_str)
        .filter(|d| !d.trim().is_empty())
        .ok_or_else(|| BqError::invalid("datasetReference.datasetId is required"))?
        .to_string();
    if store::get_dataset(db, &d)?.is_some() {
        return Err(BqError::duplicate(format!(
            "Already Exists: Dataset {p}:{d}"
        )));
    }
    let extra = meta::writable(body, meta::DATASET_FIELDS)?;
    meta::validate_dataset(&extra)?;
    let now = now_ms().to_string();
    let mut ds = Obj::new();
    ds.insert("kind".into(), "bigquery#dataset".into());
    ds.insert("id".into(), format!("{p}:{d}").into());
    ds.insert("etag".into(), etag().into());
    ds.insert("selfLink".into(), self_link(p, &d, None).into());
    ds.insert(
        "datasetReference".into(),
        json!({"projectId": p, "datasetId": d}),
    );
    for k in ["friendlyName", "description", "location", "labels"] {
        set_present(&mut ds, k, body.get(k));
    }
    ds.insert("creationTime".into(), now.clone().into());
    ds.insert("lastModifiedTime".into(), now.into());
    set_present(&mut ds, "access", body.get("access"));
    ds.extend(extra);
    fill_dataset_outputs(&mut ds);
    store::create_schema(db, &d)?;
    store::put_dataset(db, &d, &ds)?;
    info!(project = %p, dataset = %d, "Dataset created");
    Ok(ds)
}

async fn get_dataset(
    AxState(s): AxState<State>,
    Path((p, d)): Path<(String, String)>,
) -> Result<Json<Obj>, BqError> {
    blocking(move || Ok(Json(dataset_or_404(&*s.project(&p)?, &p, &d)?))).await
}

async fn list_datasets(
    AxState(s): AxState<State>,
    Path(p): Path<String>,
    Query(q): Query<ListParams>,
) -> Result<Json<Obj>, BqError> {
    blocking(move || {
        let all = store::list_datasets(&*s.project(&p)?)?;
        let (page, next) = paginate(all, &q);
        let mut resp = Obj::new();
        resp.insert("kind".into(), "bigquery#datasetList".into());
        if !page.is_empty() {
            resp.insert(
                "datasets".into(),
                page.into_iter().map(Value::Object).collect(),
            );
        }
        if let Some(n) = next {
            resp.insert("nextPageToken".into(), n.into());
        }
        Ok(Json(resp))
    })
    .await
}

fn write_dataset(
    s: &State,
    p: &str,
    d: &str,
    body: &Obj,
    mode: Option<&str>,
    full: bool,
) -> Result<Obj, BqError> {
    let (metadata, acl) = update_mode(mode)?;
    let db = s.project(p)?;
    let mut ds = dataset_or_404(&db, p, d)?;
    if metadata {
        let mut candidate = split(&ds, DATASET_TYPED);
        if full {
            meta::replace(&mut candidate, body, meta::DATASET_FIELDS)?;
        } else {
            meta::patch(&mut candidate, body, meta::DATASET_FIELDS)?;
            // "To clear an existing default expiration with a PATCH request, set to 0."
            if candidate
                .get("defaultTableExpirationMs")
                .is_some_and(|v| v == "0" || v == 0)
            {
                candidate.remove("defaultTableExpirationMs");
            }
        }
        meta::validate_dataset(&candidate)?;
        for k in ["friendlyName", "description", "labels"] {
            if full {
                set_or_remove(&mut ds, k, body.get(k))
            } else {
                set_present(&mut ds, k, body.get(k))
            }
        }
        replace_extra(&mut ds, DATASET_TYPED, candidate);
        fill_dataset_outputs(&mut ds);
    }
    if acl {
        if full {
            set_or_remove(&mut ds, "access", body.get("access"))
        } else {
            set_present(&mut ds, "access", body.get("access"))
        }
    }
    ds.insert("lastModifiedTime".into(), now_ms().to_string().into());
    ds.insert("etag".into(), etag().into());
    store::put_dataset(&db, d, &ds)?;
    info!(project = %p, dataset = %d, full, "Dataset updated");
    Ok(ds)
}

async fn patch_dataset(
    AxState(s): AxState<State>,
    Path((p, d)): Path<(String, String)>,
    Query(q): Query<ModeParams>,
    body: Bytes,
) -> Result<Json<Obj>, BqError> {
    blocking(move || {
        Ok(Json(write_dataset(
            &s,
            &p,
            &d,
            &body_obj(&body)?,
            q.update_mode.as_deref(),
            false,
        )?))
    })
    .await
}

async fn update_dataset(
    AxState(s): AxState<State>,
    Path((p, d)): Path<(String, String)>,
    Query(q): Query<ModeParams>,
    body: Bytes,
) -> Result<Json<Obj>, BqError> {
    blocking(move || {
        Ok(Json(write_dataset(
            &s,
            &p,
            &d,
            &body_obj(&body)?,
            q.update_mode.as_deref(),
            true,
        )?))
    })
    .await
}

fn method_override(headers: &HeaderMap) -> Result<(), BqError> {
    let m = headers
        .get("x-http-method-override")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("null");
    if m.eq_ignore_ascii_case("PATCH") {
        Ok(())
    } else {
        Err(BqError::invalid(format!(
            "unsupported method override: {m}"
        )))
    }
}

async fn override_dataset(
    s: AxState<State>,
    path: Path<(String, String)>,
    q: Query<ModeParams>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Obj>, BqError> {
    method_override(&headers)?;
    patch_dataset(s, path, q, body).await
}

async fn delete_dataset(
    AxState(s): AxState<State>,
    Path((p, d)): Path<(String, String)>,
    Query(q): Query<ModeParams>,
) -> Result<StatusCode, BqError> {
    blocking(move || {
        remove_dataset(&*s.project(&p)?, &p, &d, q.delete_contents)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

pub(super) fn remove_dataset(
    db: &Database,
    p: &str,
    d: &str,
    contents: bool,
) -> Result<(), BqError> {
    dataset_or_404(db, p, d)?;
    if !live_tables(db, d)?.is_empty() && !contents {
        return Err(BqError::invalid(format!("Dataset {p}:{d} is still in use"))
            .with_reason("resourceInUse"));
    }
    store::delete_dataset(db, d)?;
    info!(project = %p, dataset = %d, delete_contents = contents, "Dataset deleted");
    Ok(())
}

fn unexpired(db: &Database, d: &str, t: &str, table: Obj) -> anyhow::Result<Option<Obj>> {
    if meta::expired(&table, now_ms()) {
        store::drop_table(db, d, t)?;
        info!(dataset = %d, table = %t, "Table expired");
        return Ok(None);
    }
    Ok(Some(table))
}

pub fn stored_table(db: &Database, d: &str, t: &str) -> anyhow::Result<Option<Obj>> {
    match store::get_table(db, d, t)? {
        Some(table) => unexpired(db, d, t, table),
        None => Ok(None),
    }
}

pub fn table_or_404(db: &Database, p: &str, d: &str, t: &str) -> Result<Obj, BqError> {
    stored_table(db, d, t)?
        .ok_or_else(|| BqError::not_found(format!("Not found: Table {p}:{d}.{t}")))
}

pub(super) fn live_tables(db: &Database, d: &str) -> anyhow::Result<Vec<Obj>> {
    let mut out = Vec::new();
    for table in store::list_tables(db, d)? {
        let t = table["tableReference"]["tableId"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        out.extend(unexpired(db, d, &t, table)?);
    }
    Ok(out)
}

fn schema_fields(schema: Option<&Value>) -> Vec<Value> {
    schema
        .and_then(|s| s.get("fields"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

pub(super) fn sync_data_table(db: &Database, d: &str, t: &str, table: &Obj) -> anyhow::Result<()> {
    let fields = schema_fields(table.get("schema"));
    if table.get("type").and_then(Value::as_str) != Some("TABLE") || fields.is_empty() {
        return Ok(());
    }
    let target = format!("{}.{}", quote_ident(d), quote_ident(t));
    let existing = store::data_columns(db, d, t)?;
    let column = |f: &Value| {
        format!(
            "{} {}",
            quote_ident(f["name"].as_str().unwrap_or_default()),
            meta::duck_type(f)
        )
    };
    if existing.is_empty() {
        let cols = fields.iter().map(column).collect::<Vec<_>>().join(", ");
        db.execute_batch(&format!("CREATE TABLE {target} ({cols});"))?;
        return Ok(());
    }
    for f in &fields {
        let name = f["name"].as_str().unwrap_or_default();
        if !existing.iter().any(|c| c.eq_ignore_ascii_case(name)) {
            db.execute_batch(&format!("ALTER TABLE {target} ADD COLUMN {};", column(f)))?;
        }
    }
    Ok(())
}

async fn create_table(
    AxState(s): AxState<State>,
    Path((p, d)): Path<(String, String)>,
    body: Bytes,
) -> Result<Json<Obj>, BqError> {
    blocking(move || {
        Ok(Json(insert_table(
            &*s.project(&p)?,
            &p,
            &d,
            &body_obj(&body)?,
        )?))
    })
    .await
}

pub(super) fn insert_table(db: &Database, p: &str, d: &str, body: &Obj) -> Result<Obj, BqError> {
    let ds = dataset_or_404(db, p, d)?;
    let t = body
        .get("tableReference")
        .and_then(|r| r.get("tableId"))
        .and_then(Value::as_str)
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| BqError::invalid("tableReference.tableId is required"))?
        .to_string();
    if store::get_table(db, d, &t)?.is_some() {
        return Err(BqError::duplicate(format!(
            "Already Exists: Table {p}:{d}.{t}"
        )));
    }
    let now = now_ms();
    let schema = body
        .get("schema")
        .filter(|v| !v.is_null())
        .map(meta::normalize_schema)
        .transpose()?;
    let mut extra = meta::writable(body, meta::TABLE_FIELDS)?;
    meta::validate_table(&extra, &schema_fields(schema.as_ref()))?;
    meta::apply_dataset_defaults(&mut extra, &split(&ds, DATASET_TYPED), now)?;
    let ty = if extra.get("view").is_some() {
        "VIEW"
    } else if extra.get("materializedView").is_some() {
        "MATERIALIZED_VIEW"
    } else if let Some(ty) = body.get("type").and_then(Value::as_str) {
        ty
    } else if extra.contains_key("externalDataConfiguration") {
        "EXTERNAL"
    } else {
        "TABLE"
    };
    let mut table = Obj::new();
    table.insert("kind".into(), "bigquery#table".into());
    table.insert("id".into(), format!("{p}:{d}.{t}").into());
    table.insert("etag".into(), etag().into());
    table.insert("selfLink".into(), self_link(p, d, Some(&t)).into());
    table.insert(
        "tableReference".into(),
        json!({"projectId": p, "datasetId": d, "tableId": t}),
    );
    for k in ["friendlyName", "description"] {
        set_present(&mut table, k, body.get(k));
    }
    table.insert("type".into(), ty.into());
    set_present(&mut table, "schema", schema.as_ref());
    set_present(&mut table, "labels", body.get("labels"));
    table.insert("numRows".into(), "0".into());
    set_present(&mut table, "numBytes", body.get("numBytes"));
    table.insert("creationTime".into(), now.to_string().into());
    table.insert("lastModifiedTime".into(), now.to_string().into());
    set_present(&mut table, "location", ds.get("location"));
    table.insert("numLongTermBytes".into(), "0".into());
    table.extend(extra);
    sync_data_table(db, d, &t, &table)?;
    store::put_table(db, d, &t, &table)?;
    info!(project = %p, dataset = %d, table = %t, kind = ty, "Table created");
    Ok(table)
}

async fn get_table(
    AxState(s): AxState<State>,
    Path((p, d, t)): Path<(String, String, String)>,
) -> Result<Json<Obj>, BqError> {
    blocking(move || Ok(Json(table_or_404(&*s.project(&p)?, &p, &d, &t)?))).await
}

async fn list_tables(
    AxState(s): AxState<State>,
    Path((p, d)): Path<(String, String)>,
    Query(q): Query<ListParams>,
) -> Result<Json<Obj>, BqError> {
    blocking(move || {
        let all = live_tables(&*s.project(&p)?, &d)?;
        let total = all.len();
        let (page, next) = paginate(all, &q);
        let mut resp = Obj::new();
        resp.insert("kind".into(), "bigquery#tableList".into());
        if !page.is_empty() {
            resp.insert(
                "tables".into(),
                page.into_iter().map(Value::Object).collect(),
            );
        }
        resp.insert("totalItems".into(), total.into());
        if let Some(n) = next {
            resp.insert("nextPageToken".into(), n.into());
        }
        Ok(Json(resp))
    })
    .await
}

fn write_table(
    s: &State,
    p: &str,
    d: &str,
    t: &str,
    body: &Obj,
    full: bool,
) -> Result<Obj, BqError> {
    let db = s.project(p)?;
    let mut table = table_or_404(&db, p, d, t)?;
    let new_schema = body
        .get("schema")
        .filter(|v| !v.is_null())
        .map(meta::normalize_schema)
        .transpose()?;
    let schema = if full {
        new_schema.clone()
    } else {
        new_schema.clone().or_else(|| table.get("schema").cloned())
    };
    let existing_extra = split(&table, TABLE_TYPED);
    let mut candidate = existing_extra.clone();
    if full {
        meta::replace(&mut candidate, body, meta::TABLE_FIELDS)?;
    } else {
        meta::patch(&mut candidate, body, meta::TABLE_FIELDS)?;
    }
    if !meta::same_partitioning(&existing_extra, &candidate) {
        return Err(BqError::invalid(
            "The table partitioning specification cannot be changed",
        ));
    }
    meta::validate_table(&candidate, &schema_fields(schema.as_ref()))?;
    for k in ["friendlyName", "description", "labels"] {
        if full {
            set_or_remove(&mut table, k, body.get(k))
        } else {
            set_present(&mut table, k, body.get(k))
        }
    }
    if full {
        set_or_remove(&mut table, "schema", schema.as_ref());
    } else {
        set_present(&mut table, "schema", new_schema.as_ref());
    }
    replace_extra(&mut table, TABLE_TYPED, candidate);
    table.insert("lastModifiedTime".into(), now_ms().to_string().into());
    table.insert("etag".into(), etag().into());
    sync_data_table(&db, d, t, &table)?;
    store::put_table(&db, d, t, &table)?;
    info!(project = %p, dataset = %d, table = %t, full, "Table updated");
    Ok(table)
}

async fn patch_table(
    AxState(s): AxState<State>,
    Path((p, d, t)): Path<(String, String, String)>,
    body: Bytes,
) -> Result<Json<Obj>, BqError> {
    blocking(move || Ok(Json(write_table(&s, &p, &d, &t, &body_obj(&body)?, false)?))).await
}

async fn update_table(
    AxState(s): AxState<State>,
    Path((p, d, t)): Path<(String, String, String)>,
    body: Bytes,
) -> Result<Json<Obj>, BqError> {
    blocking(move || Ok(Json(write_table(&s, &p, &d, &t, &body_obj(&body)?, true)?))).await
}

async fn override_table(
    s: AxState<State>,
    path: Path<(String, String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Obj>, BqError> {
    method_override(&headers)?;
    patch_table(s, path, body).await
}

async fn delete_table(
    AxState(s): AxState<State>,
    Path((p, d, t)): Path<(String, String, String)>,
) -> Result<Response, BqError> {
    if t.contains('$') {
        return Ok(super::unported("tables.delete with a partition decorator"));
    }
    blocking(move || {
        let db = s.project(&p)?;
        table_or_404(&db, &p, &d, &t)?;
        store::drop_table(&db, &d, &t)?;
        info!(project = %p, dataset = %d, table = %t, "Table deleted");
        Ok(StatusCode::NO_CONTENT.into_response())
    })
    .await
}
