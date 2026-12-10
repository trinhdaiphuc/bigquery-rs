use super::super::meta::{Obj, quote_ident};
use super::super::tabledata::{TsFormat, encode_row, fields_of, read_rows};
use super::super::{BqError, State, blocking, engine, store, translate};
use super::{_ANON, Job, Location, Options, Staged, put_anon, run_dml, run_statement, str_field};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::LazyLock;
use tracing::{info, warn};

const _LIMIT: usize = 1000;
const _NAME: &str = r"(`[^`]+`|[A-Za-z_][A-Za-z0-9_]*)";
const _PATH: &str = r"(`[^`]+`|[A-Za-z_][A-Za-z0-9_.\-]*)";

fn re(p: &str) -> Regex {
    Regex::new(p).expect("static regex")
}

static _DECLARE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?is)^DECLARE\s+((?:[A-Za-z_][A-Za-z0-9_]*)(?:\s*,\s*[A-Za-z_][A-Za-z0-9_]*)*)(?:\s+(.*))?$",
    )
});
static _SET: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?is)^SET\s+([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.+)$"));
static _SET_TUPLE: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)^SET\s*\((.*)\)\s*=\s*\((.*)\)$"));
static _AS_STRUCT: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)^\s*SELECT\s+AS\s+STRUCT\s+(.*)$"));
static _EXECUTE: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)^EXECUTE\s+IMMEDIATE\b"));
static _TEMP_TABLE: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?is)^CREATE\s+(OR\s+REPLACE\s+)?TEMP(?:ORARY)?\s+TABLE\s+(IF\s+NOT\s+EXISTS\s+)?(?:_SESSION\.)?{_NAME}"
    ))
});
static _TEMP_FUNCTION: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?is)^CREATE\s+(?:OR\s+REPLACE\s+)?TEMP(?:ORARY)?\s+FUNCTION\s+(?:IF\s+NOT\s+EXISTS\s+)?{_NAME}"
    ))
});
static _DROP: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?is)^DROP\s+TABLE\s+(IF\s+EXISTS\s+)?{_PATH}\s*;?\s*$"
    ))
});
static _TRUNCATE: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r"(?is)^TRUNCATE\s+TABLE\s+{_PATH}\s*;?\s*$")));
static _DML: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?is)^(INSERT|UPDATE|DELETE|MERGE)\s+(?:(?:INTO|FROM)\s+)?{_PATH}"
    ))
});

fn bad(msg: impl Into<String>) -> BqError {
    BqError::invalid_query(msg.into())
}

fn unquote(name: &str) -> String {
    name.trim_matches('`').to_string()
}

fn session_name(path: &str) -> String {
    let p = unquote(path);
    match p.split_once('.') {
        Some((s, rest)) if s.eq_ignore_ascii_case("_SESSION") => rest.to_string(),
        _ => p,
    }
}

#[derive(Clone)]
struct Var {
    ty: String,
    field: Option<Value>,
    cell: Value,
}

impl Var {
    fn literal(&self) -> String {
        match &self.field {
            Some(f) => literal(f, &self.cell),
            None => format!("CAST(NULL AS {})", self.ty),
        }
    }
}

#[derive(Clone)]
struct Temp {
    hidden: String,
    fields: Vec<Value>,
}

enum Flow {
    Next,
    Signal { cont: bool, label: Option<String> },
}

type Step<'a> = Pin<Box<dyn Future<Output = Result<Flow, BqError>> + Send + 'a>>;

struct Ctx {
    s: State,
    p: String,
    dp: String,
    o: Options,
    id: String,
    job: Job,
    loc: Location,
    setup: Vec<(String, String)>,
    vars: HashMap<String, Var>,
    temps: HashMap<String, Temp>,
    last: Option<Value>,
    seq: usize,
}

pub(super) async fn run(
    s: State,
    p: String,
    o: Options,
    items: Vec<Value>,
    job: Job,
    loc: Location,
    dry_run: bool,
) -> Result<Job, BqError> {
    validate(&items, &mut HashMap::new(), 0, true)?;
    if dry_run {
        return Ok(job);
    }
    let id = job.job_id.clone().unwrap_or_default();
    let dp = o.data_project(&p);
    let mut ctx = Ctx {
        s,
        p,
        dp,
        o,
        id,
        job,
        loc,
        setup: Vec::new(),
        vars: HashMap::new(),
        temps: HashMap::new(),
        last: None,
        seq: 0,
    };
    info!(project = %ctx.p, job = %ctx.id, items = items.len(), "script started");
    let outcome = ctx.items(&items).await;
    let published = match &outcome {
        Ok(Flow::Next) => ctx.publish().await,
        _ => Ok(()),
    };
    let cleanup = ctx.cleanup().await;
    let flow = outcome?;
    published?;
    cleanup?;
    if let Flow::Signal { cont, label } = flow {
        return Err(bad(match (label, cont) {
            (Some(l), _) => {
                format!("Loop control label {l} does not name an enclosing block or loop.")
            }
            (None, true) => "CONTINUE is only allowed inside of a loop body".into(),
            (None, false) => "BREAK without label is only allowed inside of a loop body".into(),
        }));
    }
    ctx.finish()
}

