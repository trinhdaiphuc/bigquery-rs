use super::BqError;
use serde_json::{Map, Value};

pub const TABLE_FIELDS: &[&str] = &[
    "expirationTime",
    "partitionDefinition",
    "requirePartitionFilter",
    "timePartitioning",
    "maxStaleness",
    "view",
    "materializedView",
    "defaultRoundingMode",
    "tableReplicationInfo",
    "tableConstraints",
    "clustering",
    "biglakeConfiguration",
    "externalCatalogTableOptions",
    "managedTableType",
    "encryptionConfiguration",
    "defaultCollation",
    "rangePartitioning",
    "resourceTags",
    "externalDataConfiguration",
];

pub const DATASET_FIELDS: &[&str] = &[
    "defaultCollation",
    "defaultRoundingMode",
    "defaultEncryptionConfiguration",
    "resourceTags",
    "isCaseInsensitive",
    "maxTimeTravelHours",
    "storageBillingModel",
    "externalCatalogDatasetOptions",
    "defaultPartitionExpirationMs",
    "externalDatasetReference",
    "defaultTableExpirationMs",
    "linkedDatasetSource",
];

// "This field cannot be updated once it is set": ignored on update and patch.
const IMMUTABLE: &str = "linkedDatasetSource";
const INT64_FIELDS: &[&str] = &[
    "expirationTime",
    "defaultTableExpirationMs",
    "defaultPartitionExpirationMs",
    "maxTimeTravelHours",
];
const MIN_TABLE_EXPIRATION_MS: i64 = 3_600_000;

pub type Obj = Map<String, Value>;

pub fn writable(source: &Obj, allowed: &[&str]) -> Result<Obj, BqError> {
    let mut out = Obj::new();
    for (k, v) in source {
        if allowed.contains(&k.as_str()) && !v.is_null() {
            out.insert(k.clone(), normalize(k, v)?);
        }
    }
    Ok(out)
}

pub fn patch(target: &mut Obj, patch: &Obj, allowed: &[&str]) -> Result<(), BqError> {
    for (k, v) in patch {
        if !allowed.contains(&k.as_str()) || k == IMMUTABLE {
            continue;
        }
        if v.is_null() {
            target.remove(k);
        } else {
            target.insert(k.clone(), normalize(k, v)?);
        }
    }
    Ok(())
}

pub fn replace(target: &mut Obj, update: &Obj, allowed: &[&str]) -> Result<(), BqError> {
    let immutable = target.get(IMMUTABLE).cloned();
    target.retain(|k, _| !allowed.contains(&k.as_str()));
    target.extend(writable(update, allowed)?);
    target.remove(IMMUTABLE);
    if let Some(v) = immutable {
        target.insert(IMMUTABLE.into(), v);
    }
    Ok(())
}

fn strip_nulls(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k.clone(), strip_nulls(v)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(strip_nulls).collect()),
        _ => v.clone(),
    }
}

fn normalize(key: &str, value: &Value) -> Result<Value, BqError> {
    let mut v = strip_nulls(value);
    if INT64_FIELDS.contains(&key)
        && let Value::Number(n) = &v
    {
        return Ok(Value::String(exact_long(key, n)?.to_string()));
    }
    if key == "timePartitioning"
        && let Some(Value::Number(n)) = v.get("expirationMs")
    {
        let s = exact_long("expirationMs", n)?.to_string();
        v["expirationMs"] = Value::String(s);
    }
    if key == "rangePartitioning"
        && let Some(Value::Object(range)) = v.get_mut("range")
    {
        for (k, x) in range.iter_mut() {
            if let Value::Number(n) = x {
                *x = Value::String(exact_long(k, n)?.to_string());
            }
        }
    }
    Ok(v)
}

fn exact_long(key: &str, n: &serde_json::Number) -> Result<i64, BqError> {
    if let Some(i) = n.as_i64() {
        return Ok(i);
    }
    match n.as_f64() {
        Some(f) if f.fract() == 0.0 && f.abs() < 9.2e18 => Ok(f as i64),
        _ => Err(BqError::invalid(format!(
            "{key} must be an integer, got {n}"
        ))),
    }
}

