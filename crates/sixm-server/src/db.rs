//! Database back end of the `DB` script API.
//!
//! Scripts never touch a file or a socket. The server's thread turns a `DB`
//! call into a [`Job`] and hands it to one worker thread, which owns the
//! connection and runs the jobs in the order they arrive. The [`Reply`] comes
//! back over a channel and is delivered to the script during a later tick, so
//! a slow statement never blocks the tick loop.
//!
//! Nothing here knows about Lua. The only driver is SQLite, behind the
//! `sqlite` Cargo feature; without it [`Database::open`] reports an error.

use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

/// Most statements one `DB.transaction` may hold.
pub const MAX_TRANSACTION_STATEMENTS: usize = 1000;
/// Most parameters one statement may bind (SQLite's own default limit).
pub const MAX_PARAMETERS: usize = 32766;

/// A value bound to a statement or read from a row.
#[derive(Debug, Clone, PartialEq)]
pub enum SqlValue {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

/// One SQL statement with its positional parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    pub sql: String,
    pub params: Vec<SqlValue>,
    /// `DB.query`: keep the rows. `DB.execute`: only count the changes.
    pub wants_rows: bool,
}

/// What one statement produced.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Rows {
        columns: Vec<String>,
        rows: Vec<Vec<SqlValue>>,
    },
    Done {
        /// Rows inserted, updated or deleted by the statement itself.
        affected: u64,
        /// Row id of the most recent insert on the connection.
        insert_id: i64,
    },
}

/// Work for the worker thread.
#[derive(Debug)]
pub struct Job {
    pub id: u64,
    pub statements: Vec<Statement>,
    /// Run the statements as one transaction: all of them, or none.
    pub transaction: bool,
}

/// The worker's answer to the job with the same `id`: one outcome per
/// statement, or the error that stopped the job.
#[derive(Debug)]
pub struct Reply {
    pub id: u64,
    pub result: Result<Vec<Outcome>, String>,
}

/// Limits that keep one resource from taking the database, or the server's
/// memory, away from the others.
#[derive(Debug, Clone, PartialEq)]
pub struct Limits {
    /// Calls one resource may have waiting for an answer.
    pub max_pending: usize,
    /// Time one call (a statement, or a whole transaction) may run.
    pub timeout: Duration,
    /// Rows one call may return.
    pub max_rows: usize,
    /// Bytes of row data one call may return.
    pub max_result_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_pending: 64,
            timeout: Duration::from_millis(5000),
            max_rows: 10_000,
            max_result_bytes: 8 * 1024 * 1024,
        }
    }
}

/// An open database: the server thread's end of the worker.
pub struct Database {
    jobs: mpsc::Sender<Job>,
    replies: mpsc::Receiver<Reply>,
    limits: Limits,
}

impl Database {
    /// Opens the database named by `sql_connection` and starts its worker.
    /// A relative file path is resolved against `base_dir`. The error never
    /// repeats the connection string, which may hold credentials.
    pub fn open(connection: &str, base_dir: &Path, limits: Limits) -> Result<Database, String> {
        let target = parse_connection(connection)?;
        let (jobs, job_queue) = mpsc::channel();
        let (reply_queue, replies) = mpsc::channel();
        driver::start(target, base_dir, limits.clone(), job_queue, reply_queue)?;
        Ok(Database {
            jobs,
            replies,
            limits,
        })
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Queues a job. Its reply arrives through [`poll`](Self::poll).
    pub fn submit(&self, job: Job) -> Result<(), String> {
        self.jobs
            .send(job)
            .map_err(|_| "the database worker has stopped".to_string())
    }

    /// The next finished job, if there is one. Never blocks.
    pub fn poll(&self) -> Option<Reply> {
        self.replies.try_recv().ok()
    }
}

/// Where a connection string points.
#[derive(Debug, PartialEq)]
enum Target {
    Memory,
    File(String),
}

/// `:memory:`, a file path, or either with a `sqlite:` / `sqlite://` prefix.
fn parse_connection(connection: &str) -> Result<Target, String> {
    let text = connection.trim();
    let rest = match text.split_once(':') {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("sqlite") => {
            rest.strip_prefix("//").unwrap_or(rest)
        }
        // `mysql://...` and the like. A Windows drive letter (`C:\...`) is not a scheme.
        Some((scheme, rest)) if rest.starts_with("//") => {
            return Err(format!(
                "unsupported database type \"{scheme}\": only SQLite is supported"
            ));
        }
        _ => text,
    };
    match rest {
        "" => Err("sql_connection is empty".to_string()),
        ":memory:" => Ok(Target::Memory),
        path => Ok(Target::File(path.to_string())),
    }
}

#[cfg(not(feature = "sqlite"))]
mod driver {
    use super::*;

