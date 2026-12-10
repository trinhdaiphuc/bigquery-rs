use super::resources::{live_tables, table_or_404};
use super::translator::{
    self as tr, CaseWhen, QueryParameters, ScriptItem, TErr, TableFieldSchema, TableRef,
};
use super::{BqError, State, blocking};
use super::meta::{Obj, duck_type, quote_ident, quote_literal};
use crate::executor::Database;
use indexmap::IndexSet;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use tracing::debug;

#[derive(Default, Clone)]
pub struct Request {
    pub op: &'static str,
    pub sql: String,
    pub project_id: String,
    pub job_project_id: String,
    pub default_dataset_id: Option<String>,
    pub query_parameters: Vec<Value>,
    pub parameter_mode: Option<String>,
}

// Never call while holding the store lock: the translator reads table metadata through it.
pub async fn call(s: &State, req: &Request) -> Result<Value, BqError> {
    let (s, req) = (s.clone(), req.clone());
    blocking(move || {
        debug!(op = req.op, project = %req.project_id, "translate request");
        let db = s.project(&req.project_id)?;
        let remote = Remote::new(&db, &req.project_id);
        let out = run(&remote, &req);
        if let Some(e) = remote.failure.borrow_mut().take() {
            return Err(e);
        }
        out
    })
    .await
}

fn bq(e: TErr) -> BqError {
    match e.status {
        404 => BqError::not_found(e.message),
        code => BqError::raw(code, "INVALID_ARGUMENT".into(), e.reason.unwrap_or("invalid"), e.message),
    }
}

fn run(remote: &Remote, req: &Request) -> Result<Value, BqError> {
    let dataset = req.default_dataset_id.as_deref();
    let params = || {
        let p: Vec<Obj> = req
            .query_parameters
            .iter()
            .map(|v| v.as_object().cloned().ok_or_else(|| BqError::invalid("query parameter must be an object")))
            .collect::<Result<_, _>>()?;
        Ok::<_, BqError>(QueryParameters::new(p, req.parameter_mode.as_deref()))
    };
    let columns = |r: &TableRef| remote.column_names(r);
    let fields = |r: &TableRef| remote.column_fields(r);
    let statement = || {
        tr::script_final_statement_4(&req.sql, &req.project_id, &req.job_project_id, dataset).map_err(bq)
    };
    let mut out = Obj::new();
    match req.op {
        "classify" => {
            let script = tr::multi_statement_script(&req.sql).map_err(bq)?
                || tr::single_statement_script(&req.sql).map_err(bq)?
                || is_execute_immediate(&req.sql);
            out.insert("script".into(), script.into());
            if script {
                let items = tr::procedural_script(&req.sql).map_err(bq)?.items;
                out.insert("procedural".into(), Value::Array(items_json(&items)));
            } else {
                out.insert("statement".into(), json!(statement()?));
            }
        }
        "statement" => {
            out.insert("statement".into(), json!(statement()?));
        }
        "script" => {
            let p = params()?;
            let none = |_: &str, _: &IndexSet<TableRef>, _: &str| None;
            let t = tr::translate_script_8(
                &req.sql,
                &req.project_id,
                &req.job_project_id,
                dataset,
                &p,
                &columns,
                &fields,
                &none,
            )
            .map_err(bq)?;
            let ddl = stage(remote, &t.tables, t.needs_unicode_case_fold)?;
            out.insert("translation".into(), json!(t));
            out.insert("stage".into(), json!(ddl));
        }
        "translate" => {
            let p = params()?;
            let t = tr::translate_7(&req.sql, &req.project_id, &req.job_project_id, dataset, &p, &columns, &fields)
                .map_err(bq)?;
            let ddl = stage(remote, &t.tables, t.needs_unicode_case_fold)?;
            out.insert("translation".into(), json!(t));
            out.insert("stage".into(), json!(ddl));
        }
        op => return Err(BqError::invalid(format!("unknown translate op {op}"))),
    }
    Ok(Value::Object(out))
}

