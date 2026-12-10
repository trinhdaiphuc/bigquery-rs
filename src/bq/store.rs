use super::meta::{Obj, quote_ident, quote_literal};
use crate::executor::{Database, open_database};
use serde_json::Value;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use tracing::info;

// ponytail: one connection behind a global lock; per-project connections if write throughput matters.
pub struct Store {
    db: Mutex<Database>,
    dir: Option<PathBuf>,
    attached: Mutex<HashSet<String>>,
}

impl Store {
    pub fn open() -> anyhow::Result<Self> {
        let dir = std::env::var_os("FLOCI_DUCK_DATA").map(PathBuf::from);
        if let Some(d) = &dir {
            std::fs::create_dir_all(d)?;
        }
        let db = open_database(None)?;
        db.execute_batch(
            "SET TimeZone = 'UTC'; SET default_null_order = 'nulls_first_on_asc_last_on_desc';",
        )?;
        info!(dir = ?dir, "BigQuery store opened");
        Ok(Self {
            db: Mutex::new(db),
            dir,
            attached: Mutex::new(HashSet::new()),
        })
    }

    /// Locks the store with `p`'s catalog as the default, attaching its file on first use.
    pub fn project(&self, p: &str) -> anyhow::Result<MutexGuard<'_, Database>> {
        let db = self
            .db
            .lock()
            .map_err(|_| anyhow::anyhow!("store lock poisoned"))?;
        let mut attached = self
            .attached
            .lock()
            .map_err(|_| anyhow::anyhow!("store lock poisoned"))?;
        if !attached.contains(p) {
            if p.is_empty() || p.contains(['/', '\\']) || p.starts_with('.') {
                anyhow::bail!("invalid project id {p:?}");
            }
            let file = match &self.dir {
                Some(d) => d.join(format!("{p}.duckdb")).to_string_lossy().into_owned(),
                None => ":memory:".into(),
            };
            db.execute_batch(&format!(
                "ATTACH IF NOT EXISTS {} AS {cat}; USE {cat};
                 CREATE SCHEMA IF NOT EXISTS __floci;
                 CREATE TABLE IF NOT EXISTS __floci.datasets(id VARCHAR PRIMARY KEY, body VARCHAR NOT NULL);
                 CREATE TABLE IF NOT EXISTS __floci.tables(ds VARCHAR, id VARCHAR, body VARCHAR NOT NULL, PRIMARY KEY (ds, id));
                 CREATE TABLE IF NOT EXISTS __floci.jobs(id VARCHAR PRIMARY KEY, created BIGINT, body VARCHAR NOT NULL);",
                quote_literal(&file),
                cat = quote_ident(p)
            ))?;
            info!(project = p, file, "BigQuery project attached");
            attached.insert(p.to_string());
        }
        db.execute_batch(&format!("USE {}", quote_ident(p)))?;
        Ok(db)
    }
}

fn parse(body: String) -> anyhow::Result<Obj> {
    match serde_json::from_str(&body)? {
        Value::Object(m) => Ok(m),
        other => anyhow::bail!("stored resource is not an object: {other}"),
    }
}

pub fn get_dataset(db: &Database, id: &str) -> anyhow::Result<Option<Obj>> {
    let mut st = db.prepare_cached("SELECT body FROM __floci.datasets WHERE id = ?")?;
    let mut rows = st.query([id])?;
    rows.next()?.map(|r| parse(r.get(0)?)).transpose()
}

pub fn list_datasets(db: &Database) -> anyhow::Result<Vec<Obj>> {
    let mut st = db.prepare_cached("SELECT body FROM __floci.datasets ORDER BY id")?;
    let bodies = st
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    bodies.into_iter().map(parse).collect()
}

pub fn put_dataset(db: &Database, id: &str, body: &Obj) -> anyhow::Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO __floci.datasets VALUES (?, ?)",
        [id, &serde_json::to_string(body)?],
    )?;
    Ok(())
}

pub fn create_schema(db: &Database, ds: &str) -> anyhow::Result<()> {
    db.execute_batch(&format!("CREATE SCHEMA IF NOT EXISTS {};", quote_ident(ds)))?;
    Ok(())
}

pub fn delete_dataset(db: &Database, ds: &str) -> anyhow::Result<()> {
    db.execute_batch(&format!(
        "DROP SCHEMA IF EXISTS {} CASCADE;
         DELETE FROM __floci.tables WHERE ds = {lit};
         DELETE FROM __floci.datasets WHERE id = {lit};",
        quote_ident(ds),
        lit = quote_literal(ds)
    ))?;
    Ok(())
}

pub fn get_table(db: &Database, ds: &str, id: &str) -> anyhow::Result<Option<Obj>> {
    let mut st = db.prepare_cached("SELECT body FROM __floci.tables WHERE ds = ? AND id = ?")?;
    let mut rows = st.query([ds, id])?;
    rows.next()?.map(|r| parse(r.get(0)?)).transpose()
}

pub fn list_tables(db: &Database, ds: &str) -> anyhow::Result<Vec<Obj>> {
    let mut st = db.prepare_cached("SELECT body FROM __floci.tables WHERE ds = ? ORDER BY id")?;
    let bodies = st
        .query_map([ds], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    bodies.into_iter().map(parse).collect()
}

pub fn put_table(db: &Database, ds: &str, id: &str, body: &Obj) -> anyhow::Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO __floci.tables VALUES (?, ?, ?)",
        [ds, id, &serde_json::to_string(body)?],
    )?;
    Ok(())
}

pub fn drop_table(db: &Database, ds: &str, id: &str) -> anyhow::Result<()> {
    db.execute_batch(&format!(
        "DROP TABLE IF EXISTS {}.{};",
        quote_ident(ds),
        quote_ident(id)
    ))?;
    db.execute(
        "DELETE FROM __floci.tables WHERE ds = ? AND id = ?",
        [ds, id],
    )?;
    Ok(())
}

pub fn data_columns(db: &Database, ds: &str, id: &str) -> anyhow::Result<Vec<String>> {
    let mut st = db.prepare_cached(
        "SELECT column_name FROM information_schema.columns WHERE table_catalog = current_database() AND table_schema = ? AND table_name = ? ORDER BY ordinal_position",
    )?;
    let cols = st
        .query_map([ds, id], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(cols)
}

pub fn get_job(db: &Database, id: &str) -> anyhow::Result<Option<String>> {
    let mut st = db.prepare_cached("SELECT body FROM __floci.jobs WHERE id = ?")?;
    let mut rows = st.query([id])?;
    Ok(rows.next()?.map(|r| r.get(0)).transpose()?)
}

pub fn put_job(db: &Database, id: &str, created: i64, body: &str) -> anyhow::Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO __floci.jobs VALUES (?, ?, ?)",
        duckdb::params![id, created, body],
    )?;
    Ok(())
}

pub fn list_jobs(db: &Database) -> anyhow::Result<Vec<String>> {
    let mut st = db.prepare_cached("SELECT body FROM __floci.jobs ORDER BY created DESC, id")?;
    let bodies = st
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(bodies)
}

pub fn delete_job(db: &Database, id: &str) -> anyhow::Result<()> {
    db.execute("DELETE FROM __floci.jobs WHERE id = ?", [id])?;
    Ok(())
}