pub fn long_value(map: &Obj, key: &str) -> Result<Option<i64>, BqError> {
    match map.get(key) {
        Some(Value::Number(n)) => exact_long(key, n).map(Some),
        Some(Value::String(s)) if !s.trim().is_empty() => s
            .trim()
            .parse()
            .map(Some)
            .map_err(|_| BqError::invalid(format!("{key} must be an integer, got {s}"))),
        _ => Ok(None),
    }
}

pub fn validate_dataset(extra: &Obj) -> Result<(), BqError> {
    if long_value(extra, "defaultTableExpirationMs")?
        .is_some_and(|t| t != 0 && t < MIN_TABLE_EXPIRATION_MS)
    {
        return Err(BqError::invalid(format!(
            "defaultTableExpirationMs must be at least {MIN_TABLE_EXPIRATION_MS} milliseconds (one hour)"
        )));
    }
    if long_value(extra, "defaultPartitionExpirationMs")?.is_some_and(|p| p < 0) {
        return Err(BqError::invalid(
            "defaultPartitionExpirationMs must not be negative",
        ));
    }
    if long_value(extra, "maxTimeTravelHours")?.is_some_and(|h| !(48..=168).contains(&h)) {
        return Err(BqError::invalid(
            "maxTimeTravelHours must be between 48 and 168",
        ));
    }
    Ok(())
}

fn find_field<'a>(fields: &'a [Value], name: &str) -> Option<&'a Value> {
    fields.iter().find(|f| {
        f["name"]
            .as_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
    })
}

fn validate_field_names(fields: &[Value]) -> Result<(), BqError> {
    for f in fields {
        if let Some(n) = f["name"].as_str()
            && n.to_uppercase().starts_with("_PARTITION")
        {
            return Err(BqError::invalid(format!(
                "{n} uses the reserved _PARTITION prefix"
            )));
        }
        if let Some(children) = f["fields"].as_array() {
            validate_field_names(children)?;
        }
    }
    Ok(())
}

pub fn validate_table(extra: &Obj, fields: &[Value]) -> Result<(), BqError> {
    long_value(extra, "expirationTime")?;
    validate_field_names(fields)?;
    if extra.contains_key("timePartitioning") && extra.contains_key("rangePartitioning") {
        return Err(BqError::invalid(
            "Cannot specify both time partitioning and range partitioning",
        ));
    }
    match extra.get("timePartitioning") {
        None | Some(Value::Null) => {}
        Some(Value::Object(tp)) => {
            let ty = tp.get("type").and_then(Value::as_str);
            if !matches!(ty, Some("DAY" | "HOUR" | "MONTH" | "YEAR")) {
                return Err(BqError::invalid(
                    "timePartitioning.type must be one of DAY, HOUR, MONTH or YEAR",
                ));
            }
            if long_value(tp, "expirationMs")?.is_some_and(|e| e <= 0) {
                return Err(BqError::invalid(
                    "timePartitioning.expirationMs must be positive",
                ));
            }
            if let Some(raw) = tp.get("field") {
                let field = raw
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        BqError::invalid("timePartitioning.field must be a non-empty string")
                    })?;
                let f = find_field(fields, field).ok_or_else(|| {
                    BqError::invalid(format!(
                        "The field specified for time partitioning ({field}) is not in the table schema"
                    ))
                })?;
                let fty = f["type"].as_str().unwrap_or("");
                if !matches!(fty, "DATE" | "DATETIME" | "TIMESTAMP") {
                    return Err(BqError::invalid(format!(
                        "The field specified for time partitioning ({field}) must be DATE, DATETIME or TIMESTAMP"
                    )));
                }
                if f["mode"] == "REPEATED" {
                    return Err(BqError::invalid(format!(
                        "The field specified for time partitioning ({field}) cannot be repeated"
                    )));
                }
                if fty == "DATE" && ty == Some("HOUR") {
                    return Err(BqError::invalid(
                        "DATE fields do not support HOUR partitioning",
                    ));
                }
            }
        }
        Some(_) => return Err(BqError::invalid("timePartitioning must be an object")),
    }
    match extra.get("rangePartitioning") {
        None | Some(Value::Null) => {}
        Some(Value::Object(rp)) => {
            let field = rp
                .get("field")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    BqError::invalid("rangePartitioning.field must be a non-empty string")
                })?;
            let f = find_field(fields, field).ok_or_else(|| {
                BqError::invalid(format!(
                    "The field specified for range partitioning ({field}) is not in the table schema"
                ))
            })?;
            if f["type"] != "INTEGER" || f["mode"] == "REPEATED" {
                return Err(BqError::invalid(format!(
                    "The field specified for range partitioning ({field}) must be a non-repeated INTEGER"
                )));
            }
            let Some(Value::Object(range)) = rp.get("range") else {
                return Err(BqError::invalid("rangePartitioning.range is required"));
            };
            let req = |k: &str| -> Result<i64, BqError> {
                long_value(range, k)?.ok_or_else(|| {
                    BqError::invalid(format!(
                        "rangePartitioning.range.{k} is required and must be an integer"
                    ))
                })
            };
            let (start, end, interval) = (req("start")?, req("end")?, req("interval")?);
            if end <= start {
                return Err(BqError::invalid(
                    "rangePartitioning.range.end must be greater than start",
                ));
            }
            if interval <= 0 {
                return Err(BqError::invalid(
                    "rangePartitioning.range.interval must be positive",
                ));
            }
        }
        Some(_) => return Err(BqError::invalid("rangePartitioning must be an object")),
    }
    Ok(())
}

