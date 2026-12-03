//! The `DB` script API, end to end: a real server, a resource whose server
//! script talks to an SQLite database, and what that script printed.

#![cfg(feature = "sqlite")]

use std::cell::RefCell;
use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use sixm_server::app::{App, AppOptions};
use sixm_server::logger::Logger;

/// Run a test body on the single-threaded runtime the server needs.
fn run<F: Future<Output = ()>>(body: F) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, body);
}

fn temp_dir() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("sixm-db-test-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A server running one resource, `store`, whose server script is `script`.
struct Harness {
    app: App,
    dir: PathBuf,
    log: Rc<RefCell<Vec<String>>>,
}

impl Harness {
    /// `config` is added to a minimal `server.cfg`; an in-memory database is
    /// the usual `sql_connection ":memory:"`.
    async fn boot(config: &str, script: &str) -> Harness {
        Self::boot_in(temp_dir(), config, script).await
    }

    async fn boot_in(dir: PathBuf, config: &str, script: &str) -> Harness {
        let store = dir.join("resources/store");
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(
            store.join("manifest.lua"),
            "name 'store'\nserver_script 'server.lua'\n",
        )
        .unwrap();
        std::fs::write(store.join("server.lua"), script).unwrap();
        let config_path = dir.join("server.cfg");
        std::fs::write(
            &config_path,
            format!("endpoint_add_tcp \"127.0.0.1:0\"\nsv_tickrate 100\n{config}\nensure store\n"),
        )
        .unwrap();

        let (logger, log) = Logger::capture();
        let app = App::start(AppOptions {
            config_path: Some(config_path),
            resources_dir: dir.join("resources"),
            port: None,
            logger,
        })
        .await
        .unwrap();
        Harness { app, dir, log }
    }

    fn lines(&self) -> Vec<String> {
        self.log.borrow().clone()
    }

    fn has(&self, needle: &str) -> bool {
        self.log.borrow().iter().any(|l| l.contains(needle))
    }

    /// Wait until a log line contains `needle`, and return that line.
    async fn line(&self, needle: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let found = self
                .log
                .borrow()
                .iter()
                .find(|l| l.contains(needle))
                .cloned();
            if let Some(line) = found {
                return line;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for \"{needle}\" in {:#?}",
                self.lines()
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn errors(&self) -> Vec<String> {
        self.lines()
            .into_iter()
            .filter(|l| l.contains("ERROR"))
            .collect()
    }

    async fn stop(&self) {
        self.app.stop("Test over.").await;
    }

    async fn shutdown(self) {
        self.stop().await;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const MEMORY: &str = "sql_connection \":memory:\"";

#[test]
fn statements_run_off_the_tick_loop_and_answer_through_callbacks() {
    run(async {
        let h = Harness::boot(
            MEMORY,
            r#"
            print('ready ' .. tostring(DB.ready()))
            DB.execute('CREATE TABLE players (id INTEGER PRIMARY KEY, name TEXT, cash INTEGER, note TEXT)', nil,
              function(err, result)
                print('create ' .. tostring(err) .. ' ' .. result.affected)
              end)
            print('the call returned before its answer')
            DB.execute('INSERT INTO players (name, cash, note) VALUES (?, ?, ?)', { 'Alice', 250, DB.NULL },
              function(err, result)
                print('insert ' .. tostring(err) .. ' affected=' .. result.affected .. ' id=' .. result.insertId)
              end)
            DB.execute('INSERT INTO players (name, cash) VALUES (?, ?)', { 'Bob', 9007199254740993 })
            -- No parameter table, callback in its place.
            DB.query('SELECT id, name, cash, note FROM players ORDER BY id', function(err, rows)
              -- A callback is its own thread: it may Wait.
              Wait(20)
              print(('rows %s n=%d %s/%d/%s %s/%d'):format(tostring(err), #rows,
                rows[1].name, rows[1].cash, tostring(rows[1].note), rows[2].name, rows[2].cash))
              print('integer ' .. math.type(rows[2].cash))
            end)
            DB.execute('UPDATE players SET cash = cash + 1', nil, function(_, result)
              print('update affected=' .. result.affected)
            end)
            "#,
        )
        .await;
        h.line("database ready (SQLite)").await;
        h.line("ready true").await;
        h.line("create nil 0").await;
        h.line("insert nil affected=1 id=1").await;
        h.line("rows nil n=2 Alice/250/nil Bob/9007199254740993")
            .await;
        h.line("integer integer").await;
        h.line("update affected=2").await;

        let lines = h.lines();
        let position = |needle: &str| lines.iter().position(|l| l.contains(needle)).unwrap();
        assert!(position("the call returned before its answer") < position("create nil 0"));
        assert_eq!(h.errors(), Vec::<String>::new());
        h.shutdown().await;
    });
}

#[test]
fn parameters_keep_their_types_and_a_trailing_null_needs_to_be_explicit() {
    run(async {
        let h = Harness::boot(
            MEMORY,
            r#"
            CreateThread(function()
              local row = DB.await.query(
                'SELECT ? AS i, ? AS f, ? AS s, ? AS yes, ? AS no, ? AS gap, ? AS last, typeof(?) AS blob',
                { 7, 1.5, 'text', true, false, nil, 'end', '\255\254' })[1]
              print(('types %s %s %s %s %s %s %s %s'):format(math.type(row.i), math.type(row.f), row.s,
                row.yes, row.no, tostring(row.gap), row.last, row.blob))

              -- { 1, nil }: the nil at the end cannot be seen, so one parameter is missing.
              local ok, err = pcall(DB.await.query, 'SELECT ? AS a, ? AS b', { 1, nil })
              print('trailing nil: ' .. tostring(ok) .. ' ' .. err)
              local sentinel = DB.await.query('SELECT ? AS a, ? AS b', { 1, DB.NULL })[1]
              print('sentinel ' .. sentinel.a .. ' ' .. tostring(sentinel.b))
              local counted = DB.await.query('SELECT ? AS a, ? AS b', { 1, nil, n = 2 })[1]
              print('counted ' .. counted.a .. ' ' .. tostring(counted.b))
              local packed = DB.await.query('SELECT ? AS a, ? AS b', table.pack(nil, nil))
              print('packed ' .. #packed .. ' ' .. tostring(packed[1].a))

              ok, err = pcall(DB.await.query, 'SELECT ?', { function() end })
              print('bad parameter: ' .. err)
              ok, err = pcall(DB.query, 42)
              print('bad sql: ' .. err)
              ok, err = pcall(DB.query, 'SELECT 1', 'not a table')
              print('bad params: ' .. err)
              print('done')
            end)
            "#,
        )
        .await;
        h.line("done").await;
        h.line("types integer float text 1 0 nil end blob").await;
        let trailing = h.line("trailing nil:").await;
        assert!(
            trailing.contains("false") && trailing.contains("2 parameter(s) but 1 were given"),
            "{trailing}"
        );
        assert!(trailing.contains("DB.NULL"), "{trailing}");
        h.line("sentinel 1 nil").await;
        h.line("counted 1 nil").await;
        h.line("packed 1 nil").await;
        let bad = h.line("bad parameter:").await;
        assert!(bad.contains("parameter 1 is a function"), "{bad}");
        // Misuse points at the script's own line, like any Lua error.
        let bad = h.line("bad sql:").await;
        assert!(
            bad.contains("DB.query expects the SQL as a string, got number"),
            "{bad}"
        );
        let bad = h.line("bad params:").await;
        assert!(bad.contains("expects the parameters as a table"), "{bad}");
        assert_eq!(h.errors(), Vec::<String>::new());
        h.shutdown().await;
    });
}

#[test]
fn await_returns_the_result_and_raises_the_error() {
    run(async {
        let h = Harness::boot(
            MEMORY,
            r#"
            local ok, err = pcall(DB.await.query, 'SELECT 1')
            print('top level: ' .. tostring(ok) .. ' ' .. err)

            RegisterCommand('bank', function(source)
              DB.await.execute('CREATE TABLE accounts (owner TEXT PRIMARY KEY, balance INTEGER NOT NULL)')
              local result = DB.await.execute('INSERT INTO accounts VALUES (?, ?)', { 'alice', 100 })
              print('inserted ' .. result.affected)
              local rows = DB.await.query('SELECT balance FROM accounts WHERE owner = ?', { 'alice' })
              print('balance ' .. rows[1].balance)

              local ok, err = pcall(function()
                DB.await.execute('INSERT INTO accounts VALUES (?, ?)', { 'alice', 5 })
              end)
              print('duplicate: ' .. tostring(ok) .. ' ' .. err)
              ok, err = pcall(DB.await.query, 'SELEKT 1')
              print('syntax: ' .. tostring(ok) .. ' ' .. err)
              DB.query('SELECT * FROM missing', nil, function(err, rows)
                print('callback error: ' .. err .. ' rows=' .. tostring(rows))
                -- The callback sees the `source` of the code that made the call.
                print('source ' .. tostring(source) .. ' ' .. tostring(_G.source))
              end)
            end)
            "#,
        )
        .await;
        let top = h.line("top level:").await;
        assert!(
            top.contains("false") && top.contains("can only be called where Wait can"),
            "{top}"
        );
        assert!(h.app.resources.execute_command("bank", 0));
        h.line("inserted 1").await;
        h.line("balance 100").await;
        let duplicate = h.line("duplicate:").await;
        assert!(
            duplicate.contains("false") && duplicate.contains("UNIQUE constraint failed"),
            "{duplicate}"
        );
        // Raised at the script's own line.
        assert!(duplicate.contains("@store/server.lua:"), "{duplicate}");
        let syntax = h.line("syntax:").await;
        assert!(
            syntax.contains("false") && syntax.contains("SELEKT"),
            "{syntax}"
        );
        let callback = h.line("callback error:").await;
        assert!(
            callback.contains("no such table: missing") && callback.contains("rows=nil"),
            "{callback}"
        );
        h.line("source 0 0").await;
        assert_eq!(h.errors(), Vec::<String>::new());
        h.shutdown().await;
    });
}

#[test]
fn a_transaction_is_all_or_nothing() {
    run(async {
        let h = Harness::boot(
            MEMORY,
            r#"
            CreateThread(function()
              DB.await.execute('CREATE TABLE accounts (owner TEXT PRIMARY KEY, balance INTEGER NOT NULL CHECK (balance >= 0))')
              local results = DB.await.transaction(function(tx)
                tx.execute('INSERT INTO accounts VALUES (?, ?)', { 'alice', 100 })
                tx:execute('INSERT INTO accounts VALUES (?, ?)', { 'bob', 20 })
                tx.query('SELECT COUNT(*) AS n FROM accounts')
              end)
              print(('committed %d %d %d'):format(#results, results[2].affected, results[3][1].n))

              -- Bob cannot pay 50: the first UPDATE must be undone too.
              DB.transaction(function(tx)
                tx.execute('UPDATE accounts SET balance = balance + 50 WHERE owner = ?', { 'alice' })
                tx.execute('UPDATE accounts SET balance = balance - 50 WHERE owner = ?', { 'bob' })
              end, function(err, results)
                print('failed: ' .. err .. ' results=' .. tostring(results))
                local rows = DB.await.query('SELECT owner, balance FROM accounts ORDER BY owner')
                print(('after %s=%d %s=%d'):format(rows[1].owner, rows[1].balance, rows[2].owner, rows[2].balance))

                -- A BEGIN sent by itself ends with its call: it cannot leak into later calls,
                -- which may come from another resource.
                DB.await.execute('BEGIN')
                DB.await.execute("INSERT INTO accounts VALUES ('carol', 1)")
                local ok, err = pcall(DB.await.execute, 'ROLLBACK')
                print('stray BEGIN: ' .. tostring(ok) .. ' ' .. err)
                print('carol stays ' .. DB.await.query('SELECT COUNT(*) AS n FROM accounts')[1].n)

                local late
                local ok, err = pcall(DB.await.transaction, function(tx) late = tx end)
                print('empty ' .. tostring(ok) .. ' ' .. #err)
                ok, err = pcall(late.execute, 'SELECT 1')
                print('late: ' .. err)
                ok, err = pcall(DB.transaction, function() error('changed my mind', 0) end)
                print('body error: ' .. err)
              end)
            end)
            "#,
        )
        .await;
        h.line("committed 3 1 2").await;
        let failed = h.line("failed:").await;
        assert!(
            failed.contains("statement 2") && failed.contains("CHECK constraint failed"),
            "{failed}"
        );
        assert!(failed.contains("results=nil"), "{failed}");
        h.line("after alice=100 bob=20").await;
        let stray = h.line("stray BEGIN:").await;
        assert!(
            stray.contains("false") && stray.contains("no transaction is active"),
            "{stray}"
        );
        h.line("carol stays 3").await;
        h.line("empty true 0").await;
        let late = h.line("late:").await;
        assert!(late.contains("the transaction was already sent"), "{late}");
        h.line("body error: changed my mind").await;
        assert_eq!(h.errors(), Vec::<String>::new());
        h.shutdown().await;
    });
}

#[test]
fn limits_stop_a_greedy_statement_and_a_greedy_resource() {
    run(async {
        let h = Harness::boot(
            "sql_connection \":memory:\"\nsql_max_rows 100\nsql_max_result_bytes 4096\n\
             sql_timeout 150\nsql_max_pending 3",
            r#"
            local numbers = 'WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < %d) '
            CreateThread(function()
              print('100 rows: ' .. #DB.await.query(numbers:format(100) .. 'SELECT i FROM n'))
              local ok, err = pcall(DB.await.query, numbers:format(101) .. 'SELECT i FROM n')
              print('101 rows: ' .. err)
              ok, err = pcall(DB.await.query, "SELECT printf('%5000s', 'x') AS big")
              print('big: ' .. err)
              -- The same statement through execute returns no rows, so no limit applies.
              print('execute: ' .. DB.await.execute(numbers:format(101) .. 'SELECT i FROM n').affected)

              local started = os.clock()
              ok, err = pcall(DB.await.query, 'WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT COUNT(*) FROM n')
              print('endless: ' .. err)
              -- The database still works afterwards.
              print('alive ' .. DB.await.query('SELECT 1 AS one')[1].one)

              local answered = 0
              for i = 1, 3 do
                DB.query('SELECT 1', nil, function() answered = answered + 1 end)
              end
              ok, err = pcall(DB.query, 'SELECT 1')
              print('fourth: ' .. tostring(ok) .. ' ' .. err)
              while answered < 3 do Wait(0) end
              -- Answered calls free their place.
              print('again ' .. DB.await.query('SELECT 2 AS two')[1].two)
            end)
            "#,
        )
        .await;
        h.line("100 rows: 100").await;
        let rows = h.line("101 rows:").await;
        assert!(rows.contains("more than 100 rows (sql_max_rows)"), "{rows}");
        let big = h.line("big:").await;
        assert!(
            big.contains("larger than 4096 bytes (sql_max_result_bytes)"),
            "{big}"
        );
        h.line("execute: 0").await;
        let endless = h.line("endless:").await;
        assert!(
            endless.contains("timed out after 150 ms (sql_timeout)"),
            "{endless}"
        );
        h.line("alive 1").await;
        let fourth = h.line("fourth:").await;
        assert!(
            fourth.contains("false") && fourth.contains("already has 3 calls waiting"),
            "{fourth}"
        );
        h.line("again 2").await;
        assert_eq!(h.errors(), Vec::<String>::new());
        h.shutdown().await;
    });
}

#[test]
fn sql_cannot_reach_other_files() {
    run(async {
        let dir = temp_dir();
        let h = Harness::boot_in(
            dir.clone(),
            "sql_connection \"data.db\"",
            r#"
            CreateThread(function()
              DB.await.execute('CREATE TABLE t (v TEXT)')
              DB.await.execute("INSERT INTO t VALUES ('kept')")
              local ok, err = pcall(DB.await.execute, "ATTACH DATABASE 'stolen.db' AS other")
              print('attach: ' .. tostring(ok) .. ' ' .. tostring(err))
              ok, err = pcall(DB.await.execute, "VACUUM INTO 'copy.db'")
              print('vacuum into: ' .. tostring(ok) .. ' ' .. tostring(err))
              ok, err = pcall(DB.await.query, "SELECT load_extension('evil')")
              print('extension: ' .. tostring(ok) .. ' ' .. tostring(err))
              ok, err = pcall(DB.await.execute, 'VACUUM')
              print('vacuum: ' .. tostring(ok))
              print('still ' .. DB.await.query('SELECT v FROM t')[1].v)
            end)
            "#,
        )
        .await;
        let attach = h.line("attach:").await;
        assert!(attach.contains("false"), "{attach}");
        let vacuum_into = h.line("vacuum into:").await;
        assert!(vacuum_into.contains("false"), "{vacuum_into}");
        let extension = h.line("extension:").await;
        assert!(extension.contains("false"), "{extension}");
        h.line("vacuum: true").await;
        h.line("still kept").await;
        // A relative sql_connection is a file next to server.cfg, and nothing else appeared.
        assert!(dir.join("data.db").is_file());
        assert!(!dir.join("stolen.db").exists());
        assert!(!dir.join("copy.db").exists());
        assert!(!dir.join("resources/store/stolen.db").exists());
        h.shutdown().await;
    });
}

#[test]
fn data_survives_a_server_restart() {
    run(async {
        let dir = temp_dir();
        let script = r#"
            CreateThread(function()
              DB.await.execute('CREATE TABLE IF NOT EXISTS visits (at INTEGER)')
              DB.await.execute('INSERT INTO visits VALUES (?)', { os.time() })
              print('visits ' .. DB.await.query('SELECT COUNT(*) AS n FROM visits')[1].n)
            end)
        "#;
        let first = Harness::boot_in(dir.clone(), "sql_connection \"sixm.db\"", script).await;
        first.line("visits 1").await;
        first.stop().await;
        drop(first);

        let second = Harness::boot_in(dir, "sql_connection \"sqlite:sixm.db\"", script).await;
        second.line("visits 2").await;
        second.shutdown().await;
    });
}

#[test]
fn the_connection_setting_is_never_a_convar() {
    run(async {
        let h = Harness::boot(
            "set sql_connection \":memory:\"\nset sql_max_rows 5\nset visible yes",
            r#"
            print('convars ' .. GetConvar('sql_connection', 'hidden') .. ' ' .. GetConvar('sql_max_rows', 'hidden')
              .. ' ' .. GetConvar('visible', 'hidden'))
            CreateThread(function()
              -- Both settings took effect all the same.
              local ok, err = pcall(DB.await.query, 'SELECT 1 UNION SELECT 2 UNION SELECT 3 UNION SELECT 4 UNION SELECT 5 UNION SELECT 6')
              print('applied: ' .. tostring(ok) .. ' ' .. tostring(err))
            end)
            "#,
        )
        .await;
        h.line("convars hidden hidden yes").await;
        let applied = h.line("applied:").await;
        assert!(applied.contains("more than 5 rows"), "{applied}");
        h.shutdown().await;
    });
}

#[test]
fn without_a_database_the_api_says_so() {
    run(async {
        let h = Harness::boot(
            "",
            r#"
            print('ready ' .. tostring(DB.ready()))
            local ok, err = pcall(DB.execute, 'CREATE TABLE t (v)')
            print('execute: ' .. tostring(ok) .. ' ' .. err)
            CreateThread(function()
              local ok, err = pcall(DB.await.query, 'SELECT 1')
              print('await: ' .. tostring(ok) .. ' ' .. err)
            end)
            "#,
        )
        .await;
        h.line("ready false").await;
        let execute = h.line("execute:").await;
        assert!(
            execute.contains("false") && execute.contains("no database is available"),
            "{execute}"
        );
        let awaited = h.line("await:").await;
        assert!(awaited.contains("no database is available"), "{awaited}");
        assert_eq!(h.errors(), Vec::<String>::new());
        h.shutdown().await;
    });
}

#[test]
fn a_database_that_cannot_be_opened_is_reported_and_the_server_still_starts() {
    run(async {
        let h = Harness::boot(
            "sql_connection \"mysql://root:hunter2@db.internal/sixm\"",
            "print('ready ' .. tostring(DB.ready()))",
        )
        .await;
        h.line("ready false").await;
        let errors = h.errors();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("database not available"), "{errors:?}");
        assert!(errors[0].contains("only SQLite is supported"), "{errors:?}");
        assert!(!h.has("hunter2"), "{:?}", h.lines());
        h.shutdown().await;
    });
}

#[test]
fn a_failure_nobody_listens_for_is_logged() {
    run(async {
        let h = Harness::boot(
            MEMORY,
            r#"
            DB.execute('INSERT INTO nowhere VALUES (1)')
            DB.query('SELECT 1', nil, function() error('callback broke') end)
            "#,
        )
        .await;
        let failed = h.line("no such table: nowhere").await;
        assert!(
            failed.contains("ERROR") && failed.contains("[store] db:"),
            "{failed}"
        );
        let broke = h.line("callback broke").await;
        assert!(
            broke.contains("ERROR") && broke.contains("[store] db:"),
            "{broke}"
        );
        h.shutdown().await;
    });
}

#[test]
fn a_stopped_resource_gets_no_answers_and_a_restarted_one_starts_clean() {
    run(async {
        let h = Harness::boot(
            "sql_connection \":memory:\"\nsql_timeout 150\nsql_max_pending 2",
            r#"
            -- Two calls that keep the worker busy until the timeout: the resource is at its limit.
            local endless = 'WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT COUNT(*) FROM n'
            DB.query(endless, nil, function(err) print('ANSWERED ' .. tostring(err)) end)
            DB.query(endless, nil, function(err) print('ANSWERED ' .. tostring(err)) end)
            print('queued')
            RegisterCommand('probe', function()
              DB.query('SELECT 1 AS one', nil, function(err, rows) print('probe ' .. tostring(err) .. ' ' .. rows[1].one) end)
            end)
            "#,
        )
        .await;
        h.line("queued").await;
        // Restart while both calls are still waiting. The new instance queues two more.
        assert!(h.app.resources.restart("store"));
        // The worker runs the four calls one after another, 150 ms each. The first
        // instance's two answers go nowhere; the second instance gets its own two.
        let answered = || h.lines().iter().filter(|l| l.contains("ANSWERED")).count();
        let deadline = Instant::now() + Duration::from_secs(10);
        while answered() < 2 {
            assert!(Instant::now() < deadline, "{:#?}", h.lines());
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(answered(), 2, "{:#?}", h.lines());
        // And its count of waiting calls is its own: it is not stuck at the limit.
        assert!(h.app.resources.execute_command("probe", 0));
        h.line("probe nil 1").await;
        assert_eq!(h.errors(), Vec::<String>::new());
        h.shutdown().await;
    });
}

#[test]
fn one_call_is_one_statement() {
    run(async {
        let h = Harness::boot(
            MEMORY,
            r#"
            CreateThread(function()
              DB.await.execute('CREATE TABLE t (v INTEGER)')
              local ok, err = pcall(DB.await.execute, 'INSERT INTO t VALUES (1); INSERT INTO t VALUES (2)')
              print('two: ' .. tostring(ok) .. ' ' .. tostring(err))
              print('rows ' .. DB.await.query('SELECT COUNT(*) AS n FROM t')[1].n)
            end)
            "#,
        )
        .await;
        let two = h.line("two:").await;
        assert!(
            two.contains("false") && two.contains("Multiple statements"),
            "{two}"
        );
        // Neither of them ran.
        h.line("rows 0").await;
        h.shutdown().await;
    });
}
