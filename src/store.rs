//! SQLite holds one bounded, versioned state document. A commit includes the
//! inbox, outbox, session bindings and deduplication decisions together.
//! Load the OS SQLite ABI so cross builds need no target C headers or linker symlinks.
use crate::core::Disk;
use anyhow::{Context, Result, ensure};
use libloading::Library;
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    os::unix::ffi::OsStrExt,
    path::Path,
    ptr,
};

type Db = *mut c_void;
type Callback = unsafe extern "C" fn(Db, c_int, *mut *mut c_char, *mut *mut c_char) -> c_int;
type Exec =
    unsafe extern "C" fn(Db, *const c_char, Option<Callback>, Db, *mut *mut c_char) -> c_int;
type Close = unsafe extern "C" fn(Db) -> c_int;

pub struct Store {
    handle: Db,
    exec: Exec,
    close: Close,
    error: unsafe extern "C" fn(Db) -> *const c_char,
    _lib: Library,
}

impl Drop for Store {
    fn drop(&mut self) {
        // SAFETY: this is the sole owner and the library is still loaded.
        unsafe {
            (self.close)(self.handle);
        }
    }
}

unsafe extern "C" fn read_row(
    data: Db,
    cols: c_int,
    row: *mut *mut c_char,
    _: *mut *mut c_char,
) -> c_int {
    // SAFETY: exec supplies a one-column SELECT and a live, exclusive output buffer.
    unsafe {
        if cols != 1 || (*row).is_null() {
            return 1;
        }
        *data.cast::<Vec<u8>>() = CStr::from_ptr(*row).to_bytes().to_vec();
    }
    0
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        #[cfg(target_os = "macos")]
        let lib = "/usr/lib/libsqlite3.dylib";
        #[cfg(target_os = "linux")]
        let lib = "libsqlite3.so.0";
        let name = CString::new(path.as_os_str().as_bytes())?;
        // SAFETY: stable SQLite C ABI. Symbols are copied, the library lives as
        // long as the connection, and the handle stays on the local event loop.
        unsafe {
            let library = Library::new(lib).context("load system SQLite 3")?;
            let open = *library
                .get::<unsafe extern "C" fn(*const c_char, *mut Db) -> c_int>(b"sqlite3_open")?;
            let mut store = Self {
                handle: ptr::null_mut(),
                exec: *library.get(b"sqlite3_exec")?,
                close: *library.get(b"sqlite3_close")?,
                error: *library.get(b"sqlite3_errmsg")?,
                _lib: library,
            };
            ensure!(
                open(name.as_ptr(), &mut store.handle) == 0,
                "cannot open relay database"
            );
            store.sql("PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS state_v1 (id INTEGER PRIMARY KEY CHECK(id=1), doc TEXT NOT NULL)")?;
            Ok(store)
        }
    }

    fn sql(&self, sql: &str) -> Result<Vec<u8>> {
        let query = CString::new(sql)?;
        let mut output = Vec::new();
        // SAFETY: sqlite3_exec runs the callback synchronously and never retains its arguments.
        unsafe {
            let rc = (self.exec)(
                self.handle,
                query.as_ptr(),
                Some(read_row),
                ptr::from_mut(&mut output).cast(),
                ptr::null_mut(),
            );
            ensure!(
                rc == 0,
                "SQLite: {}",
                CStr::from_ptr((self.error)(self.handle)).to_string_lossy()
            );
        }
        Ok(output)
    }

    pub fn load(&self) -> Result<Option<Disk>> {
        let data = self.sql("SELECT doc FROM state_v1 WHERE id=1")?;
        if data.is_empty() {
            return Ok(None);
        }
        Ok(Some(serde_json::from_slice(&data)?))
    }

    pub fn save(&self, state: &Disk) -> Result<()> {
        // Only hex digits enter the SQL statement, never user text or SQL syntax.
        let doc = hex::encode(serde_json::to_vec(state)?);
        self.sql(&format!(
            "INSERT OR REPLACE INTO state_v1 VALUES (1, CAST(X'{doc}' AS TEXT))"
        ))?;
        Ok(())
    }
}
