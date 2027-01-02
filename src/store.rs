//! A small safe wrapper around the system's SQLite. Loading its stable C ABI
//! at run time means that builds need no C headers or linker symlinks.
use anyhow::{Context, Result, bail, ensure};
use libloading::Library;
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    os::unix::ffi::OsStrExt,
    path::Path,
    ptr,
};

const SCHEMA: &str = include_str!("schema.sql");
const VERSION: i64 = 2;

#[derive(Debug)]
pub struct SqliteError(String);

impl std::fmt::Display for SqliteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SQLite: {}", self.0)
    }
}

impl std::error::Error for SqliteError {}

type Db = *mut c_void;
type Stmt = *mut c_void;
type Destructor = Option<unsafe extern "C" fn(*mut c_void)>;
type Exec =
    unsafe extern "C" fn(Db, *const c_char, *const c_void, *const c_void, *const c_void) -> c_int;
type Prepare =
    unsafe extern "C" fn(Db, *const c_char, c_int, *mut Stmt, *mut *const c_char) -> c_int;

struct Api {
    close: unsafe extern "C" fn(Db) -> c_int,
    error: unsafe extern "C" fn(Db) -> *const c_char,
    exec: Exec,
    changes: unsafe extern "C" fn(Db) -> c_int,
    prepare: Prepare,
    bind_text: unsafe extern "C" fn(Stmt, c_int, *const c_char, c_int, Destructor) -> c_int,
    bind_int: unsafe extern "C" fn(Stmt, c_int, i64) -> c_int,
    step: unsafe extern "C" fn(Stmt) -> c_int,
    column_type: unsafe extern "C" fn(Stmt, c_int) -> c_int,
    column_text: unsafe extern "C" fn(Stmt, c_int) -> *const u8,
    column_bytes: unsafe extern "C" fn(Stmt, c_int) -> c_int,
    column_int: unsafe extern "C" fn(Stmt, c_int) -> i64,
    finalize: unsafe extern "C" fn(Stmt) -> c_int,
}

pub struct Store {
    db: Db,
    api: Api,
    _lib: Library,
}

impl Drop for Store {
    fn drop(&mut self) {
        // SAFETY: this is the sole owner and the library is still loaded.
        unsafe {
            (self.api.close)(self.db);
        }
    }
}

/// A value for a numbered parameter. Values never become part of the SQL text.
pub enum Arg<'a> {
    Null,
    Int(i64),
    Text(&'a str),
}
impl<'a> From<&'a str> for Arg<'a> {
    fn from(v: &'a str) -> Self {
        Self::Text(v)
    }
}
impl<'a> From<&'a String> for Arg<'a> {
    fn from(v: &'a String) -> Self {
        Self::Text(v)
    }
}
impl From<i64> for Arg<'_> {
    fn from(v: i64) -> Self {
        Self::Int(v)
    }
}
impl From<u64> for Arg<'_> {
    fn from(v: u64) -> Self {
        Self::Int(i64::try_from(v).unwrap_or(i64::MAX))
    }
}
impl<'a> From<&'a Option<String>> for Arg<'a> {
    fn from(v: &'a Option<String>) -> Self {
        v.as_ref().map_or(Self::Null, Self::from)
    }
}
impl From<Option<u64>> for Arg<'_> {
    fn from(v: Option<u64>) -> Self {
        v.map_or(Self::Null, Self::from)
    }
}