fn validate(
    items: &[Value],
    labels: &mut HashMap<String, bool>,
    depth: usize,
    declare: bool,
) -> Result<(), BqError> {
    let mut seen = false;
    for item in items {
        let ty = str_field(item, "type").unwrap_or_default();
        if ty == "sql" {
            if _DECLARE.is_match(str_field(item, "sql").unwrap_or_default().trim()) {
                if !declare {
                    return Err(bad(
                        "Variable declarations are allowed only at the start of a script or BEGIN block.",
                    ));
                }
                if seen {
                    return Err(bad(
                        "Variable declarations must appear at the start of a block.",
                    ));
                }
                continue;
            }
            seen = true;
            continue;
        }
        seen = true;
        match ty {
            "break" | "continue" => {
                let cont = ty == "continue";
                match str_field(item, "label") {
                    None if depth == 0 => {
                        return Err(bad(if cont {
                            "CONTINUE is only allowed inside of a loop body"
                        } else {
                            "BREAK without label is only allowed inside of a loop body"
                        }));
                    }
                    None => {}
                    Some(l) => match labels.get(&l.to_lowercase()) {
                        None => {
                            return Err(bad(format!(
                                "Loop control label {l} does not name an enclosing block or loop."
                            )));
                        }
                        Some(false) if cont => {
                            return Err(bad("CONTINUE cannot target a block label."));
                        }
                        _ => {}
                    },
                }
            }
            "if" => {
                validate(arr(item, "whenTrue"), labels, depth, false)?;
                validate(arr(item, "whenFalse"), labels, depth, false)?;
            }
            "case" => {
                for b in arr(item, "branches") {
                    validate(arr(b, "items"), labels, depth, false)?;
                }
                validate(arr(item, "otherwise"), labels, depth, false)?;
            }
            _ => {
                let lp = ty != "begin";
                let label = str_field(item, "label").map(str::to_lowercase);
                if let Some(l) = &label {
                    if labels.contains_key(l) {
                        return Err(bad(format!(
                            "Label {} is already used in an enclosing block or loop.",
                            str_field(item, "label").unwrap_or_default()
                        )));
                    }
                    labels.insert(l.clone(), lp);
                }
                let r = validate(arr(item, "items"), labels, depth + usize::from(lp), !lp);
                if let Some(l) = &label {
                    labels.remove(l);
                }
                r?;
            }
        }
    }
    Ok(())
}

fn arr<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn handles(cont: bool, label: &Option<String>, own: Option<&str>) -> Option<bool> {
    match label {
        None => Some(cont),
        Some(l) if own.is_some_and(|o| o.eq_ignore_ascii_case(l)) => Some(cont),
        _ => None,
    }
}

impl Ctx {
    fn prefix(&self) -> String {
        self.setup.iter().map(|(_, s)| format!("{s};\n")).collect()
    }

    fn prepend(&self, sql: &str) -> String {
        format!("{}{sql}", self.prefix())
    }

    fn items<'a>(&'a mut self, items: &'a [Value]) -> Step<'a> {
        Box::pin(async move {
            for item in items {
                if let flow @ Flow::Signal { .. } = self.item(item).await? {
                    return Ok(flow);
                }
            }
            Ok(Flow::Next)
        })
    }

    fn item<'a>(&'a mut self, item: &'a Value) -> Step<'a> {
        Box::pin(async move {
            let label = str_field(item, "label");
            match str_field(item, "type").unwrap_or_default() {
                "sql" => {
                    self.leaf(str_field(item, "sql").unwrap_or_default().trim())
                        .await?;
                    Ok(Flow::Next)
                }
                "break" | "continue" => Ok(Flow::Signal {
                    cont: str_field(item, "type") == Some("continue"),
                    label: label.map(str::to_string),
                }),
                "if" => {
                    let branch = if self
                        .condition(str_field(item, "condition").unwrap_or_default())
                        .await?
                    {
                        "whenTrue"
                    } else {
                        "whenFalse"
                    };
                    self.items(arr(item, branch)).await
                }
                "case" => {
                    for b in arr(item, "branches") {
                        if self
                            .condition(str_field(b, "condition").unwrap_or_default())
                            .await?
                        {
                            return self.items(arr(b, "items")).await;
                        }
                    }
                    self.items(arr(item, "otherwise")).await
                }
                "begin" => {
                    let before: HashSet<String> = self.vars.keys().cloned().collect();
                    let r = self.items(arr(item, "items")).await;
                    self.vars.retain(|k, _| before.contains(k));
                    match r? {
                        Flow::Signal {
                            cont: false,
                            label: Some(l),
                        } if label.is_some_and(|o| o.eq_ignore_ascii_case(&l)) => Ok(Flow::Next),
                        flow => Ok(flow),
                    }
                }
                "while" | "loop" | "repeat" => self.repeat(item).await,
                "for" => self.for_each(item).await,
                other => Err(bad(format!("Unsupported script item {other}"))),
            }
        })
    }

    async fn repeat(&mut self, item: &Value) -> Result<Flow, BqError> {
        let ty = str_field(item, "type").unwrap_or_default();
        let label = str_field(item, "label");
        let cond = str_field(item, "condition");
        for _ in 0.._LIMIT {
            if ty == "while" && !self.condition(cond.unwrap_or_default()).await? {
                return Ok(Flow::Next);
            }
            if let Flow::Signal { cont, label: l } = self.items(arr(item, "items")).await? {
                match handles(cont, &l, label) {
                    None => return Ok(Flow::Signal { cont, label: l }),
                    Some(false) => return Ok(Flow::Next),
                    Some(true) => {}
                }
            }
            if ty == "repeat" && self.condition(cond.unwrap_or_default()).await? {
                return Ok(Flow::Next);
            }
        }
        Err(bad(if ty == "while" {
            "WHILE loop exceeded the floci BigQuery emulator iteration limit of 1000."
        } else {
            "Loop exceeded the floci BigQuery emulator iteration limit of 1000."
        }))
    }

    async fn for_each(&mut self, item: &Value) -> Result<Flow, BqError> {
        let var = str_field(item, "variable").unwrap_or_default();
        let key = var.to_lowercase();
        if self.vars.contains_key(&key) {
            return Err(bad(format!(
                "FOR loop variable {var} conflicts with a variable in the current scope."
            )));
        }
        let q = self
            .expand(str_field(item, "query").unwrap_or_default())
            .await?;
        let (fields, rows) = self.query(&q, None).await?;
        self.last = None;
        let field = json!({"name": var, "type": "RECORD", "mode": "NULLABLE", "fields": fields});
        let ty = type_text(&field);
        let label = str_field(item, "label");
        let mut out = Flow::Next;
        for row in rows.iter().take(_LIMIT) {
            self.vars.insert(
                key.clone(),
                Var {
                    ty: ty.clone(),
                    field: Some(field.clone()),
                    cell: row.clone(),
                },
            );
            if let Flow::Signal { cont, label: l } = self.items(arr(item, "items")).await? {
                match handles(cont, &l, label) {
                    None => {
                        out = Flow::Signal { cont, label: l };
                        break;
                    }
                    Some(false) => break,
                    Some(true) => {}
                }
            }
        }
        self.vars.remove(&key);
        if rows.len() > _LIMIT {
            return Err(bad(
                "FOR loop exceeded the floci BigQuery emulator iteration limit of 1000.",
            ));
        }
        Ok(out)
    }