pub fn same_partitioning(a: &Obj, b: &Obj) -> bool {
    let obj = |m: &Obj, k: &str| m.get(k).and_then(Value::as_object).cloned();
    let field_eq = |x: &Value, y: &Value| match (x.as_str(), y.as_str()) {
        (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
        _ => x.is_null() && y.is_null(),
    };
    let null = Value::Null;
    match (obj(a, "timePartitioning"), obj(b, "timePartitioning")) {
        (None, None) => {}
        (Some(x), Some(y)) => {
            let ty = |m: &Obj| {
                m.get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("null")
                    .to_uppercase()
            };
            return ty(&x) == ty(&y)
                && field_eq(
                    x.get("field").unwrap_or(&null),
                    y.get("field").unwrap_or(&null),
                );
        }
        _ => return false,
    }
    match (obj(a, "rangePartitioning"), obj(b, "rangePartitioning")) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            field_eq(
                x.get("field").unwrap_or(&null),
                y.get("field").unwrap_or(&null),
            ) && x.get("range") == y.get("range")
        }
        _ => false,
    }
}

pub fn apply_dataset_defaults(
    table: &mut Obj,
    dataset: &Obj,
    creation_ms: i64,
) -> Result<(), BqError> {
    let partition_default = long_value(dataset, "defaultPartitionExpirationMs")?.filter(|p| *p > 0);
    if let (Some(Value::Object(tp)), Some(p)) =
        (table.get_mut("timePartitioning"), partition_default)
    {
        tp.entry("expirationMs")
            .or_insert_with(|| Value::String(p.to_string()));
        return Ok(());
    }
    if let Some(d) = long_value(dataset, "defaultTableExpirationMs")?.filter(|d| *d > 0) {
        table
            .entry("expirationTime")
            .or_insert_with(|| Value::String((creation_ms + d).to_string()));
    }
    Ok(())
}

pub fn expired(table: &Obj, now_ms: i64) -> bool {
    matches!(long_value(table, "expirationTime"), Ok(Some(e)) if e <= now_ms)
}

pub fn normalize_schema(schema: &Value) -> Result<Value, BqError> {
    let Some(fields) = schema.get("fields").and_then(Value::as_array) else {
        return Ok(schema.clone());
    };
    Ok(serde_json::json!({ "fields": normalize_fields(fields)? }))
}

fn normalize_fields(fields: &[Value]) -> Result<Vec<Value>, BqError> {
    fields
        .iter()
        .map(|f| {
            let name = f["name"]
                .as_str()
                .filter(|n| !n.trim().is_empty())
                .ok_or_else(|| BqError::invalid("Table schema field name cannot be empty"))?;
            let ty = match f["type"].as_str().map(str::to_uppercase).as_deref() {
                None => "STRING".to_string(),
                Some("INT64") => "INTEGER".into(),
                Some("FLOAT64") => "FLOAT".into(),
                Some("BOOL") => "BOOLEAN".into(),
                Some("STRUCT") => "RECORD".into(),
                Some(t) => t.to_string(),
            };
            let mode = f["mode"]
                .as_str()
                .filter(|m| !m.trim().is_empty())
                .map_or("NULLABLE".into(), str::to_uppercase);
            let mut out = Obj::new();
            out.insert("name".into(), name.into());
            out.insert("type".into(), ty.into());
            out.insert("mode".into(), mode.into());
            if let Some(d) = f.get("description").filter(|d| !d.is_null()) {
                out.insert("description".into(), d.clone());
            }
            if let Some(children) = f["fields"].as_array() {
                out.insert("fields".into(), Value::Array(normalize_fields(children)?));
            }
            Ok(Value::Object(out))
        })
        .collect()
}