    pub(super) fn start(
        _target: Target,
        _base_dir: &Path,
        _limits: Limits,
        _jobs: mpsc::Receiver<Job>,
        _replies: mpsc::Sender<Reply>,
    ) -> Result<(), String> {
        Err("this server was built without database support (the \"sqlite\" feature)".to_string())
    }
}

#[cfg(feature = "sqlite")]
mod driver {
    use std::time::Instant;

    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use rusqlite::types::{ToSqlOutput, ValueRef};
    use rusqlite::{Connection, ErrorCode, ToSql};

    use super::*;

    /// The timeout is checked every this many SQLite VM instructions.
    const PROGRESS_STEP: i32 = 1000;

    pub(super) fn start(
        target: Target,
        base_dir: &Path,
        limits: Limits,
        jobs: mpsc::Receiver<Job>,
        replies: mpsc::Sender<Reply>,
    ) -> Result<(), String> {
        let conn = match target {
            Target::Memory => Connection::open_in_memory(),
            Target::File(path) => Connection::open(base_dir.join(path)),
        }
        .map_err(|e| format!("could not open the SQLite database: {e}"))?;
        // Another process holding the file's lock is waited for, up to the timeout.
        conn.busy_timeout(limits.timeout)
            .map_err(|e| e.to_string())?;
        // SQL comes from resources, which have no filesystem access. Keep it that way:
        // attaching a database would let a statement create or read any file.
        conn.authorizer(Some(authorize));

        std::thread::Builder::new()
            .name("sixm-db".to_string())
            .spawn(move || {
                // Ends when the `Database` is dropped (no more jobs) or nobody listens.
                for job in jobs {
                    let result = run_job(&conn, &job, &limits);
                    if replies.send(Reply { id: job.id, result }).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| format!("could not start the database thread: {e}"))?;
        Ok(())
    }

    fn authorize(context: AuthContext<'_>) -> Authorization {
        match context.action {
            // An empty name is a private temporary database, which `VACUUM` needs.
            AuthAction::Attach { filename } if !filename.is_empty() && filename != ":memory:" => {
                Authorization::Deny
            }
            AuthAction::Function { function_name }
                if function_name.eq_ignore_ascii_case("load_extension") =>
            {
                Authorization::Deny
            }
            _ => Authorization::Allow,
        }
    }

    fn run_job(conn: &Connection, job: &Job, limits: &Limits) -> Result<Vec<Outcome>, String> {
        let deadline = Instant::now() + limits.timeout;
        conn.progress_handler(PROGRESS_STEP, Some(move || Instant::now() >= deadline));
        let result = run_statements(conn, job, limits).map_err(|e| describe(&e, limits));
        conn.progress_handler(0, None::<fn() -> bool>);
        // A failed transaction, or a statement that ran `BEGIN` by itself, must not
        // leave a transaction open for whichever resource's job comes next.
        if !conn.is_autocommit() {
            let _ = conn.execute_batch("ROLLBACK");
        }
        result
    }

    /// Why a job stopped.
    enum Failure {
        Sql(rusqlite::Error),
        Message(String),
    }

    impl From<rusqlite::Error> for Failure {
        fn from(error: rusqlite::Error) -> Self {
            Failure::Sql(error)
        }
    }

    fn describe(failure: &Failure, limits: &Limits) -> String {
        match failure {
            Failure::Message(message) => message.clone(),
            Failure::Sql(error) => match error.sqlite_error_code() {
                Some(ErrorCode::OperationInterrupted) => format!(
                    "timed out after {} ms (sql_timeout)",
                    limits.timeout.as_millis()
                ),
                Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {
                    format!("the database is locked by another connection: {error}")
                }
                _ => error.to_string(),
            },
        }
    }

    fn run_statements(
        conn: &Connection,
        job: &Job,
        limits: &Limits,
    ) -> Result<Vec<Outcome>, Failure> {
        // The row and byte limits cover the whole job, not each statement of it.
        let mut budget = Budget {
            rows: limits.max_rows,
            bytes: limits.max_result_bytes,
            limits,
        };
        if job.transaction {
            conn.execute_batch("BEGIN IMMEDIATE")?;
        }
        let mut outcomes = Vec::with_capacity(job.statements.len());
        for (index, statement) in job.statements.iter().enumerate() {
            let outcome = run_statement(conn, statement, &mut budget).map_err(|failure| {
                if !job.transaction {
                    return failure;
                }
                let text = match &failure {
                    Failure::Sql(error) if is_timeout(error) => return failure,
                    other => describe(other, limits),
                };
                Failure::Message(format!("statement {}: {text}", index + 1))
            })?;
            outcomes.push(outcome);
        }
        if job.transaction {
            conn.execute_batch("COMMIT")?;
        }
        Ok(outcomes)
    }

    fn is_timeout(error: &rusqlite::Error) -> bool {
        error.sqlite_error_code() == Some(ErrorCode::OperationInterrupted)
    }

    /// What is left of a job's result limits.
    struct Budget<'a> {
        rows: usize,
        bytes: usize,
        limits: &'a Limits,
    }

    impl Budget<'_> {
        fn take_row(&mut self) -> Result<(), Failure> {
            match self.rows.checked_sub(1) {
                Some(left) => {
                    self.rows = left;
                    Ok(())
                }
                None => Err(Failure::Message(format!(
                    "the result has more than {} rows (sql_max_rows)",
                    self.limits.max_rows
                ))),
            }
        }

        fn take_bytes(&mut self, count: usize) -> Result<(), Failure> {
            match self.bytes.checked_sub(count) {
                Some(left) => {
                    self.bytes = left;
                    Ok(())
                }
                None => Err(Failure::Message(format!(
                    "the result is larger than {} bytes (sql_max_result_bytes)",
                    self.limits.max_result_bytes
                ))),
            }
        }
    }