    async fn condition(&mut self, cond: &str) -> Result<bool, BqError> {
        let e = self.expand(cond).await?;
        let (fields, rows) = self
            .query(&format!("SELECT {e} AS _floci_condition"), None)
            .await?;
        if fields.len() != 1 || fields[0]["type"] != "BOOLEAN" {
            return Err(bad(format!(
                "Query error: Cannot coerce expression {} to type BOOL",
                cond.trim()
            )));
        }
        Ok(rows.first().is_some_and(|r| r["f"][0]["v"] == "true"))
    }

    async fn leaf(&mut self, sql: &str) -> Result<(), BqError> {
        if self.variable_statement(sql).await? {
            return Ok(());
        }
        self.job.num_dml_affected_rows = None;
        self.job.dml_stats = None;
        self.job.ddl_operation_performed = None;
        self.job.ddl_target_table = None;
        self.job.ddl_target_dataset = None;
        if _EXECUTE.is_match(sql) {
            return Err(bad(
                "EXECUTE IMMEDIATE is not supported by the floci BigQuery emulator yet.",
            ));
        }
        let sql = self.expand(sql).await?;
        if let Some(c) = _TEMP_TABLE.captures(&sql) {
            let name = unquote(&c[3]);
            return self
                .create_temp(&sql, &name, c.get(1).is_some(), c.get(2).is_some())
                .await;
        }
        if let Some(c) = _TRUNCATE.captures(&sql)
            && let Some(t) = self.temps.get(&session_name(&c[1]).to_lowercase()).cloned()
        {
            self.last = None;
            return self
                .on_dp(move |db| {
                    db.execute_batch(&format!("DELETE FROM {};", hidden(&t.hidden)))
                        .map_err(engine::sql_error)
                })
                .await;
        }
        if let Some(c) = _DML.captures(&sql)
            && let Some(t) = self.temps.get(&session_name(&c[2]).to_lowercase()).cloned()
        {
            return self
                .temp_dml(&sql, c[1].to_uppercase(), &session_name(&c[2]), t)
                .await;
        }
        if let Some(c) = _TEMP_FUNCTION.captures(&sql) {
            let key = format!("function:{}", unquote(&c[1]).to_lowercase());
            self.setup.retain(|(k, _)| *k != key);
            self.setup.push((key, sql.clone()));
            self.last = None;
            return Ok(());
        }
        if let Some(c) = _DROP.captures(&sql) {
            let name = session_name(&c[2]).to_lowercase();
            if let Some(t) = self.temps.remove(&name) {
                self.setup.retain(|(k, _)| *k != format!("table:{name}"));
                self.last = None;
                return self
                    .on_dp(move |db| Ok(store::drop_table(db, _ANON, &t.hidden)?))
                    .await;
            }
            if unquote(&c[2]).to_uppercase().starts_with("_SESSION.") && c.get(1).is_none() {
                return Err(BqError::not_found(format!(
                    "Not found: Table {}:{}",
                    self.dp,
                    unquote(&c[2])
                )));
            }
        }
        let classified = translate::call(&self.s, &self.o.request(
            "statement",
            &sql,
            &self.p,
            self.o.params.clone(),
        ))
        .await?;
        let statement = classified["statement"].clone();
        if str_field(&statement, "kind") == Some("QUERY") {
            let full = sql.clone();
            let (fields, _) = self.query(&full, Some("last")).await?;
            self.last = Some(json!({"fields": fields}));
            return Ok(());
        }
        self.last = None;
        let mut o = self.o.clone();
        o.sql = self.prepend(&sql);
        let job = std::mem::take(&mut self.job);
        let (job, loc) = run_statement(
            self.s.clone(),
            self.p.clone(),
            o,
            statement,
            self.prefix(),
            job,
            self.loc.clone(),
            false,
            true,
        )
        .await?;
        self.job = job;
        self.loc = loc;
        Ok(())
    }

    async fn variable_statement(&mut self, sql: &str) -> Result<bool, BqError> {
        if let Some(c) = _DECLARE.captures(sql) {
            let names: Vec<String> = c[1].split(',').map(|n| n.trim().to_string()).collect();
            let rest = c.get(2).map_or("", |m| m.as_str()).trim();
            let (ty, default) = match top_level_keyword(rest, "DEFAULT") {
                Some(i) => (rest[..i].trim(), Some(rest[i + 7..].trim())),
                None => (rest, None),
            };
            let ty = (!ty.is_empty()).then(|| ty.to_string());
            if ty.is_none() && default.is_none() {
                return Err(bad(
                    "A variable declaration without a type requires a DEFAULT expression.",
                ));
            }
            for n in &names {
                if self.vars.contains_key(&n.to_lowercase()) {
                    return Err(bad(format!("Variable {n} has already been declared.")));
                }
            }
            let var = match (ty, default) {
                (Some(ty), None) => Var {
                    ty,
                    field: None,
                    cell: Value::Null,
                },
                (ty, Some(d)) => self.eval(d, ty.as_deref()).await?,
                (None, None) => {
                    return Err(bad(
                        "A variable declaration without a type requires a DEFAULT expression.",
                    ));
                }
            };
            for n in names {
                self.vars.insert(n.to_lowercase(), var.clone());
            }
            return Ok(true);
        }
        if let Some(c) = _SET_TUPLE.captures(sql) {
            let names: Vec<String> = split_top(&c[1])
                .into_iter()
                .map(|n| n.trim().to_string())
                .collect();
            let exprs = match _AS_STRUCT.captures(&c[2]) {
                Some(s) if names.len() == 1 => vec![format!("(SELECT {})", &s[1])],
                _ => split_top(&c[2]),
            };
            if names.is_empty() || names.len() != exprs.len() {
                return Err(bad(
                    "SET tuple assignment must have matching variable and expression counts.",
                ));
            }
            let mut assigned = Vec::new();
            for (n, e) in names.iter().zip(&exprs) {
                let ty = self.declared(n)?;
                assigned.push((n.to_lowercase(), self.eval(e, Some(&ty)).await?));
            }
            self.vars.extend(assigned);
            return Ok(true);
        }
        if let Some(c) = _SET.captures(sql) {
            let ty = self.declared(&c[1])?;
            let v = self.eval(&c[2], Some(&ty)).await?;
            self.vars.insert(c[1].to_lowercase(), v);
            return Ok(true);
        }
        Ok(false)
    }

