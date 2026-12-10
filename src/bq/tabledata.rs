use super::meta::{self, Obj, quote_ident};
use super::resources::{body_obj, now_ms, table_or_404};
use super::{BqError, State, blocking, store};
use crate::executor::{Database, arrow_value_to_typed_json};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, Query, State as AxState},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::info;

const MIN_MICROS: i64 = -62_135_596_800_000_000;
const MAX_MICROS: i64 = 253_402_300_799_999_999;

pub fn routes() -> Router<State> {
    let base = "/bigquery/v2/projects/{p}/datasets/{d}/tables/{t}";
    Router::new()
        .route(&format!("{base}/insertAll"), post(insert_all))
        .route(&format!("{base}/data"), get(list_data))
}

pub(super) fn fields_of(table: &Obj) -> Vec<Value> {
    table
        .get("schema")
        .and_then(|s| s.get("fields"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn field_name(f: &Value) -> &str {
    f["name"].as_str().unwrap_or_default()
}

async fn insert_all(
    AxState(s): AxState<State>,
    Path((p, d, t)): Path<(String, String, String)>,
    body: Bytes,
) -> Result<Response, BqError> {
    if t.contains('$') {
        return Ok(super::unported("insertAll into a partition decorator"));
    }
    let body = body_obj(&body)?;
    let flag = |k: &str| body.get(k) == Some(&Value::Bool(true));
    let (skip_invalid, ignore_unknown) = (flag("skipInvalidRows"), flag("ignoreUnknownValues"));
    let mut rows = Vec::new();
    if let Some(Value::Array(list)) = body.get("rows") {
        for (i, entry) in list.iter().enumerate() {
            match entry.get("json") {
                Some(Value::Object(m)) => rows.push(m.clone()),
                _ => {
                    return Err(BqError::invalid(format!(
                        "Insert entry at index {i} is missing the required json row payload"
                    )));
                }
            }
        }
    }
    blocking(move || {
        let db = s.project(&p)?;
        let mut table = table_or_404(&db, &p, &d, &t)?;
        let fields = fields_of(&table);
        let (mut errors, mut accepted, mut accepted_idx) = (Vec::new(), Vec::new(), Vec::new());
        for (i, row) in rows.iter().enumerate() {
            let mut out = Obj::new();
            let row_errors = normalize_row(&fields, row, ignore_unknown, &mut out);
            if row_errors.is_empty() {
                accepted.push(Value::Object(out));
                accepted_idx.push(i);
            } else {
                errors.push(json!({"index": i, "errors": row_errors}));
            }
        }
        let mut resp = json!({"kind": "bigquery#tableDataInsertAllResponse"});
        if !errors.is_empty() && !skip_invalid {
            errors.extend(accepted_idx.iter().map(|i| json!({"index": i, "errors": [{"reason": "stopped"}]})));
            info!(dataset = %d, table = %t, rejected = errors.len(), "insertAll stopped by invalid rows");
            resp["insertErrors"] = Value::Array(errors);
            return Ok(Json(resp).into_response());
        }
        if !accepted.is_empty() {
            append(&db, &d, &t, &fields, &accepted)?;
            let count: i64 = db.query_row(
                &format!("SELECT count(*) FROM {}.{}", quote_ident(&d), quote_ident(&t)),
                [],
                |r| r.get(0),
            ).map_err(anyhow::Error::from)?;
            table.insert("numRows".into(), count.to_string().into());
            table.insert("lastModifiedTime".into(), now_ms().to_string().into());
            store::put_table(&db, &d, &t, &table)?;
        }
        info!(dataset = %d, table = %t, accepted = accepted.len(), rejected = errors.len(), "insertAll done");
        if !errors.is_empty() {
            resp["insertErrors"] = Value::Array(errors);
        }
        Ok(Json(resp).into_response())
    })
    .await
}

fn row_error(location: &str, message: String) -> Value {
    json!({"reason": "invalid", "location": location, "message": message})
}

fn normalize_row(fields: &[Value], row: &Obj, ignore_unknown: bool, out: &mut Obj) -> Vec<Value> {
    let mut errors = Vec::new();
    if !ignore_unknown {
        for key in row.keys() {
            if !fields
                .iter()
                .any(|f| field_name(f).eq_ignore_ascii_case(key))
            {
                errors.push(row_error(key, format!("no such field: {key}.")));
            }
        }
    }
    for f in fields {
        let name = field_name(f);
        let raw = row
            .get(name)
            .or_else(|| {
                row.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v)
            })
            .filter(|v| !v.is_null());
        let Some(raw) = raw else {
            if f["mode"] == "REQUIRED" {
                errors.push(row_error(name, format!("Missing required field: {name}.")));
            } else {
                out.insert(name.into(), Value::Null);
            }
            continue;
        };
        match coerce(f, raw, ignore_unknown) {
            Ok(v) => {
                out.insert(name.into(), v);
            }
            Err(m) => errors.push(row_error(name, m)),
        }
    }
    errors
}

fn coerce(f: &Value, raw: &Value, ignore_unknown: bool) -> Result<Value, String> {
    if f["mode"] == "REPEATED" {
        let Value::Array(list) = raw else {
            return Err(format!(
                "Repeated field {} requires an array value.",
                field_name(f)
            ));
        };
        return list
            .iter()
            .map(|e| coerce_scalar(f, e, ignore_unknown))
            .collect::<Result<_, _>>()
            .map(Value::Array);
    }
    coerce_scalar(f, raw, ignore_unknown)
}

fn coerce_scalar(f: &Value, raw: &Value, ignore_unknown: bool) -> Result<Value, String> {
    let ty = f["type"].as_str().unwrap_or("STRING");
    let bad = |what: &str| {
        format!(
            "Cannot convert value to {what} (bad value): {}",
            java_str(raw)
        )
    };
    match ty {
        "INTEGER" => {
            let n = match raw {
                Value::Number(n) => n.as_i64().or_else(|| {
                    n.as_f64()
                        .filter(|x| {
                            x.fract() == 0.0
                                && *x >= -9.223_372_036_854_776e18
                                && *x < 9.223_372_036_854_776e18
                        })
                        .map(|x| x as i64)
                }),
                Value::String(s) => s.trim().parse::<i64>().ok(),
                _ => None,
            };
            n.map(Value::from).ok_or_else(|| bad("integer"))
        }
        "FLOAT" => {
            let x = match raw {
                Value::Number(n) => n.as_f64(),
                Value::String(s) => java_parse_double(s),
                _ => None,
            };
            x.map(float_value).ok_or_else(|| bad("double"))
        }
        "BOOLEAN" => match raw {
            Value::Bool(b) => Ok(Value::Bool(*b)),
            Value::String(s)
                if s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("false") =>
            {
                Ok(Value::Bool(s.eq_ignore_ascii_case("true")))
            }
            _ => Err(bad("boolean")),
        },
        "RECORD" => {
            let Value::Object(m) = raw else {
                return Err(format!(
                    "Record field {} requires an object value.",
                    field_name(f)
                ));
            };
            let children = f["fields"].as_array().cloned().unwrap_or_default();
            let mut nested = Obj::new();
            match normalize_row(&children, m, ignore_unknown, &mut nested).first() {
                Some(e) => Err(e["message"].as_str().unwrap_or_default().to_string()),
                None => Ok(Value::Object(nested)),
            }
        }
        "TIMESTAMP" => {
            let text = java_str(raw);
            let unparsed = || {
                format!(
                    "Could not parse '{text}' as a timestamp. Required format is YYYY-MM-DD HH:MM[:SS[.SSSSSS]]"
                )
            };
            let micros = timestamp_micros(&text).ok_or_else(unparsed)?;
            if !(MIN_MICROS..=MAX_MICROS).contains(&micros) {
                return Err(format!("Timestamp is out of supported range: {text}"));
            }
            Ok(Value::String(iso_micros(micros)))
        }
        _ => match raw {
            Value::String(_) | Value::Number(_) | Value::Bool(_) => {
                Ok(Value::String(java_str(raw)))
            }
            _ => Err(bad(ty)),
        },
    }
}

fn float_value(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or_else(|| Value::String(java_double(x)), Value::Number)
}

fn java_parse_double(s: &str) -> Option<f64> {
    let t = s.trim();
    let body = t.trim_start_matches(['+', '-']);
    if matches!(body, "NaN" | "Infinity") {
        return t.replace("Infinity", "inf").parse().ok();
    }
    let t = t.strip_suffix(['d', 'D', 'f', 'F']).unwrap_or(t);
    if !t
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'))
    {
        return None;
    }
    t.parse().ok()
}

fn append(db: &Database, d: &str, t: &str, fields: &[Value], rows: &[Value]) -> anyhow::Result<()> {
    let row_type = fields
        .iter()
        .map(|f| format!("{} {}", quote_ident(field_name(f)), meta::stage_type(f)))
        .collect::<Vec<_>>()
        .join(", ");
    let cols = fields
        .iter()
        .map(|f| quote_ident(field_name(f)))
        .collect::<Vec<_>>()
        .join(", ");
    let exprs = fields
        .iter()
        .map(|f| {
            let e = format!("r.{}", quote_ident(field_name(f)));
            unstage(f, &e, 0).unwrap_or(e)
        })
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "INSERT INTO {}.{} ({cols}) SELECT {exprs} FROM (SELECT unnest(CAST(?::JSON AS STRUCT({row_type})[])) AS r)",
        quote_ident(d),
        quote_ident(t)
    );
    db.execute(&sql, [serde_json::to_string(rows)?])?;
    Ok(())
}

// BYTES are staged as base64 text; JSON as text, which the column cast parses.
fn unstage(f: &Value, e: &str, depth: usize) -> Option<String> {
    if f["mode"] == "REPEATED" {
        let x = format!("x{depth}");
        let mut elem = f.clone();
        elem["mode"] = "NULLABLE".into();
        return unstage(&elem, &x, depth + 1)
            .map(|inner| format!("list_transform({e}, lambda {x}: {inner})"));
    }
    match f["type"].as_str() {
        Some("BYTES") => Some(format!("from_base64({e})")),
        Some("RECORD") => {
            let children = f["fields"].as_array()?;
            let parts: Vec<_> = children
                .iter()
                .map(|c| {
                    let ce = format!("({e}).{}", quote_ident(field_name(c)));
                    (
                        unstage(c, &ce, depth).is_some(),
                        unstage(c, &ce, depth).unwrap_or(ce),
                    )
                })
                .collect();
            parts.iter().any(|(changed, _)| *changed).then(|| {
                let packed = children
                    .iter()
                    .zip(&parts)
                    .map(|(c, (_, v))| format!("{} := {v}", quote_ident(field_name(c))))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("CASE WHEN {e} IS NULL THEN NULL ELSE struct_pack({packed}) END")
            })
        }
        _ => None,
    }
}

#[derive(Deserialize, Default)]
pub struct DataParams {
    #[serde(rename = "maxResults")]
    pub(super) max_results: Option<i64>,
    #[serde(rename = "pageToken")]
    pub(super) page_token: Option<String>,
    #[serde(rename = "startIndex")]
    pub(super) start_index: Option<i64>,
    #[serde(
        rename = "formatOptions.useInt64Timestamp",
        default,
        deserialize_with = "super::meta::query_bool"
    )]
    pub(super) use_int64: Option<bool>,
    #[serde(rename = "formatOptions.timestampOutputFormat")]
    pub(super) ts_format: Option<String>,
}

