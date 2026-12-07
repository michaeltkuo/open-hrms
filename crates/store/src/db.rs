use std::path::Path;
use std::str::FromStr;

use hrms_core::{Error, FieldError, Result};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions};
use sqlx::{Sqlite, Transaction};

use crate::crypto::Crypto;

pub type Tx = Transaction<'static, Sqlite>;

/// Handle to the database and the data-encryption key. Cheap to clone.
#[derive(Clone)]
pub struct Store {
    pub pool: SqlitePool,
    pub crypto: Crypto,
    /// Where encrypted document files live (`<data dir>/files`). Tests get a fresh temp dir.
    pub files_dir: std::path::PathBuf,
}

impl Store {
    /// Opens (or creates) the SQLite database at `path` and runs migrations.
    pub async fn open(path: &Path, crypto: Crypto) -> Result<Self> {
        let opts = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))
            .map_err(Error::internal)?
            .create_if_missing(true)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Wal)
            // Writers queue behind each other instead of failing with SQLITE_BUSY.
            .busy_timeout(std::time::Duration::from_secs(10));
        let pool = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(opts)
            .await
            .map_err(Error::internal)?;
        let files_dir = path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("files");
        let store = Store {
            pool,
            crypto,
            files_dir,
        };
        store.migrate().await?;
        Ok(store)
    }

    /// A fresh in-memory database, for tests.
    pub async fn memory() -> Result<Self> {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")
            .map_err(Error::internal)?
            .foreign_keys(true);
        // One connection: each in-memory connection would otherwise be its own database.
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await
            .map_err(Error::internal)?;
        let store = Store {
            pool,
            crypto: Crypto::random(),
            files_dir: std::env::temp_dir()
                .join(format!("hrms-test-files-{}", hrms_core::ids::new_id())),
        };
        store.migrate().await?;
        Ok(store)
    }

    async fn migrate(&self) -> Result<()> {
        sqlx::migrate!("./migrations")
            .run(&self.pool)
            .await
            .map_err(Error::internal)
    }

    /// Starts a write transaction. `BEGIN IMMEDIATE` takes the write lock up front, so two
    /// writers never both read and then fail to upgrade (SQLITE_BUSY_SNAPSHOT); the second
    /// waits (up to the busy timeout) and then sees the first one's committed data.
    pub async fn begin(&self) -> Result<Tx> {
        self.pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(Error::internal)
    }
}

/// One page of a list read: `limit` rows starting at `offset`.
#[derive(Debug, Clone, Copy)]
pub struct Page {
    pub limit: i64,
    pub offset: i64,
}

impl Page {
    /// Largest `limit` a list read accepts.
    pub const MAX_LIMIT: i64 = 1000;

    /// Checks optional query values. Nothing is clamped: `limit` must be 1..=1000 and `offset`
    /// 0 or more, otherwise `Error::Validation` names the field. Absent values take
    /// `default_limit` and 0.
    pub fn from_query(limit: Option<i64>, offset: Option<i64>, default_limit: i64) -> Result<Self> {
        let limit = limit.unwrap_or(default_limit);
        let offset = offset.unwrap_or(0);
        let mut fields = Vec::new();
        if !(1..=Self::MAX_LIMIT).contains(&limit) {
            fields.push(FieldError::new("limit", "must be between 1 and 1000"));
        }
        if offset < 0 {
            fields.push(FieldError::new("offset", "must be 0 or more"));
        }
        if fields.is_empty() {
            Ok(Page { limit, offset })
        } else {
            Err(Error::Validation(fields))
        }
    }
}

/// Maps sqlx errors to domain errors. A unique-constraint violation becomes `Conflict("already
/// exists")`; the SQLite message is never passed on.
pub fn db_err(e: sqlx::Error) -> Error {
    if let sqlx::Error::Database(d) = &e {
        if d.is_unique_violation() {
            return Error::Conflict("already exists".into());
        }
        if d.is_foreign_key_violation() {
            return Error::Validation(vec![hrms_core::FieldError::new(
                "_",
                "refers to a record that does not exist",
            )]);
        }
    }
    Error::internal(e)
}

pub fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now()
}