fn items_json(items: &[ScriptItem]) -> Vec<Value> {
    items
        .iter()
        .map(|item| match item {
            ScriptItem::SqlItem { sql } => json!({"type": "sql", "sql": sql}),
            ScriptItem::IfBlock { condition, when_true, when_false } => json!({
                "type": "if", "condition": condition,
                "whenTrue": items_json(when_true), "whenFalse": items_json(when_false),
            }),
            ScriptItem::BeginBlock { label, items } => {
                json!({"type": "begin", "label": label, "items": items_json(items)})
            }
            ScriptItem::WhileBlock { label, condition, items } => json!({
                "type": "while", "label": label, "condition": condition, "items": items_json(items),
            }),
            ScriptItem::LoopBlock { label, items } => {
                json!({"type": "loop", "label": label, "items": items_json(items)})
            }
            ScriptItem::RepeatBlock { label, condition, items } => json!({
                "type": "repeat", "label": label, "condition": condition, "items": items_json(items),
            }),
            ScriptItem::ForBlock { label, variable, query, items } => json!({
                "type": "for", "label": label, "variable": variable, "query": query,
                "items": items_json(items),
            }),
            ScriptItem::CaseBlock { expression, branches, otherwise } => json!({
                "type": "case",
                "branches": branches.iter().map(|w: &CaseWhen| json!({
                    "condition": tr::case_condition(expression.as_deref(), w),
                    "items": items_json(&w.items),
                })).collect::<Vec<_>>(),
                "otherwise": otherwise.as_deref().map(items_json),
            }),
            ScriptItem::LoopControl { continue_loop, label } => json!({
                "type": if *continue_loop { "continue" } else { "break" }, "label": label,
            }),
        })
        .collect()
}

fn is_execute_immediate(sql: &str) -> bool {
    let s: Vec<char> = sql.chars().collect();
    let mut i = skip_trivia(&s, 0);
    let Some(e) = keyword(&s, i, "EXECUTE") else {
        return false;
    };
    i = skip_trivia(&s, e);
    let Some(e) = keyword(&s, i, "IMMEDIATE") else {
        return false;
    };
    let rest: String = s[skip_trivia(&s, e)..].iter().collect();
    !tr::jtrim(&rest).is_empty()
}

fn skip_trivia(s: &[char], mut i: usize) -> usize {
    let at = |i: usize, p: &str| p.chars().enumerate().all(|(k, c)| s.get(i + k) == Some(&c));
    while i < s.len() {
        if tr::is_whitespace(s[i]) {
            i += 1;
        } else if s[i] == '#' || at(i, "--") {
            while i < s.len() && s[i] != '\n' {
                i += 1;
            }
        } else if at(i, "/*") {
            match (i + 2..s.len()).find(|&j| at(j, "*/")) {
                Some(end) => i = end + 2,
                None => return s.len(),
            }
        } else {
            break;
        }
    }
    i
}

fn keyword(s: &[char], from: usize, kw: &str) -> Option<usize> {
    let end = from + kw.len();
    if end > s.len() || !s[from..end].iter().zip(kw.chars()).all(|(a, b)| a.eq_ignore_ascii_case(&b)) {
        return None;
    }
    if s.get(end).is_some_and(|&c| tr::is_letter_or_digit(c) || c == '_') {
        return None;
    }
    Some(end)
}

// Base tables already live in DuckDB; only views and wildcards need DDL, dependencies first.
fn stage(remote: &Remote, refs: &IndexSet<TableRef>, case_fold: bool) -> Result<Vec<String>, BqError> {
    let mut st = Staging { ddl: Vec::new(), staged: HashSet::new(), fold: case_fold };
    for r in refs {
        st.one(remote, r, &mut IndexSet::new())?;
    }
    if st.fold {
        st.ddl.insert(0, CASE_FOLD_SQL.to_string());
    }
    Ok(st.ddl)
}

static CASE_FOLD_SQL: &str = include_str!("translator/casefold.sql");

struct Staging {
    ddl: Vec<String>,
    staged: HashSet<TableRef>,
    fold: bool,
}