#[derive(Clone, Copy)]
pub(super) enum TsFormat {
    Float64,
    Int64,
    Iso,
}

pub(super) fn ts_format(q: &DataParams) -> TsFormat {
    match q.ts_format.as_deref().map(str::to_uppercase).as_deref() {
        Some("INT64") => TsFormat::Int64,
        Some("ISO8601_STRING") => TsFormat::Iso,
        Some("FLOAT64") => TsFormat::Float64,
        _ if q.use_int64 == Some(true) => TsFormat::Int64,
        _ => TsFormat::Float64,
    }
}

async fn list_data(
    AxState(s): AxState<State>,
    Path((p, d, t)): Path<(String, String, String)>,
    Query(q): Query<DataParams>,
) -> Result<Response, BqError> {
    if t.contains('$') {
        return Ok(super::unported("tabledata.list of a partition decorator"));
    }
    blocking(move || {
        let db = s.project(&p)?;
        let table = table_or_404(&db, &p, &d, &t)?;
        let fields = fields_of(&table);
        let rows = read_rows(&db, &d, &t, &fields)?;
        let fmt = ts_format(&q);
        let (lo, hi, next) = page(rows.len(), &q);
        let mut resp = json!({"kind": "bigquery#tableDataList", "totalRows": rows.len().to_string()});
        if lo < hi {
            let encoded: Vec<Value> = rows[lo..hi].iter().map(|r| encode_row(&fields, r, fmt)).collect();
            resp["rows"] = Value::Array(encoded);
        }
        if let Some(next) = next {
            resp["pageToken"] = next.into();
        }
        info!(dataset = %d, table = %t, total = rows.len(), returned = hi - lo, "tabledata.list done");
        Ok(Json(resp).into_response())
    })
    .await
}