/// The current result row. Columns count from 0.
pub struct Row<'a> {
    api: &'a Api,
    stmt: Stmt,
}
impl Row<'_> {
    fn null(&self, column: c_int) -> bool {
        const NULL: c_int = 5;
        // SAFETY: the statement has a current row. Unknown columns read as NULL.
        unsafe { (self.api.column_type)(self.stmt, column) == NULL }
    }
    pub fn int(&self, column: c_int) -> i64 {
        // SAFETY: as above.
        unsafe { (self.api.column_int)(self.stmt, column) }
    }
    pub fn time(&self, column: c_int) -> Option<u64> {
        (!self.null(column)).then(|| self.int(column).max(0) as u64)
    }
    pub fn maybe(&self, column: c_int) -> Result<Option<String>> {
        if self.null(column) {
            return Ok(None);
        }
        // SAFETY: SQLite keeps the text valid until the next call on this
        // statement. It is copied before that.
        let bytes = unsafe {
            let text = (self.api.column_text)(self.stmt, column);
            ensure!(!text.is_null(), SqliteError("out of memory".into()));
            let len = (self.api.column_bytes)(self.stmt, column);
            std::slice::from_raw_parts(text, usize::try_from(len)?)
        };
        Ok(Some(std::str::from_utf8(bytes)?.to_owned()))
    }
    pub fn text(&self, column: c_int) -> Result<String> {
        self.maybe(column)?.context("unexpected NULL in database")
    }
}

struct Statement<'a> {
    store: &'a Store,
    stmt: Stmt,
}
impl Drop for Statement<'_> {
    fn drop(&mut self) {
        // SAFETY: each statement is finalized once, before its connection.
        unsafe {
            (self.store.api.finalize)(self.stmt);
        }
    }
}

impl Store {
    /// Open the database. The name of this host is needed only to create it.
    pub fn open(path: &Path, host: Option<&str>) -> Result<Self> {
        let store = Self::connect(path)?;
        let version = store.number("PRAGMA user_version")?;
        let tables = store.number("SELECT count(*) FROM sqlite_master")?;
        match (version, tables) {
            (VERSION, _) => {}
            (0, 0) => {
                let host = host.context("first start requires --host NAME")?;
                store.transaction(|| {
                    store.script(SCHEMA)?;
                    for (key, value) in [("host", host), ("identity", &crate::core::id()?)] {
                        let args = [key.into(), value.into()];
                        store.run("INSERT INTO settings VALUES (?1, ?2)", &args)?;
                    }
                    store.script(&format!("PRAGMA user_version={VERSION}"))
                })?;
            }
            _ => bail!(
                "{} is from another Relay version. Move it away to start fresh",
                path.display()
            ),
        }
        Ok(store)
    }

    fn connect(path: &Path) -> Result<Self> {
        #[cfg(target_os = "macos")]
        let lib = "/usr/lib/libsqlite3.dylib";
        #[cfg(target_os = "linux")]
        let lib = "libsqlite3.so.0";
        let name = CString::new(path.as_os_str().as_bytes())?;
        // SAFETY: stable SQLite C ABI. Symbols are copied, the library lives as
        // long as the connection, and the handle stays on the local event loop.
        let store = unsafe {
            let library = Library::new(lib).context("load system SQLite 3")?;
            let open = *library
                .get::<unsafe extern "C" fn(*const c_char, *mut Db) -> c_int>(b"sqlite3_open")?;
            let mut store = Self {
                db: ptr::null_mut(),
                api: Api {
                    close: *library.get(b"sqlite3_close")?,
                    error: *library.get(b"sqlite3_errmsg")?,
                    exec: *library.get(b"sqlite3_exec")?,
                    changes: *library.get(b"sqlite3_total_changes")?,
                    prepare: *library.get(b"sqlite3_prepare_v2")?,
                    bind_text: *library.get(b"sqlite3_bind_text")?,
                    bind_int: *library.get(b"sqlite3_bind_int64")?,
                    step: *library.get(b"sqlite3_step")?,
                    column_type: *library.get(b"sqlite3_column_type")?,
                    column_text: *library.get(b"sqlite3_column_text")?,
                    column_bytes: *library.get(b"sqlite3_column_bytes")?,
                    column_int: *library.get(b"sqlite3_column_int64")?,
                    finalize: *library.get(b"sqlite3_finalize")?,
                },
                _lib: library,
            };
            ensure!(
                open(name.as_ptr(), &mut store.db) == 0,
                "cannot open relay database"
            );
            store
        };
        // Wait for another program that is reading the file.
        store.script("PRAGMA synchronous=FULL; PRAGMA busy_timeout=2000")?;
        Ok(store)
    }

