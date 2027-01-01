//! Embedded SQLite viewer (rusqlite, bundled).
//!
//! If the database lives in WAL mode or appears to be held open, the db and
//! its `-wal` / `-shm` sidecar files are copied to a temporary snapshot
//! before opening, so the original file is never corrupted or read
//! inconsistently.

use std::fs;
use std::path::Path;

use rusqlite::types::Value;
use rusqlite::Connection;
use tempfile::TempDir;

use crate::error::{FileEngineError, FileEngineResult};

/// Column metadata for one table.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ColumnInfo {
    pub name: String,
    pub ty: String,
    pub not_null: bool,
    pub pk: bool,
    pub default: Option<String>,
}

/// A table or view in the database.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TableInfo {
    pub name: String,
    /// `table` or `view`.
    pub kind: String,
    pub row_count: u64,
    pub columns: Vec<ColumnInfo>,
}

/// Paged query result.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total: u64,
}

/// Outcome of an arbitrary SQL statement.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ExecResult {
    Select(QueryResult),
    Write { affected: u64 },
}

fn sql_error(e: rusqlite::Error) -> FileEngineError {
    FileEngineError::Sqlite(e.to_string())
}

fn sanitize_identifier(name: &str) -> FileEngineResult<String> {
    if !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
    {
        Ok(name.to_string())
    } else {
        Err(FileEngineError::InvalidArgument(format!(
            "illegal identifier: {name}"
        )))
    }
}

/// SQLite database viewer.
pub struct SqliteViewer {
    conn: Connection,
    /// Kept alive so the snapshot directory survives for the viewer's lifetime.
    #[allow(dead_code)]
    snapshot: Option<TempDir>,
}

impl SqliteViewer {
    /// Open a database, snapshotting WAL sidecars first.
    pub fn open(path: &str) -> FileEngineResult<Self> {
        let src = Path::new(path);
        if !src.exists() {
            return Err(FileEngineError::not_found(path));
        }

        let wal = format!("{}-wal", src.display());
        let shm = format!("{}-shm", src.display());
        let has_sidecar = Path::new(&wal).exists() || Path::new(&shm).exists();
        let mut snapshot: Option<TempDir> = None;
        let open_path = if has_sidecar {
            let dir = tempfile::tempdir().map_err(|e| FileEngineError::from_io_path(e, "tmp"))?;
            let name = src
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let snapshot_db = dir.path().join(&name);
            fs::copy(src, &snapshot_db).map_err(|e| FileEngineError::from_io_path(e, path))?;
            for suffix in ["wal", "shm"] {
                let sidecar = format!("{}-{suffix}", src.display());
                let sidecar_path = Path::new(&sidecar);
                if sidecar_path.exists() {
                    let _ = fs::copy(sidecar_path, dir.path().join(format!("{name}-{suffix}")));
                }
            }
            snapshot = Some(dir);
            snapshot_db
        } else {
            src.to_path_buf()
        };

        let conn = Connection::open(&open_path).map_err(sql_error)?;
        Ok(Self { conn, snapshot })
    }