pub(super) fn page(total: usize, q: &DataParams) -> (usize, usize, Option<String>) {
    if q.max_results == Some(0) {
        return (0, 0, None);
    }
    let b64 = base64::engine::general_purpose::STANDARD;
    let token = q.page_token.as_deref().filter(|t| !t.trim().is_empty());
    let cursor = token
        .and_then(|t| b64.decode(t).ok())
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|s| {
            let mut parts = s.split(':');
            let offset = parts.next()?.parse::<i64>().ok()?;
            let size = parts.next().map(str::parse::<i64>).transpose().ok()?;
            parts.next().is_none().then_some((offset, size))
        })
        .unwrap_or((0, None));
    let offset = if token.is_some() {
        cursor.0
    } else {
        q.start_index.unwrap_or(0)
    };
    if offset < 0 || offset as usize >= total {
        return (0, 0, None);
    }
    let size = match (q.max_results, cursor.1) {
        (Some(m), _) if m > 0 => m as usize,
        (_, Some(c)) if c > 0 => c as usize,
        _ => total,
    };
    let lo = offset as usize;
    let hi = lo.saturating_add(size).min(total);
    (
        lo,
        hi,
        (hi < total).then(|| b64.encode(format!("{hi}:{size}"))),
    )
}

pub(super) fn read_rows(
    db: &Database,
    d: &str,
    t: &str,
    fields: &[Value],
) -> anyhow::Result<Vec<Vec<Value>>> {
    if fields.is_empty() || store::data_columns(db, d, t)?.is_empty() {
        return Ok(Vec::new());
    }
    let cols = fields
        .iter()
        .map(|f| quote_ident(field_name(f)))
        .collect::<Vec<_>>()
        .join(", ");
    let mut st = db.prepare(&format!(
        "SELECT {cols} FROM {}.{} ORDER BY rowid",
        quote_ident(d),
        quote_ident(t)
    ))?;
    let mut out = Vec::new();
    for batch in st.query_arrow([])? {
        for i in 0..batch.num_rows() {
            out.push(
                batch
                    .columns()
                    .iter()
                    .map(|c| arrow_value_to_typed_json(c.as_ref(), i))
                    .collect(),
            );
        }
    }
    Ok(out)
}

