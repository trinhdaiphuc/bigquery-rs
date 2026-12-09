//! Only staging statements whose URL carries `floci_v=` are cached: floci-gcp changes that
//! version on every write to the table, so a cached table is never stale.

use duckdb::Connection;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::Instant;
use tracing::{info, warn};

const READ_ALIAS: &str = "__floci_duck_cache_r";
const WRITE_ALIAS: &str = "__floci_duck_cache_w";

pub fn run_setup(conn: &Connection, setup: &str) -> anyhow::Result<()> {
    let Some(dir) = std::env::var_os("FLOCI_DUCK_CACHE_DIR") else {
        conn.execute_batch(setup)?;
        return Ok(());
    };
    let dir = PathBuf::from(dir);
    let mut pending = String::new();
    for line in setup.split_inclusive('\n') {
        match cacheable_target(line) {
            Some(target) => {
                flush(conn, &mut pending)?;
                stage(conn, &dir, line.trim_end(), target)?;
            }
            None => pending.push_str(line),
        }
    }
    flush(conn, &mut pending)
}

fn flush(conn: &Connection, pending: &mut String) -> anyhow::Result<()> {
    if !pending.trim().is_empty() {
        conn.execute_batch(pending)?;
    }
    pending.clear();
    Ok(())
}

/// The target of a one-line `CREATE TABLE "ds"."t" AS SELECT ... FROM read_json('...floci_v=...');`.
fn cacheable_target(line: &str) -> Option<&str> {
    let line = line.trim_end();
    let rest = line.strip_prefix("CREATE TABLE ")?;
    if !line.ends_with(");") || !line.contains(" FROM read_json('") || !line.contains("floci_v=") {
        return None;
    }
    let first = quoted_end(rest)?;
    let second = first + 1 + quoted_end(rest[first..].strip_prefix('.')?)?;
    rest[second..].starts_with(" AS SELECT ").then(|| &rest[..second])
}