    fn check(&self, ok: bool) -> Result<()> {
        if !ok {
            // SAFETY: SQLite returns a valid string for any open connection.
            let message = unsafe { CStr::from_ptr((self.api.error)(self.db)) };
            bail!(SqliteError(message.to_string_lossy().into_owned()));
        }
        Ok(())
    }

    // Several fixed statements without parameters or results.
    fn script(&self, sql: &str) -> Result<()> {
        let sql = CString::new(sql)?;
        // SAFETY: the SQL outlives the call and no callback is used.
        let rc = unsafe {
            (self.api.exec)(self.db, sql.as_ptr(), ptr::null(), ptr::null(), ptr::null())
        };
        self.check(rc == 0)
    }

    /// Run one statement. Stop early if `each` returns false.
    pub fn each(
        &self,
        sql: &str,
        args: &[Arg],
        mut each: impl FnMut(&Row) -> Result<bool>,
    ) -> Result<()> {
        let sql = CString::new(sql)?;
        let mut query = Statement {
            store: self,
            stmt: ptr::null_mut(),
        };
        let api = &self.api;
        // SAFETY: the SQL and every bound value outlive the statement, which
        // the guard finalizes. Parameters that are not bound are NULL.
        unsafe {
            let rc = (api.prepare)(self.db, sql.as_ptr(), -1, &mut query.stmt, ptr::null_mut());
            self.check(rc == 0)?;
            for (i, arg) in (1..).zip(args) {
                let rc = match arg {
                    Arg::Null => 0,
                    Arg::Int(v) => (api.bind_int)(query.stmt, i, *v),
                    Arg::Text(v) => {
                        let len = c_int::try_from(v.len())?;
                        (api.bind_text)(query.stmt, i, v.as_ptr().cast(), len, None)
                    }
                };
                self.check(rc == 0)?;
            }
        }
        const ROW: c_int = 100;
        const DONE: c_int = 101;
        loop {
            // SAFETY: the statement is valid until the guard drops.
            let rc = unsafe { (api.step)(query.stmt) };
            self.check(rc == ROW || rc == DONE)?;
            let row = Row {
                api,
                stmt: query.stmt,
            };
            if rc == DONE || !each(&row)? {
                return Ok(());
            }
        }
    }

    pub fn query<T>(
        &self,
        sql: &str,
        args: &[Arg],
        mut read: impl FnMut(&Row) -> Result<T>,
    ) -> Result<Vec<T>> {
        let mut rows = Vec::new();
        self.each(sql, args, |row| {
            rows.push(read(row)?);
            Ok(true)
        })?;
        Ok(rows)
    }

    pub fn number(&self, sql: &str) -> Result<i64> {
        self.count(sql, &[])
    }

    pub fn count(&self, sql: &str, args: &[Arg]) -> Result<i64> {
        let rows = self.query(sql, args, |row| Ok(row.int(0)))?;
        rows.first().copied().context("no result")
    }

    /// Rows changed since the database was opened.
    pub fn changes(&self) -> i64 {
        // SAFETY: reads a counter of the open connection.
        unsafe { (self.api.changes)(self.db) }.into()
    }

    /// Change rows and return how many.
    pub fn run(&self, sql: &str, args: &[Arg]) -> Result<i64> {
        let before = self.changes();
        self.each(sql, args, |_| Ok(true))?;
        Ok(self.changes() - before)
    }

    /// Do everything or nothing. Also tells whether any row changed.
    pub fn transaction<T>(&self, work: impl FnOnce() -> Result<T>) -> Result<(T, bool)> {
        self.script("BEGIN IMMEDIATE")?;
        let before = self.changes();
        let result = work().and_then(|value| {
            self.script("COMMIT")?;
            Ok((value, self.changes() != before))
        });
        if result.is_err() {
            // After some errors SQLite has already rolled back by itself.
            let _ = self.script("ROLLBACK");
        }
        result
    }
}