pub(super) fn encode_row(fields: &[Value], row: &[Value], fmt: TsFormat) -> Value {
    let cells: Vec<Value> = fields
        .iter()
        .zip(row)
        .map(|(f, v)| json!({"v": encode_value(f, v, fmt)}))
        .collect();
    json!({"f": cells})
}

fn encode_value(f: &Value, v: &Value, fmt: TsFormat) -> Value {
    match v {
        Value::Null if f["mode"] == "REPEATED" => json!([]),
        Value::Array(list) if f["mode"] == "REPEATED" => list
            .iter()
            .map(|e| json!({"v": encode_scalar(f, e, fmt)}))
            .collect(),
        _ => encode_scalar(f, v, fmt),
    }
}

fn encode_scalar(f: &Value, v: &Value, fmt: TsFormat) -> Value {
    match (f["type"].as_str().unwrap_or("STRING"), v) {
        (_, Value::Null) => Value::Null,
        ("RECORD", Value::Object(m)) => {
            let children = f["fields"].as_array().cloned().unwrap_or_default();
            let cells: Vec<Value> = children
                .iter()
                .map(|c| json!({"v": encode_value(c, m.get(field_name(c)).unwrap_or(&Value::Null), fmt)}))
                .collect();
            json!({"f": cells})
        }
        (_, Value::Bool(b)) => Value::String(b.to_string()),
        ("TIMESTAMP", Value::String(s)) => Value::String(match timestamp_micros(s) {
            None => s.clone(),
            Some(us) => match fmt {
                TsFormat::Int64 => us.to_string(),
                TsFormat::Iso => iso_micros(us),
                TsFormat::Float64 => micros_to_seconds(us),
            },
        }),
        ("FLOAT", Value::Number(n)) => {
            Value::String(n.as_f64().map_or_else(|| n.to_string(), java_double))
        }
        ("NUMERIC" | "BIGNUMERIC", Value::String(s)) => Value::String(strip_decimal(s)),
        (_, Value::String(s)) => Value::String(s.clone()),
        (_, other) => Value::String(java_str(other)),
    }
}

fn strip_decimal(s: &str) -> String {
    if !s.contains('.') {
        return s.to_string();
    }
    let t = s.trim_end_matches('0').trim_end_matches('.');
    if t == "-0" { "0".into() } else { t.into() }
}

