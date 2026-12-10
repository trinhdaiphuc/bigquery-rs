use super::BqError;
use super::meta::{self, quote_ident};
use crate::executor::Database;
use regex::Regex;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq)]
pub enum DuckType {
    Scalar(String),
    List(Box<DuckType>),
    Struct(Vec<(String, DuckType)>),
}

pub fn parse_type(s: &str) -> DuckType {
    let mut p = TypeParser {
        s: s.trim().chars().collect(),
        pos: 0,
    };
    p.parse()
}

struct TypeParser {
    s: Vec<char>,
    pos: usize,
}

impl TypeParser {
    fn peek(&self) -> char {
        self.s.get(self.pos).copied().unwrap_or('\0')
    }

    fn skip_spaces(&mut self) {
        while self.peek().is_whitespace() {
            self.pos += 1;
        }
    }

    fn word(&mut self) -> String {
        let start = self.pos;
        while self.pos < self.s.len()
            && (self.s[self.pos].is_alphanumeric() || self.s[self.pos] == '_')
        {
            self.pos += 1;
        }
        self.s[start..self.pos].iter().collect()
    }

    fn name(&mut self) -> String {
        self.skip_spaces();
        if self.peek() != '"' {
            return self.word();
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.s.len() {
            let c = self.s[self.pos];
            self.pos += 1;
            if c == '"' {
                if self.peek() == '"' {
                    out.push('"');
                    self.pos += 1;
                    continue;
                }
                break;
            }
            out.push(c);
        }
        out
    }

    fn skip_balanced(&mut self) {
        let mut depth = 0;
        while self.pos < self.s.len() {
            let c = self.s[self.pos];
            self.pos += 1;
            match c {
                '\'' => {
                    while self.pos < self.s.len() {
                        self.pos += 1;
                        if self.s[self.pos - 1] == '\'' {
                            break;
                        }
                    }
                }
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return;
                    }
                }
                _ => {}
            }
        }
    }

    fn parse(&mut self) -> DuckType {
        self.skip_spaces();
        let upper = self.word().to_uppercase();
        let mut ty = if upper == "STRUCT" && self.peek() == '(' {
            self.pos += 1;
            let mut fields = Vec::new();
            loop {
                self.skip_spaces();
                if self.peek() == ')' {
                    self.pos += 1;
                    break;
                }
                let before = self.pos;
                let name = self.name();
                let t = self.parse();
                if self.pos == before {
                    break;
                }
                fields.push((name, t));
                self.skip_spaces();
                if self.peek() == ',' {
                    self.pos += 1;
                }
            }
            DuckType::Struct(fields)
        } else {
            let mut base = upper;
            loop {
                let save = self.pos;
                self.skip_spaces();
                let next = self.word().to_uppercase();
                if matches!(next.as_str(), "WITH" | "TIME" | "ZONE" | "PRECISION") {
                    base.push(' ');
                    base.push_str(&next);
                } else {
                    self.pos = save;
                    break;
                }
            }
            self.skip_spaces();
            if self.peek() == '(' {
                self.skip_balanced();
            }
            DuckType::Scalar(base)
        };
        self.skip_spaces();
        while self.peek() == '[' {
            while self.pos < self.s.len() && self.s[self.pos] != ']' {
                self.pos += 1;
            }
            self.pos += 1;
            ty = DuckType::List(Box::new(ty));
            self.skip_spaces();
        }
        ty
    }
}

fn scalar_bq_type(base: &str) -> &'static str {
    match base.to_uppercase().as_str() {
        "TINYINT" | "SMALLINT" | "INTEGER" | "BIGINT" | "HUGEINT" | "UTINYINT" | "USMALLINT"
        | "UINTEGER" | "UBIGINT" | "UHUGEINT" | "NULL" | "\"NULL\"" | "INT" | "INT4" | "INT8"
        | "INT2" => "INTEGER",
        "FLOAT" | "REAL" | "DOUBLE" | "DOUBLE PRECISION" | "FLOAT4" | "FLOAT8" => "FLOAT",
        "DECIMAL" | "NUMERIC" => "NUMERIC",
        "BOOLEAN" | "BOOL" => "BOOLEAN",
        "DATE" => "DATE",
        "TIME" => "TIME",
        "TIMESTAMP" | "TIMESTAMP_S" | "TIMESTAMP_MS" | "TIMESTAMP_NS" | "DATETIME" => "DATETIME",
        "TIMESTAMP WITH TIME ZONE" | "TIMESTAMPTZ" => "TIMESTAMP",
        "BLOB" | "BYTEA" | "VARBINARY" => "BYTES",
        "JSON" => "JSON",
        _ => "STRING",
    }
}