    fn declared(&self, name: &str) -> Result<String, BqError> {
        self.vars
            .get(&name.to_lowercase())
            .map(|v| v.ty.clone())
            .ok_or_else(|| bad(format!("Undeclared variable: {name}")))
    }

    async fn eval(&mut self, expr: &str, ty: Option<&str>) -> Result<Var, BqError> {
        let e = self.expand(expr.trim()).await?;
        let sql = match ty {
            Some(t) => format!("SELECT CAST(({e}) AS {t}) AS v"),
            None => format!("SELECT ({e}) AS v"),
        };
        let (fields, rows) = self.query(&sql, None).await.map_err(|e| {
            if e.message.contains("Overflow in") && e.message.contains("INT64") {
                bad("Query error: Integer Overflow")
            } else {
                e
            }
        })?;
        let field = fields
            .first()
            .cloned()
            .ok_or_else(|| bad(format!("Cannot evaluate {expr}")))?;
        let cell = rows.first().map_or(Value::Null, |r| r["f"][0]["v"].clone());
        Ok(Var {
            ty: ty.map_or_else(|| type_text(&field), str::to_string),
            field: Some(field),
            cell,
        })
    }

    async fn on_dp<T: Send + 'static>(
        &self,
        f: impl FnOnce(&crate::executor::Database) -> Result<T, BqError> + Send + 'static,
    ) -> Result<T, BqError> {
        let (s, dp) = (self.s.clone(), self.dp.clone());
        blocking(move || f(&*s.project(&dp)?)).await
    }

    fn hidden_name(&mut self, what: &str) -> String {
        self.seq += 1;
        format!("s_{}_{}_{}", self.id, self.seq, what)
    }

    async fn query(
        &mut self,
        sql: &str,
        keep: Option<&str>,
    ) -> Result<(Vec<Value>, Vec<Value>), BqError> {
        let tr = translate::call(&self.s, &self.o.request(
            "script",
            &self.prepend(sql),
            &self.p,
            self.o.params.clone(),
        ))
        .await?;
        let t = match keep {
            Some(k) => format!("s_{}_{k}", self.id),
            None => self.hidden_name("q"),
        };
        let keep = keep.is_some();
        self.on_dp(move |db| {
            let staged = Staged::new(db, &tr)?;
            let columns = engine::columns(&engine::describe(db, &staged.sql)?)?;
            store::create_schema(db, _ANON)?;
            db.execute_batch(&format!("DROP TABLE IF EXISTS {};", hidden(&t)))
                .map_err(engine::sql_error)?;
            engine::materialize(db, &staged.sql, _ANON, &t, &columns)?;
            drop(staged);
            let fields: Vec<Value> = columns.iter().map(|c| c.field.clone()).collect();
            let rows = read_rows(db, _ANON, &t, &fields)?;
            if !keep {
                db.execute_batch(&format!("DROP TABLE IF EXISTS {};", hidden(&t)))
                    .map_err(engine::sql_error)?;
            }
            let encoded = rows
                .iter()
                .map(|r| encode_row(&fields, r, TsFormat::Int64))
                .collect();
            Ok((fields, encoded))
        })
        .await
    }

    async fn create_temp(
        &mut self,
        sql: &str,
        name: &str,
        replace: bool,
        if_not_exists: bool,
    ) -> Result<(), BqError> {
        let key = name.to_lowercase();
        self.last = None;
        if let Some(old) = self.temps.get(&key).cloned() {
            if if_not_exists {
                return Ok(());
            }
            if !replace {
                return Err(BqError::duplicate(format!(
                    "Already Exists: Table {}:_SESSION.{name}",
                    self.dp
                )));
            }
            self.temps.remove(&key);
            self.setup.retain(|(k, _)| *k != format!("table:{key}"));
            self.on_dp(move |db| Ok(store::drop_table(db, _ANON, &old.hidden)?))
                .await?;
        }
        let script = self.prepend(&format!("{sql};\nSELECT * FROM `{name}`"));
        let tr = translate::call(&self.s, &self.o.request(
            "script",
            &script,
            &self.p,
            self.o.params.clone(),
        ))
        .await?;
        let t = self.hidden_name(&key);
        let (t2, dp) = (t.clone(), self.dp.clone());
        let fields = self
            .on_dp(move |db| {
                let staged = Staged::new(db, &tr)?;
                let columns = engine::columns(&engine::describe(db, &staged.sql)?)?;
                store::create_schema(db, _ANON)?;
                engine::materialize(db, &staged.sql, _ANON, &t2, &columns)?;
                drop(staged);
                let fields: Vec<Value> = columns.iter().map(|c| c.field.clone()).collect();
                let mut body = Obj::new();
                body.insert("kind".into(), "bigquery#table".into());
                body.insert("id".into(), format!("{dp}:{_ANON}.{t2}").into());
                body.insert(
                    "tableReference".into(),
                    json!({"projectId": dp, "datasetId": _ANON, "tableId": t2}),
                );
                body.insert("schema".into(), json!({"fields": fields}));
                body.insert("type".into(), "TABLE".into());
                store::put_table(db, _ANON, &t2, &body)?;
                Ok(fields)
            })
            .await?;
        self.setup.push((
            format!("table:{key}"),
            format!(
                "CREATE TEMP TABLE `{name}` AS SELECT * FROM `{}.{_ANON}.{t}`",
                self.dp
            ),
        ));
        self.temps.insert(key, Temp { hidden: t, fields });
        Ok(())
    }

    async fn temp_dml(
        &mut self,
        sql: &str,
        kind: String,
        name: &str,
        t: Temp,
    ) -> Result<(), BqError> {
        self.last = None;
        let tr = translate::call(&self.s, &self.o.request(
            "script",
            &self.prepend(sql),
            &self.p,
            self.o.params.clone(),
        ))
        .await?;
        let name = name.to_string();
        self.on_dp(move |db| {
            let staged = Staged::new(db, &tr)?;
            run_dml(db, &kind, &staged.sql)?;
            db.execute_batch(&format!(
                "DELETE FROM {h}; INSERT INTO {h} SELECT * FROM temp.{};",
                quote_ident(&name),
                h = hidden(&t.hidden)
            ))
            .map_err(engine::sql_error)?;
            Ok(())
        })
        .await
    }

    async fn expand(&self, sql: &str) -> Result<String, BqError> {
        if self.vars.is_empty() {
            return Ok(sql.to_string());
        }
        let toks = tokens(sql);
        let (scope, parent) = scopes(sql, &toks);
        let mut shadow: Vec<(String, usize)> = Vec::new();
        if let Some(c) = _TEMP_FUNCTION.captures(sql) {
            shadow.extend(
                function_params(&sql[c.get(0).map_or(0, |m| m.end())..])
                    .into_iter()
                    .map(|p| (p, 0)),
            );
        }
        let mut lookups = Vec::new();
        for (r, at) in table_refs(sql, &toks) {
            match self
                .temps
                .get(&r.last().cloned().unwrap_or_default().to_lowercase())
            {
                Some(t) if r.len() == 1 => shadow.extend(
                    t.fields
                        .iter()
                        .filter_map(|f| f["name"].as_str())
                        .map(|n| (n.to_lowercase(), scope[at])),
                ),
                _ => lookups.push((r, scope[at])),
            }
        }
        if !lookups.is_empty() {
            let default = self.o.default_dataset.clone();
            let found = self
                .on_dp(move |db| {
                    let mut names = Vec::new();
                    for (r, sc) in lookups {
                        let (d, t) = match r.as_slice() {
                            [t] => match &default {
                                Some(d) => (d.clone(), t.clone()),
                                None => continue,
                            },
                            [.., d, t] => (d.clone(), t.clone()),
                            [] => continue,
                        };
                        if let Some(table) = store::get_table(db, &d, &t)? {
                            names.extend(
                                fields_of(&table)
                                    .iter()
                                    .filter_map(|f| f["name"].as_str())
                                    .map(|n| (n.to_lowercase(), sc)),
                            );
                        }
                    }
                    Ok(names)
                })
                .await?;
            shadow.extend(found);
        }
        let hides = |name: &str, i: usize| {
            shadow.iter().any(|(n, owner)| {
                if n != name {
                    return false;
                }
                let mut at = scope[i];
                loop {
                    if at == *owner {
                        return true;
                    }
                    if at == 0 {
                        return false;
                    }
                    at = parent[at];
                }
            })
        };
        Ok(substitute(sql, &toks, &self.vars, &hides))
    }

    async fn cleanup(&mut self) -> Result<(), BqError> {
        let id = self.id.clone();
        self.on_dp(move |db| {
            let mut st = db
                .prepare("SELECT id FROM __floci.tables WHERE ds = ? AND starts_with(id, ?)")
                .map_err(engine::sql_error)?;
            let ids = st
                .query_map([_ANON, &format!("s_{id}_")], |r| r.get::<_, String>(0))
                .map_err(engine::sql_error)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(engine::sql_error)?;
            for t in ids {
                store::drop_table(db, _ANON, &t)?;
            }
            db.execute_batch(&format!(
                "DROP TABLE IF EXISTS {};",
                hidden(&format!("s_{id}_last"))
            ))
            .map_err(engine::sql_error)?;
            Ok(())
        })
        .await
        .inspect_err(|e| warn!(job = %self.id, error = ?e, "script cleanup failed"))
    }

    async fn publish(&mut self) -> Result<(), BqError> {
        let Some(schema) = self.last.take() else {
            return Ok(());
        };
        let src = format!(
            "{}.{}",
            quote_ident(&self.dp),
            hidden(&format!("s_{}_last", self.id))
        );
        let t = format!("anon_{}", self.id);
        let (s, p, t2, sch) = (self.s.clone(), self.p.clone(), t.clone(), schema.clone());
        blocking(move || {
            let db = s.project(&p)?;
            store::create_schema(&db, _ANON)?;
            db.execute_batch(&format!(
                "DROP TABLE IF EXISTS {d}; CREATE TABLE {d} AS SELECT * FROM {src};",
                d = hidden(&t2)
            ))
            .map_err(engine::sql_error)?;
            put_anon(&db, &p, &t2, sch)
        })
        .await?;
        self.job.schema = Some(schema);
        self.job.destination_dataset_id = Some(_ANON.into());
        self.job.destination_table_id = Some(t);
        Ok(())
    }

    fn finish(mut self) -> Result<Job, BqError> {
        self.job.statement_type = Some("SCRIPT".into());
        self.job.num_dml_affected_rows = None;
        self.job.dml_stats = None;
        self.job.location = self.loc.resolved();
        info!(project = %self.p, job = %self.id, result = self.job.schema.is_some(), "script done");
        Ok(self.job)
    }
}