pub fn duck_type(field: &Value) -> String {
    column_type(field, false)
}

pub fn stage_type(field: &Value) -> String {
    column_type(field, true)
}

fn column_type(field: &Value, staged: bool) -> String {
    let base = match field["type"].as_str().unwrap_or("STRING") {
        "BYTES" | "JSON" if staged => "VARCHAR".into(),
        "RECORD" => match field["fields"].as_array().filter(|c| !c.is_empty()) {
            None if staged => "VARCHAR".to_string(),
            None => "JSON".to_string(),
            Some(children) => format!(
                "STRUCT({})",
                children
                    .iter()
                    .map(|c| format!(
                        "{} {}",
                        quote_ident(c["name"].as_str().unwrap_or("")),
                        column_type(c, staged)
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
        "INTEGER" => "BIGINT".into(),
        "FLOAT" => "DOUBLE".into(),
        "BOOLEAN" => "BOOLEAN".into(),
        "NUMERIC" | "BIGNUMERIC" => "DECIMAL(38,9)".into(),
        "BYTES" => "BLOB".into(),
        "DATE" => "DATE".into(),
        "TIME" => "TIME".into(),
        "DATETIME" => "TIMESTAMP".into(),
        "TIMESTAMP" => "TIMESTAMPTZ".into(),
        "JSON" => "JSON".into(),
        _ => "VARCHAR".into(),
    };
    if field["mode"] == "REPEATED" {
        format!("{base}[]")
    } else {
        base
    }
}

pub fn quote_ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

pub fn quote_literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub fn query_bool<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    let raw: Option<String> = serde::Deserialize::deserialize(d)?;
    Ok(raw.map(|v| v.eq_ignore_ascii_case("true")))
}

pub fn query_flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(query_bool(d)?.unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn obj(v: Value) -> Obj {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn validates_like_the_java_emulator() {
        let fields = vec![
            json!({"name":"d","type":"DATE","mode":"NULLABLE"}),
            json!({"name":"n","type":"INTEGER"}),
        ];
        assert!(
            validate_table(
                &obj(json!({"timePartitioning":{"type":"DAY","field":"d"}})),
                &fields
            )
            .is_ok()
        );
        assert!(
            validate_table(
                &obj(json!({"timePartitioning":{"type":"HOUR","field":"d"}})),
                &fields
            )
            .is_err()
        );
        assert!(
            validate_table(
                &obj(json!({"timePartitioning":{"type":"DAY","field":"x"}})),
                &fields
            )
            .is_err()
        );
        let range = json!({"rangePartitioning":{"field":"n","range":{"start":"0","end":"10","interval":"0"}}});
        assert!(validate_table(&obj(range), &fields).is_err());
        assert!(validate_dataset(&obj(json!({"maxTimeTravelHours":"200"}))).is_err());
        assert!(validate_dataset(&obj(json!({"defaultTableExpirationMs":0}))).is_ok());
    }

    #[test]
    fn normalizes_int64_and_keeps_immutable_fields() -> Result<(), BqError> {
        let w = writable(
            &obj(
                json!({"expirationTime":5, "bogus":1, "timePartitioning":{"type":"DAY","expirationMs":7,"field":null}}),
            ),
            TABLE_FIELDS,
        )?;
        assert_eq!(
            Value::Object(w),
            json!({"expirationTime":"5","timePartitioning":{"type":"DAY","expirationMs":"7"}})
        );
        let mut t = obj(json!({"linkedDatasetSource":{"a":1},"defaultCollation":"x"}));
        replace(
            &mut t,
            &obj(json!({"linkedDatasetSource":{"a":2}})),
            DATASET_FIELDS,
        )?;
        assert_eq!(Value::Object(t), json!({"linkedDatasetSource":{"a":1}}));
        Ok(())
    }
}