    fn run_statement(
        conn: &Connection,
        statement: &Statement,
        budget: &mut Budget<'_>,
    ) -> Result<Outcome, Failure> {
        let changes_before = conn.total_changes();
        let mut prepared = conn.prepare(&statement.sql)?;
        let expected = prepared.parameter_count();
        let given = statement.params.len();
        if expected != given {
            return Err(Failure::Message(format!(
                "the statement has {expected} parameter(s) but {given} were given \
                 (a nil at the end of the list is not counted: use DB.NULL or set params.n)"
            )));
        }
        for (index, value) in statement.params.iter().enumerate() {
            prepared.raw_bind_parameter(index + 1, value)?;
        }
        let columns: Vec<String> = prepared
            .column_names()
            .into_iter()
            .map(str::to_string)
            .collect();
        let mut rows = Vec::new();
        let mut cursor = prepared.raw_query();
        while let Some(row) = cursor.next()? {
            if !statement.wants_rows {
                continue;
            }
            budget.take_row()?;
            let mut values = Vec::with_capacity(columns.len());
            for column in 0..columns.len() {
                let value = match row.get_ref(column)? {
                    ValueRef::Null => SqlValue::Null,
                    ValueRef::Integer(i) => SqlValue::Integer(i),
                    ValueRef::Real(f) => SqlValue::Real(f),
                    ValueRef::Text(bytes) => match std::str::from_utf8(bytes) {
                        Ok(text) => SqlValue::Text(text.to_string()),
                        Err(_) => SqlValue::Blob(bytes.to_vec()),
                    },
                    ValueRef::Blob(bytes) => SqlValue::Blob(bytes.to_vec()),
                };
                budget.take_bytes(match &value {
                    SqlValue::Text(text) => text.len(),
                    SqlValue::Blob(bytes) => bytes.len(),
                    _ => 8,
                })?;
                values.push(value);
            }
            rows.push(values);
        }
        drop(cursor);
        if statement.wants_rows {
            return Ok(Outcome::Rows { columns, rows });
        }
        // `changes()` keeps its old value after a statement that changes no rows
        // (a SELECT, a CREATE TABLE), so only read it when something did change.
        let affected = if conn.total_changes() == changes_before {
            0
        } else {
            conn.changes()
        };
        Ok(Outcome::Done {
            affected,
            insert_id: conn.last_insert_rowid(),
        })
    }

    impl ToSql for SqlValue {
        fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
            Ok(ToSqlOutput::Borrowed(match self {
                SqlValue::Null => ValueRef::Null,
                SqlValue::Integer(i) => ValueRef::Integer(*i),
                SqlValue::Real(f) => ValueRef::Real(*f),
                SqlValue::Text(text) => ValueRef::Text(text.as_bytes()),
                SqlValue::Blob(bytes) => ValueRef::Blob(bytes),
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_strings() {
        assert_eq!(parse_connection(":memory:"), Ok(Target::Memory));
        assert_eq!(parse_connection("sqlite::memory:"), Ok(Target::Memory));
        assert_eq!(
            parse_connection(" data/sixm.db "),
            Ok(Target::File("data/sixm.db".to_string()))
        );
        assert_eq!(
            parse_connection("sqlite://data/sixm.db"),
            Ok(Target::File("data/sixm.db".to_string()))
        );
        assert_eq!(
            parse_connection("SQLITE:C:\\sixm\\data.db"),
            Ok(Target::File("C:\\sixm\\data.db".to_string()))
        );
        assert_eq!(
            parse_connection("C:\\sixm\\data.db"),
            Ok(Target::File("C:\\sixm\\data.db".to_string()))
        );
        assert!(parse_connection("").is_err());
        assert!(parse_connection("sqlite:").is_err());
    }

    #[test]
    fn an_unsupported_database_is_refused_without_repeating_its_credentials() {
        let error = parse_connection("mysql://root:hunter2@db.internal/sixm").unwrap_err();
        assert!(error.contains("mysql"), "{error}");
        assert!(!error.contains("hunter2"), "{error}");
        assert!(!error.contains("db.internal"), "{error}");
    }
}