impl Staging {
    fn one(&mut self, remote: &Remote, r: &TableRef, expanding: &mut IndexSet<TableRef>) -> Result<(), BqError> {
        if self.staged.contains(r) {
            return Ok(());
        }
        let (p, d, t) = (remote.project, &r.dataset_id, &r.table_id);
        if !expanding.insert(r.clone()) {
            return Err(BqError::invalid_query(format!("View {p}:{d}.{t} references itself")));
        }
        if let Some(prefix) = t.strip_suffix('*') {
            let mut candidates: Vec<Obj> = remote
                .list_tables(d)?
                .into_iter()
                .filter(|x| table_id(x).starts_with(prefix))
                .collect();
            candidates.sort_by(|a, b| table_id(a).cmp(table_id(b)));
            let kind = |x: &Obj| x.get("type").and_then(Value::as_str).map(str::to_string);
            let is_view = |x: &Obj| {
                kind(x).is_some_and(|k| k.eq_ignore_ascii_case("VIEW") || k.eq_ignore_ascii_case("MATERIALIZED_VIEW"))
            };
            if candidates.iter().any(is_view) {
                return Err(BqError::invalid_query(format!("Wildcard table {d}.{t} matched a view")));
            }
            let matches: Vec<Obj> = candidates
                .into_iter()
                .filter(|x| kind(x).is_none_or(|k| k.eq_ignore_ascii_case("TABLE")))
                .collect();
            if matches.is_empty() {
                return Err(BqError::not_found(format!("Not found: Table {p}:{d}.{t}.")));
            }
            self.ddl.push(wildcard_view(r, &matches)?);
        } else {
            let table = remote.table(d, t)?;
            if let Some(query) = view_query(&table) {
                let fields = |x: &TableRef| remote.column_fields(x);
                let columns = |x: &TableRef| remote.column_names(x);
                let view = tr::translate_7(&query, p, p, Some(d), &QueryParameters::none(), &columns, &fields)
                    .map_err(bq)?;
                if let Some(dup) = view.duplicate_output_names.first() {
                    return Err(BqError::invalid_query(format!(
                        "Duplicate column name '{dup}' in definition of view '{d}.{t}'"
                    )));
                }
                self.fold |= view.needs_unicode_case_fold;
                for dep in &view.tables {
                    self.one(remote, dep, expanding)?;
                }
                self.ddl.push(format!(
                    "CREATE OR REPLACE VIEW {}.{} AS {};",
                    quote_ident(d),
                    quote_ident(t),
                    view.sql
                ));
            }
        }
        self.staged.insert(r.clone());
        expanding.shift_remove(r);
        Ok(())
    }
}

fn table_id(t: &Obj) -> &str {
    t["tableReference"]["tableId"].as_str().unwrap_or_default()
}

fn view_query(t: &Obj) -> Option<String> {
    let def = match t.get("view").filter(|v| !v.is_null()) {
        Some(v) => v,
        None => t.get("materializedView")?,
    };
    def.get("query")?.as_str().map(str::to_string)
}

fn name(f: &Value) -> &str {
    f["name"].as_str().unwrap_or_default()
}

fn mode(f: &Value) -> String {
    f["mode"].as_str().map_or("NULLABLE".into(), str::to_uppercase)
}

fn children(f: &Value) -> &[Value] {
    f["fields"].as_array().map_or(&[], Vec::as_slice)
}

fn by_name(fields: &[Value]) -> HashMap<String, &Value> {
    fields.iter().map(|f| (name(f).to_lowercase(), f)).collect()
}

fn wildcard_view(wildcard: &TableRef, matches: &[Obj]) -> Result<String, BqError> {
    let dataset = quote_ident(&wildcard.dataset_id);
    let mut ddl = format!("CREATE VIEW {dataset}.{} AS ", quote_ident(&wildcard.table_id));
    let prefix_len = wildcard.table_id.chars().count() - 1;
    let created = |t: &Obj| t.get("creationTime").and_then(Value::as_str).and_then(|c| c.parse::<i64>().ok());
    let schema_table = matches
        .iter()
        .max_by(|a, b| {
            (created(a).unwrap_or(i64::MIN), table_id(a)).cmp(&(created(b).unwrap_or(i64::MIN), table_id(b)))
        })
        .expect("wildcard matches are not empty");
    let columns = staging_fields(schema_table);
    let mut aliases = 0;
    for (i, m) in matches.iter().enumerate() {
        if i > 0 {
            ddl.push_str(" UNION ALL ");
        }
        let tid = table_id(m);
        let suffix: String = tid.chars().skip(prefix_len).collect();
        let source_fields = staging_fields(m);
        let sources = by_name(&source_fields);
        ddl.push_str("SELECT ");
        for (c, expected) in columns.iter().enumerate() {
            if c > 0 {
                ddl.push_str(", ");
            }
            match sources.get(&name(expected).to_lowercase()) {
                None => {
                    if mode(expected) != "NULLABLE" {
                        return Err(BqError::invalid_query(format!(
                            "Wildcard table schema mismatch: field {} is missing from {tid}",
                            name(expected)
                        )));
                    }
                    ddl.push_str(&format!("CAST(NULL AS {})", duck_type(expected)));
                }
                Some(source) => {
                    if !compatible(expected, source) {
                        return Err(BqError::invalid_query(format!(
                            "Wildcard table schema mismatch for field {} in {tid}",
                            name(expected)
                        )));
                    }
                    ddl.push_str(&projection(expected, source, &quote_ident(name(source)), &mut aliases));
                }
            }
            ddl.push_str(&format!(" AS {}", quote_ident(name(expected))));
        }
        ddl.push_str(&format!(
            ", {} AS {} FROM {dataset}.{}",
            quote_literal(&suffix),
            quote_ident("_TABLE_SUFFIX"),
            quote_ident(tid)
        ));
    }
    ddl.push(';');
    Ok(ddl)
}