fn hidden(t: &str) -> String {
    format!("{}.{}", quote_ident(_ANON), quote_ident(t))
}

fn type_text(f: &Value) -> String {
    let base = match f["type"].as_str().unwrap_or("STRING") {
        "INTEGER" => "INT64".to_string(),
        "FLOAT" => "FLOAT64".to_string(),
        "BOOLEAN" => "BOOL".to_string(),
        "RECORD" | "STRUCT" => format!(
            "STRUCT<{}>",
            arr(f, "fields")
                .iter()
                .map(|c| format!(
                    "`{}` {}",
                    c["name"].as_str().unwrap_or_default(),
                    type_text(c)
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        t => t.to_string(),
    };
    if f["mode"] == "REPEATED" {
        format!("ARRAY<{base}>")
    } else {
        base
    }
}

fn bq_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

fn literal(f: &Value, v: &Value) -> String {
    if f["mode"] != "REPEATED" {
        return scalar_literal(f, v);
    }
    let mut elem = f.clone();
    elem["mode"] = "NULLABLE".into();
    let items: Vec<String> = v
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| scalar_literal(&elem, &e["v"]))
        .collect();
    format!("{}[{}]", type_text(f), items.join(", "))
}

fn scalar_literal(f: &Value, v: &Value) -> String {
    let ty = f["type"].as_str().unwrap_or("STRING");
    if v.is_null() {
        return format!("CAST(NULL AS {})", type_text(f));
    }
    let s = v.as_str().unwrap_or_default();
    match ty {
        "INTEGER" | "INT64" => format!("CAST({} AS INT64)", bq_string(s)),
        "FLOAT" | "FLOAT64" => format!("CAST({} AS FLOAT64)", bq_string(s)),
        "BOOLEAN" | "BOOL" => s.to_uppercase(),
        "STRING" => bq_string(s),
        "BYTES" => format!("FROM_BASE64({})", bq_string(s)),
        "TIMESTAMP" => format!("TIMESTAMP_MICROS({s})"),
        "NUMERIC" | "BIGNUMERIC" | "DATE" | "DATETIME" | "TIME" | "JSON" => {
            format!("{ty} {}", bq_string(s))
        }
        "RECORD" | "STRUCT" => format!(
            "{}({})",
            type_text(&json!({"type": "RECORD", "fields": f["fields"]})),
            arr(f, "fields")
                .iter()
                .enumerate()
                .map(|(i, c)| literal(c, &v["f"][i]["v"]))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => format!("CAST({} AS {other})", bq_string(s)),
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tk {
    Ident,
    Quoted,
    Str,
    Num,
    Punct,
    Space,
}

fn tokens(sql: &str) -> Vec<(Tk, usize, usize)> {
    let b = sql.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let c = b[i];
        let kind = if c.is_ascii_whitespace() {
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            Tk::Space
        } else if c == b'#' || (c == b'-' && b.get(i + 1) == Some(&b'-')) {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            Tk::Space
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            i = sql[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
            Tk::Space
        } else if c == b'`' {
            i += 1;
            while i < b.len() && b[i] != b'`' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i = (i + 1).min(b.len());
            Tk::Quoted
        } else if c == b'\'' || c == b'"' {
            i = string_end(b, i, false);
            Tk::Str
        } else if c.is_ascii_alphabetic() || c == b'_' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let word = &sql[start..i];
            if word.len() <= 2
                && word.bytes().all(|x| matches!(x, b'r' | b'R' | b'b' | b'B'))
                && matches!(b.get(i), Some(b'\'' | b'"'))
            {
                i = string_end(b, i, word.bytes().any(|x| x == b'r' || x == b'R'));
                Tk::Str
            } else {
                Tk::Ident
            }
        } else if c.is_ascii_digit() {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.' || b[i] == b'_') {
                i += 1;
            }
            Tk::Num
        } else {
            i += sql[i..].chars().next().map_or(1, char::len_utf8);
            Tk::Punct
        };
        out.push((kind, start, i));
    }
    out
}

pub(super) fn quote_dashed(sql: &str) -> String {
    let toks = tokens(sql);
    let sig: Vec<_> = toks.iter().copied().filter(|t| t.0 != Tk::Space).collect();
    let mut out = String::with_capacity(sql.len() + 8);
    let mut last = 0;
    for (k, t) in sig.iter().enumerate() {
        if t.0 != Tk::Ident || k == 0 || !is_kw(sql, sig.get(k - 1), &["FROM", "JOIN"]) {
            continue;
        }
        let mut end = k;
        while sig
            .get(end + 1)
            .is_some_and(|p| p.0 == Tk::Punct && &sql[p.1..p.2] == "-" && p.1 == sig[end].2)
            && sig
                .get(end + 2)
                .is_some_and(|n| matches!(n.0, Tk::Ident | Tk::Num) && n.1 == sig[end + 1].2)
        {
            end += 2;
        }
        let tail = sig[end];
        let (stop, dotted) = match sql[tail.1..tail.2].find('.') {
            Some(dot) if tail.0 == Tk::Num => (tail.1 + dot, true),
            _ => (
                tail.2,
                sig.get(end + 1).is_some_and(|d| &sql[d.1..d.2] == "."),
            ),
        };
        if end > k && dotted {
            out.push_str(&sql[last..t.1]);
            out.push('`');
            out.push_str(&sql[t.1..stop]);
            out.push('`');
            last = stop;
        }
    }
    out.push_str(&sql[last..]);
    out
}

fn string_end(b: &[u8], start: usize, raw: bool) -> usize {
    let q = b[start];
    let triple = b.get(start + 1) == Some(&q) && b.get(start + 2) == Some(&q);
    let mut i = start + if triple { 3 } else { 1 };
    while i < b.len() {
        if b[i] == b'\\' && !raw {
            i += 2;
            continue;
        }
        if b[i] == q && (!triple || (b.get(i + 1) == Some(&q) && b.get(i + 2) == Some(&q))) {
            return i + if triple { 3 } else { 1 };
        }
        i += 1;
    }
    b.len()
}

fn top_level_keyword(sql: &str, kw: &str) -> Option<usize> {
    let mut depth = 0i32;
    for (k, s, e) in tokens(sql) {
        let t = &sql[s..e];
        match k {
            Tk::Punct if matches!(t, "(" | "[" | "<") => depth += 1,
            Tk::Punct if matches!(t, ")" | "]" | ">") => depth -= 1,
            Tk::Ident if depth == 0 && t.eq_ignore_ascii_case(kw) => return Some(s),
            _ => {}
        }
    }
    None
}

fn split_top(sql: &str) -> Vec<String> {
    let mut depth = 0i32;
    let mut out = Vec::new();
    let mut from = 0;
    for (k, s, e) in tokens(sql) {
        let t = &sql[s..e];
        match k {
            Tk::Punct if matches!(t, "(" | "[") => depth += 1,
            Tk::Punct if matches!(t, ")" | "]") => depth -= 1,
            Tk::Punct if depth == 0 && t == "," => {
                out.push(sql[from..s].trim().to_string());
                from = e;
            }
            _ => {}
        }
    }
    out.push(sql[from..].trim().to_string());
    out
}

fn word(sql: &str, t: (Tk, usize, usize)) -> String {
    let s = &sql[t.1..t.2];
    if t.0 == Tk::Quoted {
        s.trim_matches('`').to_string()
    } else {
        s.to_string()
    }
}

fn is_kw(sql: &str, t: Option<&(Tk, usize, usize)>, kws: &[&str]) -> bool {
    t.is_some_and(|t| t.0 == Tk::Ident && kws.iter().any(|k| sql[t.1..t.2].eq_ignore_ascii_case(k)))
}

fn table_refs(sql: &str, toks: &[(Tk, usize, usize)]) -> Vec<(Vec<String>, usize)> {
    let sig: Vec<_> = toks.iter().copied().filter(|t| t.0 != Tk::Space).collect();
    let merge = is_kw(sql, sig.first(), &["MERGE"]);
    let mut out = Vec::new();
    for (i, t) in sig.iter().enumerate() {
        let is_ref = is_kw(sql, Some(t), &["FROM", "JOIN", "UPDATE", "USING"])
            || (merge && is_kw(sql, Some(t), &["INTO", "MERGE"]));
        if !is_ref {
            continue;
        }
        let mut path = Vec::new();
        let mut j = i + 1;
        while let Some(n) = sig.get(j) {
            if !matches!(n.0, Tk::Ident | Tk::Quoted) || is_kw(sql, Some(n), &["INTO"]) {
                break;
            }
            path.extend(word(sql, *n).split('.').map(str::to_string));
            if sig.get(j + 1).is_some_and(|d| {
                &sql[d.1..d.2] == "." && sig.get(j + 2).is_some_and(|x| x.0 != Tk::Punct)
            }) {
                j += 2;
            } else {
                break;
            }
        }
        if !path.is_empty() && !sig.get(j + 1).is_some_and(|n| &sql[n.1..n.2] == "(") {
            out.push((path, i));
        }
    }
    out
}

fn scopes(sql: &str, toks: &[(Tk, usize, usize)]) -> (Vec<usize>, Vec<usize>) {
    let sig: Vec<_> = toks.iter().copied().filter(|t| t.0 != Tk::Space).collect();
    let mut parent = vec![0];
    let mut stack: Vec<Option<usize>> = Vec::new();
    let mut cur = 0;
    let mut out = Vec::with_capacity(sig.len());
    for (i, t) in sig.iter().enumerate() {
        match &sql[t.1..t.2] {
            "(" => {
                out.push(cur);
                if is_kw(sql, sig.get(i + 1), &["SELECT", "WITH"]) {
                    stack.push(Some(cur));
                    parent.push(cur);
                    cur = parent.len() - 1;
                } else {
                    stack.push(None);
                }
            }
            ")" => {
                if let Some(Some(p)) = stack.pop() {
                    cur = p;
                }
                out.push(cur);
            }
            _ => out.push(cur),
        }
    }
    (out, parent)
}

fn function_params(rest: &str) -> Vec<String> {
    let Some(open) = rest.find('(') else {
        return Vec::new();
    };
    let mut depth = 0;
    let mut close = rest.len();
    for (i, ch) in rest[open..].char_indices() {
        match ch {
            '(' | '<' => depth += 1,
            ')' | '>' => {
                depth -= 1;
                if depth == 0 {
                    close = open + i;
                    break;
                }
            }
            _ => {}
        }
    }
    split_params(&rest[open + 1..close])
        .iter()
        .filter_map(|p| p.split_whitespace().next())
        .map(|n| n.trim_matches('`').to_lowercase())
        .collect()
}

fn split_params(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut depth, mut cur) = (0, String::new());
    for ch in s.chars() {
        match ch {
            '(' | '<' => depth += 1,
            ')' | '>' => depth -= 1,
            ',' if depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(ch);
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

fn substitute(
    sql: &str,
    toks: &[(Tk, usize, usize)],
    vars: &HashMap<String, Var>,
    hides: &dyn Fn(&str, usize) -> bool,
) -> String {
    let sig: Vec<_> = toks.iter().copied().filter(|t| t.0 != Tk::Space).collect();
    let text = |i: usize| sig.get(i).map_or("", |t| &sql[t.1..t.2]);
    let mut protected = Vec::new();
    for i in 0..sig.len() {
        let mut j = i + 1;
        if is_kw(sql, sig.get(i), &["INSERT"]) {
            if is_kw(sql, sig.get(j), &["INTO"]) {
                j += 1;
            }
        } else if is_kw(sql, sig.get(i), &["TABLE"]) && is_kw(sql, sig.first(), &["CREATE"]) {
            while is_kw(sql, sig.get(j), &["IF", "NOT", "EXISTS"]) {
                j += 1;
            }
        } else {
            continue;
        }
        while sig
            .get(j)
            .is_some_and(|t| matches!(t.0, Tk::Ident | Tk::Quoted))
            && text(j + 1) == "."
        {
            j += 2;
        }
        j += 1;
        if text(j) != "(" || is_kw(sql, sig.get(j + 1), &["SELECT", "WITH"]) {
            continue;
        }
        let mut depth = 0;
        for (k, _) in sig.iter().enumerate().skip(j) {
            match text(k) {
                "(" => depth += 1,
                ")" => {
                    depth -= 1;
                    if depth == 0 {
                        protected.push((sig[j].1, sig[k].2));
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    let mut aliases = HashSet::new();
    let mut depth = Vec::with_capacity(sig.len());
    let mut query_paren = Vec::with_capacity(sig.len());
    let mut stack: Vec<bool> = Vec::new();
    for i in 0..sig.len() {
        if is_kw(sql, sig.get(i), &["AS"])
            && matches!(sig.get(i + 1).map(|t| t.0), Some(Tk::Ident | Tk::Quoted))
        {
            aliases.insert(word(sql, sig[i + 1]).to_lowercase());
        }
        if text(i) == ")" {
            stack.pop();
        }
        depth.push(stack.len());
        query_paren.push(stack.last().copied().unwrap_or(true));
        if text(i) == "(" {
            stack.push(is_kw(sql, sig.get(i + 1), &["SELECT", "WITH"]));
        }
    }
    let table_position = |i: usize| {
        let mut p = i.wrapping_sub(1);
        while text(p) == "." {
            p = p.wrapping_sub(2);
        }
        is_kw(
            sql,
            sig.get(p),
            &[
                "FROM", "JOIN", "UPDATE", "INTO", "TABLE", "USING", "MERGE", "WITH",
            ],
        )
    };
    let mut out = String::with_capacity(sql.len());
    let mut at = 0;
    let mut i = 0;
    while i < sig.len() {
        let t = sig[i];
        let name = word(sql, t).to_lowercase();
        let var = match t.0 {
            Tk::Ident | Tk::Quoted => vars.get(&name),
            _ => None,
        };
        let skip = var.is_none()
            || text(i.wrapping_sub(1)) == "."
            || text(i + 1) == "("
            || is_kw(sql, sig.get(i.wrapping_sub(1)), &["AS"])
            || table_position(i)
            || (is_kw(sql, sig.get(i + 1), &["AS"]) && text(i + 2) == "(")
            || (text(i + 1) == "." && aliases.contains(&name))
            || hides(&name, i)
            || protected.iter().any(|(a, b)| t.1 >= *a && t.2 <= *b);
        let Some(var) = var.filter(|_| !skip) else {
            i += 1;
            continue;
        };
        let (mut field, mut cell, mut end, mut alias) =
            (var.field.clone(), var.cell.clone(), i, word(sql, t));
        while text(end + 1) == "."
            && sig
                .get(end + 2)
                .is_some_and(|x| matches!(x.0, Tk::Ident | Tk::Quoted))
        {
            let Some(f) = field
                .as_ref()
                .filter(|f| f["type"] == "RECORD" && f["mode"] != "REPEATED")
            else {
                break;
            };
            let child = word(sql, sig[end + 2]);
            let Some(pos) = arr(f, "fields").iter().position(|c| {
                c["name"]
                    .as_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case(&child))
            }) else {
                break;
            };
            let next = arr(f, "fields")[pos].clone();
            cell = if cell.is_null() {
                Value::Null
            } else {
                cell["f"][pos]["v"].clone()
            };
            field = Some(next);
            alias = child;
            end += 2;
        }
        let lit = match &field {
            Some(f) => literal(f, &cell),
            None => var.literal(),
        };
        let item_start =
            i == 0 || text(i - 1) == "," || is_kw(sql, sig.get(i - 1), &["SELECT", "DISTINCT"]);
        let item_end = end + 1 >= sig.len()
            || matches!(text(end + 1), "," | ";")
            || is_kw(sql, sig.get(end + 1), &["FROM"]);
        let in_select = query_paren[i]
            && sig[..i]
                .iter()
                .enumerate()
                .rev()
                .filter(|(k, _)| depth[*k] == depth[i])
                .map(|(_, x)| x)
                .find(|x| {
                    is_kw(
                        sql,
                        Some(x),
                        &[
                            "SELECT", "WHERE", "SET", "VALUES", "ON", "WHEN", "THEN", "BY",
                            "HAVING", "IN",
                        ],
                    )
                })
                .is_some_and(|x| is_kw(sql, Some(x), &["SELECT"]));
        out.push_str(&sql[at..t.1]);
        out.push_str(&lit);
        if item_start && item_end && in_select {
            out.push_str(&format!(" AS `{alias}`"));
        }
        at = sig[end].2;
        i = end + 1;
    }
    out.push_str(&sql[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn var(field: Value, cell: Value) -> Var {
        Var {
            ty: type_text(&field),
            field: Some(field),
            cell,
        }
    }

    #[test]
    fn quotes_dashed_project_paths() {
        assert_eq!(
            quote_dashed(
                "SELECT a-b FROM acme-data.ds.t JOIN my-proj-1.d.x ON a-b = 1 FROM `q-x`.d.t"
            ),
            "SELECT a-b FROM `acme-data`.ds.t JOIN `my-proj-1`.d.x ON a-b = 1 FROM `q-x`.d.t"
        );
        assert_eq!(
            quote_dashed("SELECT 1 FROM t WHERE x-1 > 0"),
            "SELECT 1 FROM t WHERE x-1 > 0"
        );
    }

    #[test]
    fn substitutes_variables_outside_insert_columns_and_shadowed_names() {
        let mut vars = HashMap::new();
        vars.insert(
            "name".to_string(),
            var(json!({"name": "v", "type": "STRING"}), json!("zz'z")),
        );
        vars.insert(
            "n".to_string(),
            var(json!({"name": "v", "type": "INTEGER"}), json!("4")),
        );
        let cases = [
            (
                "INSERT INTO d.people (id, name) VALUES (9, name)",
                "INSERT INTO d.people (id, name) VALUES (9, 'zz\\'z')",
            ),
            ("SELECT n", "SELECT CAST('4' AS INT64) AS `n`"),
            (
                "SELECT t.n, n(1), x AS n FROM t WHERE n > 1",
                "SELECT t.n, n(1), x AS n FROM t WHERE CAST('4' AS INT64) > 1",
            ),
            ("SELECT 'n', `n` + 1", "SELECT 'n', CAST('4' AS INT64) + 1"),
        ];
        for (sql, want) in cases {
            assert_eq!(
                substitute(sql, &tokens(sql), &vars, &|_: &str, _| false),
                want,
                "{sql}"
            );
        }
        let sql = "SELECT name FROM people";
        assert_eq!(
            substitute(sql, &tokens(sql), &vars, &|n: &str, _| n == "name"),
            sql
        );
    }

    #[test]
    fn renders_struct_fields_and_arrays() {
        let row = json!({"name": "r", "type": "RECORD", "fields": [{"name": "a", "type": "INTEGER"}, {"name": "d", "type": "DATE", "mode": "REPEATED"}]});
        let mut vars = HashMap::new();
        vars.insert(
            "r".to_string(),
            var(
                row,
                json!({"f": [{"v": "1"}, {"v": [{"v": "2024-01-01"}]}]}),
            ),
        );
        let sql = "SELECT r.a, x IN UNNEST(r.d) FROM t";
        assert_eq!(
            substitute(sql, &tokens(sql), &vars, &|_: &str, _| false),
            "SELECT CAST('1' AS INT64) AS `a`, x IN UNNEST(ARRAY<DATE>[DATE '2024-01-01']) FROM t"
        );
    }

    #[test]
    fn finds_top_level_default_and_table_refs() {
        assert_eq!(
            top_level_keyword("STRUCT<a INT64> DEFAULT (1)", "DEFAULT"),
            Some(16)
        );
        assert_eq!(
            split_top("a, f(b, c), [d, e]"),
            vec!["a", "f(b, c)", "[d, e]"]
        );
        let sql = "MERGE INTO d.t T USING (SELECT * FROM `p.d.s`) S ON TRUE";
        assert_eq!(
            table_refs(sql, &tokens(sql)),
            vec![
                (vec!["d".to_string(), "t".to_string()], 1),
                (vec!["p".to_string(), "d".to_string(), "s".to_string()], 10)
            ]
        );
    }
}