fn struct_fields(fields: &[(String, DuckType)]) -> Vec<Value> {
    fields.iter().map(|(n, t)| to_field(n, t)).collect()
}

pub fn to_field(name: &str, ty: &DuckType) -> Value {
    match ty {
        DuckType::List(e) => match e.as_ref() {
            DuckType::List(_) => json!({"name": name, "type": "STRING", "mode": "REPEATED"}),
            DuckType::Struct(fs) => {
                json!({"name": name, "type": "RECORD", "mode": "REPEATED", "fields": struct_fields(fs)})
            }
            DuckType::Scalar(b) => {
                json!({"name": name, "type": scalar_bq_type(b), "mode": "REPEATED"})
            }
        },
        DuckType::Struct(fs) => {
            json!({"name": name, "type": "RECORD", "mode": "NULLABLE", "fields": struct_fields(fs)})
        }
        DuckType::Scalar(b) => json!({"name": name, "type": scalar_bq_type(b), "mode": "NULLABLE"}),
    }
}

pub struct Column {
    pub ty: DuckType,
    pub field: Value,
}

static _ANONYMOUS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\$col\d+$").expect("static regex"));

fn suffixed(name: &str, taken: &mut HashSet<String>) -> String {
    let mut n = 1;
    loop {
        let candidate = format!("{name}_{n}");
        n += 1;
        if taken.insert(candidate.to_lowercase()) {
            return candidate;
        }
    }
}

fn bigquery_output_names(written: &[String]) -> Vec<String> {
    let mut taken: HashSet<String> = written.iter().map(|n| n.to_lowercase()).collect();
    let mut claimed = HashSet::new();
    written
        .iter()
        .map(|name| {
            if claimed.insert(name.to_lowercase()) {
                return name.clone();
            }
            let s = suffixed(name, &mut taken);
            claimed.insert(s.to_lowercase());
            s
        })
        .collect()
}

pub fn describe(db: &Database, sql: &str) -> Result<Vec<(String, String)>, BqError> {
    let mut st = db.prepare(&format!("DESCRIBE {sql}")).map_err(sql_error)?;
    let rows = st
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(sql_error)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(sql_error)
}

pub fn columns(described: &[(String, String)]) -> Result<Vec<Column>, BqError> {
    let mut named = HashSet::new();
    let mut anon_seen = HashSet::new();
    let mut dup_anon = Vec::new();
    for (name, _) in described {
        if _ANONYMOUS.is_match(name) {
            if !anon_seen.insert(name.to_lowercase()) {
                dup_anon.push(name.clone());
            }
        } else {
            named.insert(name.to_lowercase());
        }
    }
    if !dup_anon.is_empty() {
        return Err(BqError::invalid_query(format!(
            "Duplicate column names in the result are not supported. Found duplicate(s): {}",
            dup_anon.join(", ")
        )));
    }
    let mut anonymous = 0;
    let outputs: Vec<String> = described
        .iter()
        .map(|(name, _)| {
            if !_ANONYMOUS.is_match(name) {
                return name.clone();
            }
            while named.contains(&format!("f{anonymous}_")) {
                anonymous += 1;
            }
            anonymous += 1;
            format!("f{}_", anonymous - 1)
        })
        .collect();
    let names = bigquery_output_names(&outputs);
    Ok(described
        .iter()
        .zip(names)
        .map(|((_, t), name)| {
            let ty = parse_type(t);
            let field = to_field(&name, &ty);
            Column { ty, field }
        })
        .collect())
}

pub fn schema_of(columns: &[Column]) -> Value {
    json!({"fields": columns.iter().map(|c| c.field.clone()).collect::<Vec<_>>()})
}

fn project(c: &Column, col: &str) -> String {
    match &c.ty {
        DuckType::List(e) if matches!(e.as_ref(), DuckType::List(_)) => {
            format!("list_transform({col}, _x -> CAST(to_json(_x) AS VARCHAR))")
        }
        DuckType::Scalar(b) if b.starts_with("MAP") || b.starts_with("UNION") => {
            format!("CAST(to_json({col}) AS VARCHAR)")
        }
        _ => format!("CAST({col} AS {})", meta::duck_type(&c.field)),
    }
}

pub fn trim_sql(sql: &str) -> &str {
    sql.trim().trim_end_matches(';').trim_end()
}