fn projection(expected: &Value, source: &Value, expr: &str, aliases: &mut i32) -> String {
    if !expected["type"].as_str().is_some_and(|t| t.eq_ignore_ascii_case("RECORD")) {
        return expr.to_string();
    }
    if mode(expected) == "REPEATED" {
        let item = format!("_floci_wildcard_item_{aliases}");
        *aliases += 1;
        return format!("list_transform({expr}, {item} -> {})", struct_projection(expected, source, &item, aliases));
    }
    format!("CASE WHEN {expr} IS NULL THEN NULL ELSE {} END", struct_projection(expected, source, expr, aliases))
}

fn struct_projection(expected: &Value, source: &Value, expr: &str, aliases: &mut i32) -> String {
    let sources = by_name(children(source));
    let fields: Vec<String> = children(expected)
        .iter()
        .map(|e| {
            let value = match sources.get(&name(e).to_lowercase()) {
                None => format!("CAST(NULL AS {})", duck_type(e)),
                Some(s) => projection(e, s, &format!("{expr}.{}", quote_ident(name(s))), aliases),
            };
            format!("{} := {value}", quote_ident(name(e)))
        })
        .collect();
    format!("struct_pack({})", fields.join(", "))
}

fn compatible(expected: &Value, actual: &Value) -> bool {
    let ty = |f: &Value| f["type"].as_str().unwrap_or("null").to_uppercase();
    if ty(expected) != ty(actual) || mode(expected) != mode(actual) {
        return false;
    }
    let actuals = by_name(children(actual));
    children(expected).iter().all(|e| match actuals.get(&name(e).to_lowercase()) {
        None => mode(e) == "NULLABLE",
        Some(a) => compatible(e, a),
    })
}

fn staging_fields(table: &Obj) -> Vec<Value> {
    let mut fields = table
        .get("schema")
        .and_then(|s| s["fields"].as_array())
        .cloned()
        .unwrap_or_default();
    let partitioning = table.get("timePartitioning").and_then(Value::as_object);
    if let Some(p) = partitioning.filter(|p| !p.contains_key("field")) {
        let day = match p.get("type") {
            Some(Value::String(t)) => t.eq_ignore_ascii_case("DAY"),
            _ => false,
        };
        if day {
            fields.push(json!({"name": tr::PARTITION_DATE, "type": "DATE"}));
        }
        fields.push(json!({"name": tr::PARTITION_TIME, "type": "TIMESTAMP"}));
    }
    fields
}

struct Remote<'a> {
    db: &'a Database,
    project: &'a str,
    tables: RefCell<HashMap<String, Obj>>,
    // The translator's callbacks cannot fail, so the first store error is kept and returned after it.
    failure: RefCell<Option<BqError>>,
}

impl<'a> Remote<'a> {
    fn new(db: &'a Database, project: &'a str) -> Self {
        Self { db, project, tables: RefCell::default(), failure: RefCell::default() }
    }

    fn table(&self, d: &str, t: &str) -> Result<Obj, BqError> {
        let key = format!("{d}.{t}");
        if let Some(hit) = self.tables.borrow().get(&key) {
            return Ok(hit.clone());
        }
        let table = table_or_404(self.db, self.project, d, t)?;
        self.tables.borrow_mut().insert(key, table.clone());
        Ok(table)
    }

    fn list_tables(&self, d: &str) -> Result<Vec<Obj>, BqError> {
        live_tables(self.db, d)?.iter().map(|t| self.table(d, table_id(t))).collect()
    }

    fn column_fields(&self, r: &TableRef) -> Option<Vec<TableFieldSchema>> {
        let table = match self.table(&r.dataset_id, &r.table_id) {
            Ok(t) => t,
            Err(e) if e.code == 404 => return None,
            Err(e) => return self.fail(e),
        };
        table.get("schema").and_then(|s| s.get("fields")).filter(|f| !f.is_null())?;
        match serde_json::from_value(Value::Array(staging_fields(&table))) {
            Ok(fields) => Some(fields),
            Err(e) => self.fail(BqError::from(anyhow::anyhow!("table {} has an invalid schema: {e}", r.table_id))),
        }
    }

    fn column_names(&self, r: &TableRef) -> Option<IndexSet<String>> {
        let fields = self.column_fields(r)?;
        Some(fields.iter().map(|f| f.name.as_deref().unwrap_or_default().to_lowercase()).collect())
    }

    fn fail<T>(&self, e: BqError) -> Option<T> {
        self.failure.borrow_mut().get_or_insert(e);
        None
    }
}