fn java_str(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) if n.is_f64() => n.as_f64().map_or_else(|| n.to_string(), java_double),
        Value::Number(n) => n.to_string(),
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(java_str).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, v)| format!("{k}={}", java_str(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn java_double(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    let a = x.abs();
    if a == 0.0 {
        return format!("{sign}0.0");
    }
    let sci = format!("{a:e}");
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits = mant.replace('.', "");
    if (1e-3..1e7).contains(&a) {
        if exp >= 0 {
            let int_len = exp as usize + 1;
            let padded = format!("{digits:0<int_len$}");
            let (int, frac) = padded.split_at(int_len);
            return format!("{sign}{int}.{}", if frac.is_empty() { "0" } else { frac });
        }
        return format!("{sign}0.{}{digits}", "0".repeat((-exp - 1) as usize));
    }
    let (first, rest) = digits.split_at(1);
    format!(
        "{sign}{first}.{}E{exp}",
        if rest.is_empty() { "0" } else { rest }
    )
}

fn micros_to_seconds(us: i64) -> String {
    let sign = if us < 0 { "-" } else { "" };
    let a = us.unsigned_abs();
    let frac = format!("{:06}", a % 1_000_000);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        format!("{sign}{}", a / 1_000_000)
    } else {
        format!("{sign}{}.{frac}", a / 1_000_000)
    }
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn iso_micros(us: i64) -> String {
    let (days, rem) = (us.div_euclid(86_400_000_000), us.rem_euclid(86_400_000_000));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let secs = rem / 1_000_000;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:06}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60,
        rem % 1_000_000
    )
}

fn epoch_seconds_micros(s: &str) -> Option<i64> {
    let (neg, body) = match s.as_bytes().first()? {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    let (num, exp) = match body.find(['e', 'E']) {
        Some(i) => (&body[..i], body[i + 1..].parse::<i32>().ok()?),
        None => (body, 0),
    };
    let (int, frac) = num.split_once('.').unwrap_or((num, ""));
    if int.is_empty() && frac.is_empty()
        || !(int.bytes().chain(frac.bytes()).all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let digits = format!("{int}{frac}");
    let digits = digits.trim_start_matches('0');
    if digits.len() > 36 {
        return None;
    }
    let mant: i128 = if digits.is_empty() {
        0
    } else {
        digits.parse().ok()?
    };
    let shift = exp - frac.len() as i32 + 6;
    let v = if shift >= 0 {
        mant.checked_mul(10i128.checked_pow(shift as u32)?)?
    } else if shift < -37 {
        0
    } else {
        let p = 10i128.pow((-shift) as u32);
        (mant + p / 2) / p
    };
    i64::try_from(if neg { -v } else { v }).ok()
}

fn timestamp_micros(text: &str) -> Option<i64> {
    let text = text.trim();
    if let Some(us) = epoch_seconds_micros(text) {
        return Some(us);
    }
    let owned = match text.strip_suffix(" UTC") {
        Some(t) => format!("{t}Z"),
        None => text.to_string(),
    };
    civil_micros(&owned)
}

fn take_digits<'a>(s: &mut &'a str, n: usize) -> Option<&'a str> {
    let len = s.bytes().take_while(u8::is_ascii_digit).count();
    if len < n {
        return None;
    }
    let (head, tail) = s.split_at(n);
    *s = tail;
    Some(head)
}

fn eat(s: &mut &str, c: char) -> bool {
    s.strip_prefix(c).map(|t| *s = t).is_some()
}