pub fn materialize(
    db: &Database,
    sql: &str,
    ds: &str,
    t: &str,
    columns: &[Column],
) -> Result<usize, BqError> {
    let target = format!("{}.{}", quote_ident(ds), quote_ident(t));
    let defs: Vec<String> = columns
        .iter()
        .map(|c| {
            format!(
                "{} {}",
                quote_ident(c.field["name"].as_str().unwrap_or_default()),
                meta::duck_type(&c.field)
            )
        })
        .collect();
    db.execute_batch(&format!("CREATE TABLE {target} ({});", defs.join(", ")))
        .map_err(sql_error)?;
    if columns.is_empty() {
        return Ok(0);
    }
    let aliases: Vec<String> = (0..columns.len()).map(|i| format!("_c{i}")).collect();
    let projections: Vec<String> = columns
        .iter()
        .zip(&aliases)
        .map(|(c, a)| project(c, a))
        .collect();
    // Aliased by position, so duplicate output names cannot collide.
    db.execute(
        &format!(
            "INSERT INTO {target} SELECT {} FROM ({}) AS _q({})",
            projections.join(", "),
            trim_sql(sql),
            aliases.join(", ")
        ),
        [],
    )
    .map_err(sql_error)
}

static _COLUMN_LIST_MISS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"Column "?(?<column>[^"]+)"? in (?:EXCLUDE|REPLACE) list not found in FROM clause"#,
    )
    .expect("static regex")
});
static _COLUMN_LIST_KIND: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r" in (EXCLUDE|REPLACE) list not found").expect("static regex"));
static _COLUMN_IN_BOTH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"Column "?(?<column>[^"]+)"? cannot occur in both EXCLUDE and REPLACE list"#)
        .expect("static regex")
});
static _UNKNOWN_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"Binder Error: Referenced (?:column|table) "(?<name>[^"]+)" (?:was )?not found"#)
        .expect("static regex")
});

fn query_error_message(message: &str) -> String {
    if let (Some(miss), Some(kind)) = (
        _COLUMN_LIST_MISS.captures(message),
        _COLUMN_LIST_KIND.captures(message),
    ) {
        let clause = if &kind[1] == "EXCLUDE" {
            "EXCEPT"
        } else {
            "REPLACE"
        };
        return format!(
            "Column {} in SELECT * {clause} list does not exist",
            &miss["column"]
        );
    }
    if message.contains("SELECT list is empty after resolving * expressions") {
        return "SELECT .* expands to zero columns after applying EXCEPT".into();
    }
    if let Some(u) = _UNKNOWN_NAME.captures(message)
        && !u["name"].starts_with("_floci_")
    {
        return format!("Unrecognized name: {}", &u["name"]);
    }
    if let Some(both) = _COLUMN_IN_BOTH.captures(message) {
        return format!(
            "Column {} cannot occur in both SELECT * EXCEPT and REPLACE",
            &both["column"]
        );
    }
    message.to_string()
}

pub fn engine_failure(text: &str) -> BqError {
    if text.starts_with("IO Error")
        || text.contains("HTTP Error")
        || text.contains("Connection Error")
    {
        return BqError::unavailable(format!(
            "The BigQuery SQL engine could not read the staged table data: {text}"
        ));
    }
    if text.contains("Out of Memory Error") {
        return BqError::from(anyhow::anyhow!(
            "The BigQuery SQL engine ran out of memory: {text}"
        ));
    }
    BqError::invalid_query(query_error_message(text))
}

pub fn sql_error(e: duckdb::Error) -> BqError {
    engine_failure(&e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_types_and_names_columns() -> Result<(), BqError> {
        let t = parse_type("STRUCT(a INTEGER, \"b c\" VARCHAR[])[]");
        assert_eq!(
            to_field("s", &t),
            json!({"name": "s", "type": "RECORD", "mode": "REPEATED", "fields": [
                {"name": "a", "type": "INTEGER", "mode": "NULLABLE"},
                {"name": "b c", "type": "STRING", "mode": "REPEATED"}]})
        );
        assert_eq!(
            parse_type("TIMESTAMP WITH TIME ZONE"),
            DuckType::Scalar("TIMESTAMP WITH TIME ZONE".into())
        );
        let d = |n: &str| (n.to_string(), "INTEGER".to_string());
        let cols = columns(&[d("$col1"), d("f0_"), d("b"), d("b"), d("b_1")])?;
        let names: Vec<&str> = cols
            .iter()
            .map(|c| c.field["name"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(names, ["f1_", "f0_", "b", "b_2", "b_1"]);
        assert!(columns(&[d("$col1"), d("$col1")]).is_err());
        Ok(())
    }

    #[test]
    fn rewrites_duckdb_errors() {
        assert_eq!(
            query_error_message("Binder Error: Referenced column \"x\" not found in FROM clause!"),
            "Unrecognized name: x"
        );
    }
}