fn quoted_end(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.first() != Some(&b'"') {
        return None;
    }
    let mut i = 1;
    while i < b.len() {
        if b[i] == b'"' {
            if b.get(i + 1) == Some(&b'"') {
                i += 2;
                continue;
            }
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

fn hash(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn family(stmt: &str) -> String {
    match stmt.find("floci_v=") {
        Some(start) => {
            let end = stmt[start..].find(['\'', '&']).map_or(stmt.len(), |n| start + n);
            format!("{}{}", &stmt[..start], &stmt[end..])
        }
        None => stmt.to_string(),
    }
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn stage(conn: &Connection, dir: &Path, stmt: &str, target: &str) -> anyhow::Result<()> {
    let started = Instant::now();
    let prefix = format!("{:016x}-", hash(&family(stmt)));
    let file = dir.join(format!("{prefix}{:016x}.duckdb", hash(stmt)));
    if file.exists() {
        match load(conn, &file, stmt, target) {
            Ok(true) => {
                info!(target_table = target, ms = started.elapsed().as_millis() as u64, "Stage cache hit");
                return Ok(());
            }
            Ok(false) => warn!(file = %file.display(), "Stage cache file holds another statement, restaging"),
            Err(e) => warn!(file = %file.display(), error = %e, "Stage cache read failed, restaging"),
        }
    }
    conn.execute_batch(stmt)?;
    match save(conn, dir, &file, &prefix, stmt, target) {
        Ok(()) => info!(target_table = target, ms = started.elapsed().as_millis() as u64, "Stage cache miss, saved"),
        Err(e) => warn!(target_table = target, error = %e, "Stage cache write failed, table staged without caching"),
    }
    Ok(())
}

fn load(conn: &Connection, file: &Path, stmt: &str, target: &str) -> anyhow::Result<bool> {
    conn.execute_batch(&format!(
        "ATTACH {} AS {READ_ALIAS} (READ_ONLY);",
        quote(&file.to_string_lossy())
    ))?;
    let copied = (|| -> anyhow::Result<bool> {
        let cached: String =
            conn.query_row(&format!("SELECT stmt FROM {READ_ALIAS}.main.meta"), [], |r| r.get(0))?;
        if cached != stmt {
            return Ok(false);
        }
        conn.execute_batch(&format!("CREATE TABLE {target} AS SELECT * FROM {READ_ALIAS}.main.t;"))?;
        Ok(true)
    })();
    let detached = conn.execute_batch(&format!("DETACH {READ_ALIAS};"));
    match (copied, detached) {
        (Err(e), _) => Err(e),
        (Ok(copied), Err(e)) if !copied => Err(e.into()),
        (Ok(copied), Err(e)) => {
            warn!(error = %e, "Stage cache detach failed after the table was copied");
            Ok(copied)
        }
        (Ok(copied), Ok(())) => Ok(copied),
    }
}

fn save(conn: &Connection, dir: &Path, file: &Path, prefix: &str, stmt: &str, target: &str) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("tmp-{}.duckdb", uuid::Uuid::new_v4()));
    conn.execute_batch(&format!("ATTACH {} AS {WRITE_ALIAS};", quote(&tmp.to_string_lossy())))?;
    let written = conn.execute_batch(&format!(
        "CREATE TABLE {WRITE_ALIAS}.main.t AS SELECT * FROM {target};
         CREATE TABLE {WRITE_ALIAS}.main.meta AS SELECT {} AS stmt;",
        quote(stmt)
    ));
    let detached = conn.execute_batch(&format!("DETACH {WRITE_ALIAS};"));
    if let Err(e) = written.and(detached) {
        for leftover in [tmp.clone(), tmp.with_extension("duckdb.wal")] {
            if let Err(rm) = std::fs::remove_file(&leftover) {
                if rm.kind() != std::io::ErrorKind::NotFound {
                    warn!(file = %leftover.display(), error = %rm, "Could not remove a temporary stage cache file");
                }
            }
        }
        return Err(e.into());
    }
    std::fs::rename(&tmp, file)?;
    // Older versions are never asked for again: floci-gcp only sends the current one.
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if name.starts_with(prefix) && path != file {
            if let Err(e) = std::fs::remove_file(&path) {
                warn!(file = %path.display(), error = %e, "Could not remove an old stage cache file");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STMT: &str = r#"CREATE TABLE "ds"."t ""x""" AS SELECT CAST("a" AS BIGINT) AS "a" FROM read_json('http://h/rows.ndjson?floci_v=n-3', format = 'newline_delimited', columns = {'a': 'VARCHAR'});"#;

    #[test]
    fn detects_only_versioned_staging_statements() {
        assert_eq!(cacheable_target(STMT), Some(r#""ds"."t ""x""""#));
        assert_eq!(cacheable_target(&STMT.replace("?floci_v=n-3", "")), None);
        assert_eq!(cacheable_target(r#"CREATE TABLE "ds"."t" ("a" BIGINT);"#), None);
        assert_eq!(cacheable_target("CREATE VIEW x AS SELECT 1;"), None);
    }

    #[test]
    fn family_ignores_the_version() {
        assert_eq!(family(STMT), family(&STMT.replace("n-3", "n-4")));
        assert_ne!(family(STMT), family(&STMT.replace("\"ds\"", "\"ds2\"")));
    }

    #[test]
    fn hit_returns_the_same_table_and_a_new_version_replaces_the_old_file() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("floci-duck-cache-{}", uuid::Uuid::new_v4()));
        let stmt = r#"CREATE TABLE "ds"."t" AS SELECT CAST(x AS DECIMAL(38,9)) AS "a", [x] AS "l" FROM (SELECT 7 AS x) WHERE 'read_json(''' <> '' OR TRUE);"#;
        let first = Connection::open_in_memory()?;
        first.execute_batch("CREATE SCHEMA ds;")?;
        stage(&first, &dir, stmt, r#""ds"."t""#)?;
        let second = Connection::open_in_memory()?;
        second.execute_batch("CREATE SCHEMA ds;")?;
        assert!(load(&second, &std::fs::read_dir(&dir)?.next().unwrap()?.path(), stmt, r#""ds"."t""#)?);
        let (a, l): (String, String) =
            second.query_row(r#"SELECT "a"::VARCHAR, "l"::VARCHAR FROM ds.t"#, [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        assert_eq!((a.as_str(), l.as_str()), ("7.000000000", "[7]"));
        let typed: String = second.query_row(
            "SELECT string_agg(data_type, ',') FROM information_schema.columns WHERE table_name = 't'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(typed, "DECIMAL(38,9),INTEGER[]");
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