fn civil_micros(text: &str) -> Option<i64> {
    let mut s = text;
    let neg = eat(&mut s, '-');
    let year_len = s.bytes().take_while(u8::is_ascii_digit).count();
    if year_len != 4 {
        return None;
    }
    let year: i64 = take_digits(&mut s, 4)?.parse().ok()?;
    let year = if neg { -year } else { year };
    let sep = if s.starts_with('/') { '/' } else { '-' };
    if !eat(&mut s, sep) {
        return None;
    }
    let month: i64 = take_digits(&mut s, 2)?.parse().ok()?;
    if !eat(&mut s, sep) {
        return None;
    }
    let day: i64 = take_digits(&mut s, 2)?.parse().ok()?;
    if !(eat(&mut s, ' ') || eat(&mut s, 'T')) {
        return None;
    }
    let hour: i64 = take_digits(&mut s, 2)?.parse().ok()?;
    if !eat(&mut s, ':') {
        return None;
    }
    let minute: i64 = take_digits(&mut s, 2)?.parse().ok()?;
    let (mut second, mut micros) = (0, 0);
    if eat(&mut s, ':') {
        second = take_digits(&mut s, 2)?.parse().ok()?;
        if eat(&mut s, '.') {
            let len = s.bytes().take_while(u8::is_ascii_digit).count();
            if len == 0 || len > 9 {
                return None;
            }
            let frac = take_digits(&mut s, len)?;
            micros = format!("{frac:0<6}")[..6].parse().ok()?;
        }
        s = s.trim_start();
    } else if !(s.is_empty() || s == "Z" || s.starts_with(['+', '-'])) {
        return None;
    }
    let offset_secs = match s {
        "" | "Z" => 0,
        _ => {
            let sign = if eat(&mut s, '+') {
                1
            } else if eat(&mut s, '-') {
                -1
            } else {
                return None;
            };
            let hh: i64 = take_digits(&mut s, 2)?.parse().ok()?;
            eat(&mut s, ':');
            let mm: i64 = if s.is_empty() {
                0
            } else {
                take_digits(&mut s, 2)?.parse().ok()?
            };
            if !s.is_empty() || hh > 18 || mm > 59 || hh * 60 + mm > 18 * 60 {
                return None;
            }
            sign * (hh * 3600 + mm * 60)
        }
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let dim = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=12).contains(&month)
        || day < 1
        || day > dim[(month - 1) as usize]
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let secs = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second
        - offset_secs;
    Some(secs * 1_000_000 + micros)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_parse_like_the_java_codec() {
        let cases = [
            (
                "2024-01-02T03:04:05.5Z",
                Some("2024-01-02T03:04:05.500000Z"),
            ),
            ("1704164645", Some("2024-01-02T03:04:05.000000Z")),
            ("2023-10-01 12:00 UTC", Some("2023-10-01T12:00:00.000000Z")),
            ("2024/01/02 03:04", Some("2024-01-02T03:04:00.000000Z")),
            (
                "2024-01-02 03:04:05+07:00",
                Some("2024-01-01T20:04:05.000000Z"),
            ),
            ("2024-01-02", None),
            ("2024-02-30 00:00:00", None),
            ("nope", None),
        ];
        for (input, want) in cases {
            assert_eq!(
                timestamp_micros(input).map(iso_micros).as_deref(),
                want,
                "{input}"
            );
        }
        assert_eq!(micros_to_seconds(1_704_164_645_500_000), "1704164645.5");
        assert_eq!(micros_to_seconds(-1_500_000), "-1.5");
        assert_eq!(iso_micros(MIN_MICROS), "0001-01-01T00:00:00.000000Z");
    }

    #[test]
    fn doubles_render_like_java() {
        for (x, want) in [
            (7.0, "7.0"),
            (1.25, "1.25"),
            (1e10, "1.0E10"),
            (1e-5, "1.0E-5"),
            (0.001, "0.001"),
            (-123.5, "-123.5"),
        ] {
            assert_eq!(java_double(x), want);
        }
    }

    #[test]
    fn coerce_reports_java_messages() {
        let f = json!({"name": "n", "type": "INTEGER"});
        assert_eq!(coerce(&f, &json!("12"), false), Ok(json!(12)));
        assert_eq!(coerce(&f, &json!(3.0), false), Ok(json!(3)));
        assert_eq!(
            coerce(&f, &json!(1.5), false),
            Err("Cannot convert value to integer (bad value): 1.5".into())
        );
        let r = json!({"name": "r", "type": "RECORD", "fields": [{"name": "a", "type": "INTEGER", "mode": "REQUIRED"}]});
        assert_eq!(
            coerce(&r, &json!({}), false),
            Err("Missing required field: a.".into())
        );
    }

    #[test]
    fn pages_follow_the_cursor() {
        let q = |m: Option<i64>, t: Option<&str>| DataParams {
            max_results: m,
            page_token: t.map(String::from),
            start_index: None,
            use_int64: None,
            ts_format: None,
        };
        assert_eq!(page(3, &q(Some(1), None)), (0, 1, Some("MTox".into())));
        assert_eq!(page(3, &q(None, Some("MTox"))), (1, 2, Some("Mjox".into())));
        assert_eq!(page(3, &q(None, Some("Mjox"))), (2, 3, None));
        assert_eq!(page(3, &q(Some(0), None)), (0, 0, None));
    }
}