    /// List all tables and views with row counts and column metadata.
    pub fn list_tables(&self) -> FileEngineResult<Vec<TableInfo>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT name, type FROM sqlite_master WHERE type IN ('table','view') ORDER BY name",
            )
            .map_err(sql_error)?;
        let rows: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(sql_error)?
            .filter_map(|r| r.ok())
            .collect();

        let mut tables = Vec::new();
        for (name, kind) in rows {
            let row_count = if kind == "table" {
                self.count_rows(&name)?
            } else {
                0
            };
            let columns = self.columns(&name)?;
            tables.push(TableInfo {
                name,
                kind,
                row_count,
                columns,
            });
        }
        Ok(tables)
    }

    fn count_rows(&self, table: &str) -> FileEngineResult<u64> {
        let table = sanitize_identifier(table)?;
        let sql = format!("SELECT COUNT(*) FROM \"{table}\"");
        self.conn
            .query_row(&sql, [], |r| r.get::<_, i64>(0))
            .map_err(sql_error)
            .map(|n: i64| n.max(0) as u64)
    }

    fn columns(&self, table: &str) -> FileEngineResult<Vec<ColumnInfo>> {
        let table = sanitize_identifier(table)?;
        let mut stmt = self
            .conn
            .prepare(&format!("PRAGMA table_info(\"{table}\")"))
            .map_err(sql_error)?;
        let cols = stmt
            .query_map([], |r| {
                Ok(ColumnInfo {
                    name: r.get(1)?,
                    ty: r.get::<_, String>(2).unwrap_or_default(),
                    not_null: r.get(3)?,
                    default: r.get(4)?,
                    pk: r.get::<_, i64>(5)? > 0,
                })
            })
            .map_err(sql_error)?
            .filter_map(|r| r.ok())
            .collect();
        Ok(cols)
    }

    /// Query one table with paging and an optional `ORDER BY` column.
    pub fn query_page(
        &self,
        table: &str,
        page: u64,
        page_size: u64,
        order_by: Option<&str>,
    ) -> FileEngineResult<QueryResult> {
        let table = sanitize_identifier(table)?;
        let order = match order_by {
            Some(col) => format!("ORDER BY \"{}\"", sanitize_identifier(col)?),
            None => String::new(),
        };
        let limit = page_size.max(1);
        let offset = page.saturating_sub(1) * limit;
        let sql = format!("SELECT * FROM \"{table}\" {order} LIMIT {limit} OFFSET {offset}");
        let total = self.count_rows(&table)?;
        let (columns, rows) = self.query_rows(&sql)?;
        Ok(QueryResult {
            columns,
            rows,
            total,
        })
    }

    /// Run an arbitrary SQL statement: SELECT/PRAGMA returns rows; other
    /// statements return the affected row count inside a transaction.
    pub fn exec_sql(&self, sql: &str) -> FileEngineResult<ExecResult> {
        let trimmed = sql.trim_start().to_ascii_lowercase();
        if trimmed.starts_with("select")
            || trimmed.starts_with("with")
            || trimmed.starts_with("pragma")
        {
            let (columns, rows) = self.query_rows(sql)?;
            let total = rows.len() as u64;
            Ok(ExecResult::Select(QueryResult {
                columns,
                rows,
                total,
            }))
        } else {
            let affected = self.conn.execute(sql, []).map_err(sql_error)?;
            Ok(ExecResult::Write {
                affected: affected as u64,
            })
        }
    }

    fn query_rows(&self, sql: &str) -> FileEngineResult<(Vec<String>, Vec<Vec<String>>)> {
        let mut stmt = self.conn.prepare(sql).map_err(sql_error)?;
        let columns: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let mut rows = Vec::new();
        let mut rows_iter = stmt.query([]).map_err(sql_error)?;
        while let Some(row) = rows_iter.next().map_err(sql_error)? {
            let mut row_values = Vec::new();
            for idx in 0..columns.len() {
                let value: Value = row.get(idx).unwrap_or(Value::Null);
                row_values.push(value_to_string(value));
            }
            rows.push(row_values);
        }
        Ok((columns, rows))
    }

    /// Update one cell in a table, keyed by `rowid_col` (e.g. `rowid` or a PK).
    pub fn update_cell(
        &self,
        table: &str,
        rowid_col: &str,
        rowid: &str,
        col: &str,
        value: &str,
    ) -> FileEngineResult<()> {
        let table = sanitize_identifier(table)?;
        let rowid_col = sanitize_identifier(rowid_col)?;
        let col = sanitize_identifier(col)?;
        let sql = format!("UPDATE \"{table}\" SET \"{col}\" = ? WHERE \"{rowid_col}\" = ?");
        self.conn.execute(&sql, [value, rowid]).map_err(sql_error)?;
        Ok(())
    }

    /// Run a query and export the result as CSV text.
    pub fn export_csv(&self, sql: &str) -> FileEngineResult<String> {
        let (columns, rows) = self.query_rows(sql)?;
        let result = QueryResult {
            columns,
            rows,
            total: 0,
        };
        let mut out = String::new();
        write_csv_row(&mut out, &result.columns);
        for row in &result.rows {
            write_csv_row(&mut out, row);
        }
        Ok(out)
    }
}

fn value_to_string(value: Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Integer(i) => i.to_string(),
        Value::Real(r) => r.to_string(),
        Value::Text(t) => t,
        Value::Blob(b) => format!("<{} bytes>", b.len()),
    }
}

fn write_csv_row(out: &mut String, values: &[String]) {
    for (i, v) in values.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let needs_quote = v.contains(',') || v.contains('"') || v.contains('\n');
        if needs_quote {
            out.push('"');
            out.push_str(&v.replace('"', "\"\""));
            out.push('"');
        } else {
            out.push_str(v);
        }
    }
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn open_test_db() -> (TempDir, SqliteViewer) {
        let dir = tempdir().unwrap();
        let path = dir.path().join("test.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT, n INTEGER);")
            .unwrap();
        conn.execute("INSERT INTO t (name, n) VALUES (?1, ?2)", ["a", "10"])
            .unwrap();
        conn.execute("INSERT INTO t (name, n) VALUES (?1, ?2)", ["b", "20"])
            .unwrap();
        drop(conn);
        let viewer = SqliteViewer::open(path.to_str().unwrap()).unwrap();
        (dir, viewer)
    }

    #[test]
    fn list_tables_and_columns() {
        let (_dir, viewer) = open_test_db();
        let tables = viewer.list_tables().unwrap();
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].name, "t");
        assert_eq!(tables[0].row_count, 2);
        assert_eq!(tables[0].columns.len(), 3);
    }

    #[test]
    fn paged_query() {
        let (_dir, viewer) = open_test_db();
        let page = viewer.query_page("t", 1, 1, Some("id")).unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.rows.len(), 1);
    }

    #[test]
    fn exec_write_and_update() {
        let (_dir, viewer) = open_test_db();
        let res = viewer.exec_sql("UPDATE t SET n = 99 WHERE id = 1").unwrap();
        match res {
            ExecResult::Write { affected } => assert_eq!(affected, 1),
            _ => panic!("expected write"),
        }
        viewer.update_cell("t", "id", "1", "name", "x").unwrap();
        let row = viewer.query_page("t", 1, 10, None).unwrap();
        assert!(row.rows.iter().any(|r| r[1] == "x"));
    }

    #[test]
    fn export_csv() {
        let (_dir, viewer) = open_test_db();
        let csv = viewer
            .export_csv("SELECT id, name FROM t ORDER BY id")
            .unwrap();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "id,name");
    }
}
