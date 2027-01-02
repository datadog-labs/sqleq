// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The Postgres engine (`--engine postgres`): run a pair on a private PostgreSQL cluster, where what
//! Postgres computes is the answer and nothing has to be emulated.
//!
//! The instance generator, the parameter analysis and the cut and nondeterminism rules are the ones
//! `test_pair` uses. What differs is where and how the statements run:
//!
//! * [`Server`] serves a copy of a cached template cluster from a fresh temp directory, on a unix
//!   socket there only, with one database per worker, and is gone when dropped or when the process
//!   dies.
//! * The DDL runs once per pair, inside a transaction rolled back at the end, so every constraint it
//!   declares is Postgres's to enforce and a generated row Postgres rejects is simply not there.
//!   Captured DDL is repaired only in ways that add no constraint: a schema it names is created, a
//!   table the rest of the DDL names by one schema is created there (unless the DDL creates a table
//!   of that name in that schema itself), a table the queries name by one schema is moved there, a
//!   type nothing declares is a `text` domain, and a column default that calls a function nothing
//!   declares is dropped ([`Timing::caveat`] reports the last two).
//! * The rows are generated for the tables as the catalog holds them once the DDL has run
//!   (`relation`): their own columns, each NOT NULL exactly where Postgres says, and every table
//!   that inherits from one the queries read (`descendants`). The cut and choice rules run again on
//!   what a scan of each table then reads (`scan_view`).
//! * Each trial loads its rows under a savepoint and runs each side under a nested one, so nothing is
//!   re-created per side, and a sequence is reset before each side that can write.
//! * Each placeholder is written in as a cast to the type Postgres infers for it, one type per `$N`
//!   across the pair.
//! * Results are read as Postgres's own text. Two bags of one size that differ only in spelling are
//!   compared again under Postgres `=`, so `2.0` and `2.00` are the same value.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::LazyLock;
use std::time::Instant;

use postgres::{Client, NoTls, SimpleQueryMessage};
use rand::rngs::StdRng;
use rand::seq::IndexedRandom;
use rand::{RngExt, SeedableRng};
use regex::Regex;

use crate::fuzz::constraints::{self, Fk, Pool};
use crate::fuzz::forms::{table_forms, RowData};
use crate::fuzz::gather::{self, Gather};
use crate::fuzz::gen::{
    self, array_element_type, beyond, cast_target, clocks, extended_scalars, like_pattern, randval, randval_cast,
    randval_col, randval_extended, randval_need, specials, CastTarget, Shape, Val,
};
use crate::fuzz::limits::{self, Count};
use crate::fuzz::links;
use crate::fuzz::literals;
use crate::fuzz::pair::{
    is_query, order_broken, order_witness, small_size, Config, Verdict, PATTERN_STREAM, SMALL_STREAM,
};

/// Seeds the literal trials' stream, apart from the full and the small trials' ones.
const LITERAL_STREAM: u64 = 0x11e7_e4a1_5eed_0b0d;
/// The stream the special-value trials draw from, apart from every other for the same reason.
const SPECIAL_STREAM: u64 = 0x5bec_1a15_5eed_0f0f;
/// The stream of the trials that draw the wider reading's literals, apart from every other too.
const WIDE_STREAM: u64 = 0x71de_11e7_5eed_0a0a;
/// The stream of the trials that bind a table's parameters to one of its rows, apart too.
const ROW_STREAM: u64 = 0x20b0_c0de_5eed_0c0c;
/// The stream of the trials that draw the extended values, apart from every other as well.
const EXTENDED_STREAM: u64 = 0xe87e_4ded_5eed_0e0e;
/// The stream of the trials that bind a parameter to NULL, apart from every other as well.
const NULL_STREAM: u64 = 0x0b1a_4c0d_5eed_0d0d;
/// The stream of the trials that draw by the schema's constraints, apart from every other too.
const CONSTRAINT_STREAM: u64 = 0xc0a5_7a1e_5eed_0101;

/// The block of trials a trial is in. Each block after the ordinary one is appended to the ones
/// before it and draws from a stream of its own, so adding one changes no earlier trial.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Block {
    /// The full and the small trials: [`Config::total_trials`].
    Ordinary,
    Literal,
    Special,
    Wide,
    Row,
    Extended,
    Null,
    Pattern,
    Constraint,
}

/// The block of trial `i`, given how many trials each block before the last has. Whatever is past
/// them is a constraint trial.
#[allow(clippy::too_many_arguments)]
fn trial_block(
    i: usize,
    ordinary: usize,
    literal: usize,
    special: usize,
    wide: usize,
    row: usize,
    extended: usize,
    null: usize,
    pattern: usize,
) -> Block {
    if i < ordinary {
        Block::Ordinary
    } else if i < ordinary + literal {
        Block::Literal
    } else if i < ordinary + literal + special {
        Block::Special
    } else if i < ordinary + literal + special + wide {
        Block::Wide
    } else if i < ordinary + literal + special + wide + row {
        Block::Row
    } else if i < ordinary + literal + special + wide + row + extended {
        Block::Extended
    } else if i < ordinary + literal + special + wide + row + extended + null {
        Block::Null
    } else if i < ordinary + literal + special + wide + row + extended + null + pattern {
        Block::Pattern
    } else {
        Block::Constraint
    }
}
use crate::fuzz::patterns as pat;
use crate::fuzz::schema::{parse_schema, Column, Schema, Table, VType};
use crate::fuzz::typing;

/// Contrib extensions captured schemas commonly use, installed into the template every worker
/// database is cloned from.
const EXTENSIONS: &[&str] = &[
    "citext",
    "pg_trgm",
    "uuid-ossp",
    "hstore",
    "pgcrypto",
    "ltree",
    "unaccent",
    "btree_gist",
    "btree_gin",
];

/// The Postgres major version verdicts are defined against.
pub const MAJOR: u32 = 17;

/// Bumped whenever what the cached template holds changes, so an old template is never reused.
const TEMPLATE_FORMAT: u32 = 4;

/// Where the Postgres binaries are: `$SQLEQ_PG_BIN` when it is set, else the PostgreSQL the build
/// fetched (`build.rs`) if it runs here, else the `postgres` on `PATH`.
///
/// The fetched one sits under `target/<profile>/postgresql/`, which this executable finds from its
/// own directory (`fetched_candidates`): `target/<profile>/` for a binary, a directory below it for
/// a test harness, or wherever a binary was copied together with that `postgresql/` directory. A
/// Linux build of it uses the system's own OpenSSL, libxml2, Kerberos, zstd and lz4, so on a machine
/// without one of them it cannot start, and `PATH` is tried instead.
pub fn bin_dir() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("SQLEQ_PG_BIN") {
        return Ok(PathBuf::from(dir));
    }
    let mut fetched_fails = None;
    if let Some(dir) = fetched() {
        match version(&dir) {
            Ok(_) => return Ok(dir),
            Err(e) => fetched_fails = Some(e),
        }
    }
    std::env::var_os("PATH")
        .and_then(|path| {
            std::env::split_paths(&path)
                .find(|d| d.join("postgres").is_file() && d.join("initdb").is_file())
        })
        .ok_or_else(|| match fetched_fails {
            Some(e) => format!(
                "the PostgreSQL the build fetched cannot run here ({e}), and none is on PATH: \
                 install the libraries it needs, or set SQLEQ_PG_BIN to a PostgreSQL {MAJOR}"
            ),
            None => format!(
                "no PostgreSQL {MAJOR} found: put one on PATH, or set SQLEQ_PG_BIN to the directory \
                 holding its `postgres` and `initdb` (a build from a checkout fetches one; an \
                 installed one does not)"
            ),
        })
}

/// The `bin` directory of the PostgreSQL the build fetched, if it can be found from here.
fn fetched() -> Option<PathBuf> {
    let rel = option_env!("SQLEQ_PG_FETCHED")?;
    let exe = std::env::current_exe().ok()?;
    let found = fetched_candidates(exe.parent()?, rel).find(|b| b.join("postgres").is_file());
    found
}

/// Where `rel`, the fetched PostgreSQL's `bin` under `target/<profile>/`, may be, seen from the
/// directory of an executable: in it, for a binary, and up to four levels above it, for a test
/// harness. Cargo puts a harness in `target/<profile>/deps/` up to 1.99, one level down, and in
/// `target/<profile>/build/<package>/<hash>/out/` from 1.100, four levels down.
fn fetched_candidates<'a>(dir: &'a Path, rel: &'a str) -> impl Iterator<Item = PathBuf> + 'a {
    dir.ancestors().take(5).map(move |d| d.join(rel))
}

/// The server's version (`17.11`), refusing any major but [`MAJOR`]: a verdict is a claim about one
/// version's semantics.
pub fn version(bin: &Path) -> Result<String, String> {
    let out = Command::new(bin.join("postgres"))
        .arg("--version")
        .output()
        .map_err(|e| format!("cannot run {}: {e}", bin.join("postgres").display()))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "{} does not start: {}",
            bin.join("postgres").display(),
            why.lines().next().unwrap_or("").trim()
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let ver = text
        .split_whitespace()
        .last()
        .unwrap_or("")
        .to_string();
    let major: Option<u32> = ver.split('.').next().and_then(|m| m.parse().ok());
    if major != Some(MAJOR) {
        return Err(format!(
            "sqleq-fuzz needs PostgreSQL {MAJOR}, and {} is `{}`",
            bin.join("postgres").display(),
            text.trim()
        ));
    }
    Ok(ver)
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let out = cmd.output().map_err(|e| format!("{:?}: {e}", cmd.get_program()))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{:?} failed: {}",
            cmd.get_program(),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// A fresh directory under the system temp dir, named for this process.
fn fresh_dir(prefix: &str) -> Result<PathBuf, String> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "{prefix}{}-{}-{nanos:x}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    Ok(dir)
}

/// The prefix of every directory a run serves a cluster from.
const RUN_PREFIX: &str = "sqleq-pg-";

/// Remove the run directories of processes that died without removing theirs (a timeout's kill):
/// those whose socket nothing answers on, left more than ten minutes ago.
fn sweep_stale_runs() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with(RUN_PREFIX) {
            continue;
        }
        let path = entry.path();
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > std::time::Duration::from_secs(600));
        let live = std::os::unix::net::UnixStream::connect(path.join(".s.PGSQL.5432")).is_ok();
        if old && !live {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// A postmaster serving `data` on a unix socket in `sock` only, run under a shell that stops it the
/// moment its stdin closes -- when the [`Postmaster`] is dropped, and equally when this process is
/// killed, which `pg_ctl`'s detached server would outlive.
struct Postmaster {
    supervisor: std::process::Child,
}

impl Postmaster {
    fn start(bin: &Path, data: &Path, sock: &Path, max_connections: usize) -> Result<Postmaster, String> {
        let log = std::fs::File::create(sock.join("server.log")).map_err(|e| e.to_string())?;
        let supervisor = Command::new("sh")
            .arg("-c")
            .arg(r#""$@" & pid=$!; read -r _; kill -INT "$pid" 2>/dev/null; wait "$pid""#)
            .arg("sh")
            .arg(bin.join("postgres"))
            .arg("-D")
            .arg(data)
            .args(["-c", "listen_addresses=", "-c"])
            .arg(format!("unix_socket_directories={}", sock.display()))
            .args([
                "-c",
                "port=5432",
                "-c",
                "fsync=off",
                "-c",
                "synchronous_commit=off",
                "-c",
                "full_page_writes=off",
                "-c",
                "jit=off",
                "-c",
                "dynamic_shared_memory_type=mmap",
                "-c",
                "shared_buffers=32MB",
                "-c",
                "TimeZone=UTC",
                "-c",
                "lc_messages=C",
                // Errors are the common case here -- a row a constraint refuses, a side Postgres
                // rejects -- so none is logged: a corpus run would otherwise write every failing
                // statement's text to the log.
                "-c",
                "log_min_messages=fatal",
                "-c",
                "log_min_error_statement=panic",
                // A pair's DDL creates every table, index and type in one transaction, which can
                // take more locks than the default lock table holds.
                "-c",
                "max_locks_per_transaction=1024",
                "-c",
            ])
            .arg(format!("max_connections={max_connections}"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(log)
            .spawn()
            .map_err(|e| format!("cannot start postgres: {e}"))?;
        let pm = Postmaster { supervisor };
        // Ready once a connection is accepted.
        let started = Instant::now();
        loop {
            if Client::connect(&conninfo(sock, "postgres"), NoTls).is_ok() {
                return Ok(pm);
            }
            if started.elapsed() > std::time::Duration::from_secs(30) {
                let log = std::fs::read_to_string(sock.join("server.log")).unwrap_or_default();
                return Err(format!("postgres did not start: {}", log.trim()));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

impl Drop for Postmaster {
    fn drop(&mut self) {
        drop(self.supervisor.stdin.take());
        let _ = self.supervisor.wait();
    }
}

fn conninfo(sock: &Path, db: &str) -> String {
    format!("host={} port=5432 user=postgres dbname={db}", sock.display())
}

/// The `uuid-ossp` functions core PostgreSQL can stand in for, defined under their own names where
/// the extension cannot load: the one a build carries may need a library the system lacks (the
/// fetched Linux build links OSSP's libuuid), and a schema that calls them must run on every build
/// alike. `gen_random_uuid()` draws a version-4 uuid as `uuid_generate_v4()` does. The time-based
/// `uuid_generate_v1()` and `uuid_generate_v1mc()` depend on the clock and a MAC address or a random
/// node, so no pair can depend on which value they give, only on its being fresh: they draw a random
/// uuid and mark it version 1, volatile as the extension's are. `uuid_generate_v3()` is RFC 4122's
/// name-based MD5 uuid, computed exactly; the namespace constants are RFC 4122's.
const UUID_OSSP_CORE: &str = "\
    CREATE FUNCTION uuid_generate_v4() RETURNS uuid LANGUAGE sql VOLATILE PARALLEL SAFE \
        AS 'SELECT gen_random_uuid()'; \
    CREATE FUNCTION uuid_generate_v1() RETURNS uuid LANGUAGE sql VOLATILE PARALLEL SAFE \
        AS $$SELECT overlay(gen_random_uuid()::text PLACING '1' FROM 15 FOR 1)::uuid$$; \
    CREATE FUNCTION uuid_generate_v1mc() RETURNS uuid LANGUAGE sql VOLATILE PARALLEL SAFE \
        AS $$SELECT overlay(gen_random_uuid()::text PLACING '1' FROM 15 FOR 1)::uuid$$; \
    CREATE FUNCTION uuid_generate_v3(namespace uuid, name text) RETURNS uuid LANGUAGE sql \
        IMMUTABLE STRICT PARALLEL SAFE AS $$ \
        SELECT (substr(h, 1, 12) || '3' || substr(h, 14, 3) \
                || to_hex((('x' || substr(h, 17, 1))::bit(4)::int & 3) | 8) || substr(h, 18))::uuid \
        FROM (SELECT md5(decode(replace(namespace::text, '-', ''), 'hex') \
                         || convert_to(name, 'UTF8')) AS h) AS s $$; \
    CREATE FUNCTION uuid_nil() RETURNS uuid LANGUAGE sql IMMUTABLE PARALLEL SAFE \
        AS $$SELECT '00000000-0000-0000-0000-000000000000'::uuid$$; \
    CREATE FUNCTION uuid_ns_dns() RETURNS uuid LANGUAGE sql IMMUTABLE PARALLEL SAFE \
        AS $$SELECT '6ba7b810-9dad-11d1-80b4-00c04fd430c8'::uuid$$; \
    CREATE FUNCTION uuid_ns_url() RETURNS uuid LANGUAGE sql IMMUTABLE PARALLEL SAFE \
        AS $$SELECT '6ba7b811-9dad-11d1-80b4-00c04fd430c8'::uuid$$; \
    CREATE FUNCTION uuid_ns_oid() RETURNS uuid LANGUAGE sql IMMUTABLE PARALLEL SAFE \
        AS $$SELECT '6ba7b812-9dad-11d1-80b4-00c04fd430c8'::uuid$$; \
    CREATE FUNCTION uuid_ns_x500() RETURNS uuid LANGUAGE sql IMMUTABLE PARALLEL SAFE \
        AS $$SELECT '6ba7b814-9dad-11d1-80b4-00c04fd430c8'::uuid$$;";

/// `uuid_generate_v5()`, RFC 4122's name-based SHA-1 uuid, computed exactly. Core PostgreSQL has no
/// SHA-1, so this is defined beside [`UUID_OSSP_CORE`] only where pgcrypto's `digest` loaded.
const UUID_OSSP_V5: &str = "\
    CREATE FUNCTION uuid_generate_v5(namespace uuid, name text) RETURNS uuid LANGUAGE sql \
        IMMUTABLE STRICT PARALLEL SAFE AS $$ \
        SELECT (substr(h, 1, 12) || '5' || substr(h, 14, 3) \
                || to_hex((('x' || substr(h, 17, 1))::bit(4)::int & 3) | 8) || substr(h, 18, 15))::uuid \
        FROM (SELECT encode(public.digest(decode(replace(namespace::text, '-', ''), 'hex') \
                                          || convert_to(name, 'UTF8'), 'sha1'), 'hex') AS h) AS s $$;";

/// The functions of the extensions [`EXTENSIONS`] installs that a build may be unable to load, by
/// extension. A column default that calls one is dropped like one calling a function nothing
/// declares, and a pair no trial could then run says so instead of failing.
const EXTENSION_FUNCTIONS: &[(&str, &[&str])] = &[(
    "uuid-ossp",
    &[
        "uuid_generate_v1",
        "uuid_generate_v1mc",
        "uuid_generate_v3",
        "uuid_generate_v4",
        "uuid_generate_v5",
        "uuid_nil",
        "uuid_ns_dns",
        "uuid_ns_url",
        "uuid_ns_oid",
        "uuid_ns_x500",
    ],
)];

/// The extension a function belongs to, if it is one of [`EXTENSION_FUNCTIONS`], by its unqualified
/// name.
fn extension_of(function: &str) -> Option<&'static str> {
    let bare = function.rsplit('.').next().unwrap_or(function).trim_matches('"');
    EXTENSION_FUNCTIONS
        .iter()
        .find(|(_, fs)| fs.iter().any(|f| f.eq_ignore_ascii_case(bare)))
        .map(|(ext, _)| *ext)
}

/// The functions every read of the transaction clock becomes ([`pat::clock_reads`]), one per type a
/// read can have, each the instant the setting `sqleq.clock` holds -- the one a trial sets -- as
/// Postgres derives that type from the transaction's start in the UTC session.
const CLOCK_FUNCTIONS: &str = "\
    CREATE SCHEMA sqleq_clock; \
    CREATE FUNCTION sqleq_clock.now() RETURNS timestamptz LANGUAGE sql STABLE PARALLEL SAFE \
        AS $$SELECT current_setting('sqleq.clock')::timestamptz$$; \
    CREATE FUNCTION sqleq_clock.local_ts() RETURNS timestamp LANGUAGE sql STABLE PARALLEL SAFE \
        AS $$SELECT sqleq_clock.now()::timestamp$$; \
    CREATE FUNCTION sqleq_clock.today() RETURNS date LANGUAGE sql STABLE PARALLEL SAFE \
        AS $$SELECT sqleq_clock.now()::date$$; \
    CREATE FUNCTION sqleq_clock.time_tz() RETURNS timetz LANGUAGE sql STABLE PARALLEL SAFE \
        AS $$SELECT sqleq_clock.now()::timetz$$; \
    CREATE FUNCTION sqleq_clock.local_time() RETURNS time LANGUAGE sql STABLE PARALLEL SAFE \
        AS $$SELECT sqleq_clock.now()::time$$;";

/// The template every run copies: an initialised cluster whose `sqleq_tmpl` database carries
/// [`EXTENSIONS`]. Built once per Postgres version, under `$SQLEQ_PG_CACHE` (default
/// `~/.cache/sqleq`), and renamed into place whole, so two processes building it at once each get a
/// complete one.
fn template(bin: &Path, ver: &str) -> Result<PathBuf, String> {
    let cache = match std::env::var_os("SQLEQ_PG_CACHE") {
        Some(d) => PathBuf::from(d),
        None => std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
            .ok_or("no cache directory: set SQLEQ_PG_CACHE")?
            .join("sqleq"),
    };
    // Keyed by where the binaries are too: two builds of one version can be configured differently.
    let place = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::fs::canonicalize(bin).unwrap_or_else(|_| bin.to_path_buf()).hash(&mut h);
        h.finish()
    };
    let dir = cache.join(format!("pg-template-{ver}-v{TEMPLATE_FORMAT}-{place:016x}"));
    if dir.join("PG_VERSION").is_file() {
        return Ok(dir);
    }
    std::fs::create_dir_all(&cache).map_err(|e| format!("cannot create {}: {e}", cache.display()))?;
    let work = fresh_dir(RUN_PREFIX)?;
    let built = (|| {
        let data = work.join("data");
        run(Command::new(bin.join("initdb")).arg("-D").arg(&data).args([
            "--locale=C",
            "--encoding=UTF8",
            "-A",
            "trust",
            "-U",
            "postgres",
            "--no-sync",
            "-N",
        ]))?;
        {
            let _pm = Postmaster::start(bin, &data, &work, 8)?;
            let mut admin = Client::connect(&conninfo(&work, "postgres"), NoTls).map_err(|e| e.to_string())?;
            admin
                .batch_execute("CREATE DATABASE sqleq_tmpl")
                .map_err(|e| msg(&e))?;
            let mut t = Client::connect(&conninfo(&work, "sqleq_tmpl"), NoTls).map_err(|e| e.to_string())?;
            for ext in EXTENSIONS {
                // An install that lacks one leaves only the pairs that use it without a schema.
                let _ = t.batch_execute(&format!("CREATE EXTENSION IF NOT EXISTS \"{ext}\""));
            }
            let has_uuid = t
                .query_one("SELECT to_regprocedure('uuid_generate_v4()') IS NOT NULL", &[])
                .map(|r| r.get::<_, bool>(0))
                .unwrap_or(true);
            if !has_uuid {
                t.batch_execute(UUID_OSSP_CORE).map_err(|e| msg(&e))?;
                let has_digest = t
                    .query_one("SELECT to_regprocedure('public.digest(bytea,text)') IS NOT NULL", &[])
                    .map(|r| r.get::<_, bool>(0))
                    .unwrap_or(false);
                if has_digest {
                    t.batch_execute(UUID_OSSP_V5).map_err(|e| msg(&e))?;
                }
            }
            t.batch_execute(&format!("SET sqleq.clock = '{}'; {CLOCK_FUNCTIONS}", clocks()[1]))
                .map_err(|e| msg(&e))?;
        }
        let staged = cache.join(format!(
            "{}.{}",
            dir.file_name().unwrap().to_string_lossy(),
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&staged);
        std::fs::rename(&data, &staged).or_else(|_| copy_dir(&data, &staged)).map_err(|e| e.to_string())?;
        if std::fs::rename(&staged, &dir).is_err() {
            // Another process put a template in place first; theirs serves as well as ours.
            let _ = std::fs::remove_dir_all(&staged);
        }
        Ok::<(), String>(())
    })();
    let _ = std::fs::remove_dir_all(&work);
    built.map(|()| dir)
}

/// A private cluster for one run: a copy of the cached template cluster in a fresh temp directory,
/// served on a unix socket there, with one database per worker. Dropping it stops the server and
/// removes the directory.
pub struct Server {
    root: PathBuf,
    postmaster: Option<Postmaster>,
    version: String,
}

impl Server {
    pub fn start(workers: usize) -> Result<Server, String> {
        let bin = bin_dir()?;
        let version = version(&bin)?;
        sweep_stale_runs();
        let tmpl = template(&bin, &version)?;
        let root = fresh_dir(RUN_PREFIX)?;
        let mut server = Server {
            root: root.clone(),
            postmaster: None,
            version,
        };
        copy_dir(&tmpl, &root.join("data")).map_err(|e| format!("cannot copy the template: {e}"))?;
        // Postgres refuses a data directory others can read.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(root.join("data"), std::fs::Permissions::from_mode(0o700));
        }
        server.postmaster = Some(Postmaster::start(&bin, &root.join("data"), &root, workers + 4)?);
        let mut admin = server.connect("postgres")?;
        for i in 0..workers {
            admin
                .batch_execute(&format!("CREATE DATABASE sqleq_w{i} TEMPLATE sqleq_tmpl"))
                .map_err(|e| msg(&e))?;
        }
        Ok(server)
    }

    /// The server's version, as `postgres --version` reports it (`17.11`).
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The database of worker `i`.
    pub fn worker(&self, i: usize) -> Result<Client, String> {
        self.connect(&format!("sqleq_w{i}"))
    }

    fn connect(&self, db: &str) -> Result<Client, String> {
        let mut c = Client::connect(&conninfo(&self.root, db), NoTls).map_err(|e| e.to_string())?;
        // A clock outside any trial -- preparing a statement, running the DDL -- reads the middle one.
        c.batch_execute(&format!(
            "SET statement_timeout = '10s'; SET lock_timeout = '2s'; SET sqleq.clock = '{}'",
            clocks()[1]
        ))
        .map_err(|e| msg(&e))?;
        Ok(c)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        drop(self.postmaster.take());
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The first line of a Postgres error, bounded like DuckDB's.
fn msg(e: &postgres::Error) -> String {
    let s = match e.as_db_error() {
        Some(d) => d.message().to_string(),
        None => e.to_string(),
    };
    s.lines().next().unwrap_or("").chars().take(240).collect()
}

/// What one pair cost, beside its verdict.
#[derive(Clone, Debug, Default)]
pub struct Timing {
    /// What the pair's set-up took, in milliseconds: its schema as written, in place.
    pub ddl_ms: f64,
    /// What putting the pair's schema away took, in milliseconds. The MySQL engine times it: a
    /// pair's database is dropped on a server it shares with other pairs, and a schema of many
    /// tables takes as long to drop as to create. The other engines leave it at zero: Postgres
    /// rolls the pair's transaction back, and a SQLite database is the pair's own.
    pub down_ms: f64,
    pub trial_ms: Vec<f64>,
    /// The trials the pair was given whose agreement counts toward its verdict:
    /// [`Config::total_trials`], the literal trials where a column is compared with a literal, the
    /// special-value trials where a column or a parameter is of a type that has special values,
    /// and the trials of the wider reading of the literals where it finds a value the literal
    /// trials have not got.
    pub trials: usize,
    /// The row trials the pair was given after those, where a table has two columns or more to
    /// bind parameters from one of its rows. Apart from `trials`: a row trial can only add a
    /// counterexample, and is never one of the trials a pair is said to agree on.
    pub row_trials: usize,
    /// The extended trials the pair was given after those, where a column or a parameter is of a
    /// type that has extended values ([`gen::extended`]). Apart from `trials` as the row trials
    /// are, and for the same reason.
    pub extended_trials: usize,
    /// The NULL trials the pair was given after those, where a parameter can be bound to NULL
    /// with its type written out. Apart from `trials` as the row trials are, and for the same
    /// reason.
    pub null_trials: usize,
    /// The pattern trials the pair was given after those, where a parameter is the pattern of a
    /// `LIKE` on a text column. Apart from `trials` as the row trials are, and for the same
    /// reason.
    pub pattern_trials: usize,
    /// The constraint trials the pair was given after those, where its schema has a `CHECK`
    /// that holds a column against constants, or a foreign key
    /// ([`crate::fuzz::constraints`]). Apart from `trials` as the row trials are, and for the
    /// same reason.
    pub constraint_trials: usize,
    pub rows_tried: usize,
    pub rows_kept: usize,
    /// Per table: the rows drawn for it over every trial, and the ones Postgres accepted.
    pub rows_by_table: BTreeMap<String, (usize, usize)>,
    /// Types nothing declared, stood in for by a `text` domain.
    pub stand_ins: usize,
    /// Column defaults dropped because they call a function nothing declared.
    pub dropped_defaults: usize,
    /// Placeholders whose value domain came from the type Postgres inferred for them.
    pub typed_params: usize,
    /// Trials whose bags differed as text and agreed under `=`.
    pub eq_agreed: usize,
    /// Trials skipped because the bags could not be compared under `=`.
    pub uncomparable: usize,
    /// Whether the error the pair ended in is the engine's refusal of one of its two statements as
    /// written. Not where the application's own database may take the statement, as where only this
    /// engine lacks a function.
    pub engine_refused: bool,
    pub round_trips: usize,
}

pub struct Outcome {
    pub verdict: Verdict,
    pub timing: Timing,
}

impl Timing {
    /// What the verdict rests on beyond the DDL as written, if anything: a type read as text loses an
    /// enum's order and labels, a dropped default changes what an INSERT omitting its column stores,
    /// and a table Postgres accepted no drawn row of was empty on every trial.
    pub fn caveat(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.stand_ins > 0 {
            parts.push(format!("{} undeclared types read as text", self.stand_ins));
        }
        if self.dropped_defaults > 0 {
            parts.push(format!(
                "{} defaults calling undeclared functions dropped",
                self.dropped_defaults
            ));
        }
        // Every row drawn for a table was rejected (a column whose type the generator has no domain
        // for, a check no drawn value meets), so every trial compared the pair over it empty.
        let empty: Vec<&str> = self
            .rows_by_table
            .iter()
            .filter(|(_, (tried, kept))| *tried > 0 && *kept == 0)
            .map(|(t, _)| t.as_str())
            .collect();
        if !empty.is_empty() {
            parts.push(format!("no generated row of {} was accepted", empty.join(", ")));
        }
        (!parts.is_empty()).then(|| parts.join("; "))
    }
}

/// A client that counts its round trips.
struct Db<'c> {
    c: &'c mut Client,
    trips: usize,
}

impl Db<'_> {
    fn exec(&mut self, sql: &str) -> Result<(), String> {
        self.trips += 1;
        self.c.batch_execute(sql).map_err(|e| msg(&e))
    }

    fn simple(&mut self, sql: &str) -> Result<Vec<SimpleQueryMessage>, String> {
        self.trips += 1;
        self.c.simple_query(sql).map_err(|e| msg(&e))
    }

    /// [`Db::simple`], keeping the SQLSTATE of an error the server raised.
    fn simple_coded(&mut self, sql: &str) -> Result<Vec<SimpleQueryMessage>, SideError> {
        self.trips += 1;
        self.c.simple_query(sql).map_err(|e| SideError {
            code: e.code().map(|c| c.code().to_string()),
            msg: msg(&e),
        })
    }

    /// Run `sql` under a savepoint of its own, so a failure leaves the transaction usable.
    fn guarded<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        self.exec("SAVEPOINT g")?;
        match f(self) {
            Ok(v) => {
                self.exec("RELEASE SAVEPOINT g")?;
                Ok(v)
            }
            Err(e) => {
                self.exec("ROLLBACK TO SAVEPOINT g")?;
                Err(e)
            }
        }
    }
}

/// What the server makes of each constant (`literals::Side::Constant`), by its SQL: its text, as
/// a number where its type is one. A constant that raises, or is NULL, is left out.
///
/// They are asked for together, and one by one only where one of them raises.
fn constants(db: &mut Db, sqls: &[String]) -> BTreeMap<String, literals::Lit> {
    const NUMBERS: &[&str] = &["smallint", "integer", "bigint", "numeric", "real", "double precision"];
    fn ask(db: &mut Db, sqls: &[String]) -> Result<Vec<Option<literals::Lit>>, String> {
        let cols: Vec<String> =
            sqls.iter().map(|q| format!("({q})::text, pg_typeof({q})::text")).collect();
        let msgs = db.guarded(|db| db.simple(&format!("SELECT {}", cols.join(", "))))?;
        let row = msgs
            .iter()
            .find_map(|m| match m {
                SimpleQueryMessage::Row(r) => Some(r),
                _ => None,
            })
            .ok_or("no row")?;
        Ok((0..sqls.len())
            .map(|i| {
                let (text, ty) = (row.get(2 * i)?, row.get(2 * i + 1)?);
                Some(if NUMBERS.contains(&ty) {
                    literals::Lit::Number(text.to_string())
                } else {
                    literals::Lit::Text(text.to_string())
                })
            })
            .collect())
    }
    let made = match ask(db, sqls) {
        Ok(made) => made,
        Err(_) => sqls
            .iter()
            .map(|q| ask(db, std::slice::from_ref(q)).ok().and_then(|mut v| v.pop().flatten()))
            .collect(),
    };
    sqls.iter().cloned().zip(made).filter_map(|(q, l)| Some((q, l?))).collect()
}

/// Whether each candidate, a type and a value's text, is a value the type reads, or `None` where
/// the server cannot say so without raising (a type whose input function reports no soft error).
fn readable(db: &mut Db, candidates: &[(String, String)]) -> Option<Vec<bool>> {
    if candidates.is_empty() {
        return Some(Vec::new());
    }
    let rows: Vec<String> = candidates
        .iter()
        .enumerate()
        .map(|(i, (ty, text))| format!("({i}, {}, {})", ql(text), ql(ty)))
        .collect();
    let sql = format!(
        "SELECT pg_input_is_valid(v, t) FROM (VALUES {}) AS c(i, v, t) ORDER BY i",
        rows.join(", ")
    );
    let msgs = db.guarded(|db| db.simple(&sql)).ok()?;
    let read: Vec<bool> = msgs
        .iter()
        .filter_map(|m| match m {
            SimpleQueryMessage::Row(r) => Some(r.get(0) == Some("t")),
            _ => None,
        })
        .collect();
    (read.len() == candidates.len()).then_some(read)
}

/// [`readable`], with an answer for every candidate: where the server cannot say of all of them
/// together, it is asked type by type, and a candidate of a type it still cannot say of is taken
/// for one the type does not read.
fn readable_each(db: &mut Db, candidates: &[(String, String)]) -> Vec<bool> {
    if let Some(read) = readable(db, candidates) {
        return read;
    }
    let mut read = vec![false; candidates.len()];
    let types: BTreeSet<&String> = candidates.iter().map(|(ty, _)| ty).collect();
    for ty in types {
        let of_type: Vec<usize> = (0..candidates.len()).filter(|&i| &candidates[i].0 == ty).collect();
        let asked: Vec<(String, String)> = of_type.iter().map(|&i| candidates[i].clone()).collect();
        if let Some(answers) = readable(db, &asked) {
            for (i, answer) in of_type.into_iter().zip(answers) {
                read[i] = answer;
            }
        }
    }
    read
}

fn qi(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn ql(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// A value as an untyped Postgres literal: Postgres resolves it to the type its context needs, as it
/// does an unknown-typed parameter, so one rendering serves an INSERT into any column type and a
/// placeholder in any position.
fn pg_lit(v: &Val) -> String {
    match v {
        Val::Null => "NULL".to_string(),
        Val::List(vs) => ql(&array_text(vs)),
        other => ql(&scalar_text(other)),
    }
}

fn scalar_text(v: &Val) -> String {
    match v {
        Val::Null => String::new(),
        Val::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Val::Int(i) => i.to_string(),
        Val::Dbl(d) => format!("{d:?}"),
        Val::Date(s) | Val::Ts(s) | Val::Str(s) | Val::Uuid(s) => s.clone(),
        Val::List(vs) => array_text(vs),
    }
}

/// A one-dimensional array in Postgres's text form, every element quoted.
fn array_text(vs: &[Val]) -> String {
    let elems: Vec<String> = vs
        .iter()
        .map(|v| match v {
            Val::Null => "NULL".to_string(),
            other => format!(
                "\"{}\"",
                scalar_text(other).replace('\\', "\\\\").replace('"', "\\\"")
            ),
        })
        .collect();
    format!("{{{}}}", elems.join(","))
}

/// Substitute each placeholder with its bound value: cast to the type the side's parameter has, which
/// is how a parameter of that type behaves, or as an untyped literal where no type is known.
fn substitute(
    sql: &str,
    ps: &[pat::Placeholder],
    binds: &HashMap<u32, Val>,
    types: &BTreeMap<u32, String>,
) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut last = 0;
    for p in ps {
        out.push_str(&sql[last..p.start]);
        let lit = binds.get(&p.n).map(pg_lit).unwrap_or_else(|| "NULL".to_string());
        match types.get(&p.n) {
            Some(t) => out.push_str(&format!("CAST({lit} AS {t})")),
            None => out.push_str(&lit),
        }
        last = p.end;
    }
    out.push_str(&sql[last..]);
    out
}

static QUAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:"([^"]+)"|([A-Za-z_][A-Za-z0-9_$]*))\s*\.\s*(?:"[^"]+"|[A-Za-z_])"#).unwrap()
});
static CREATE_TABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(CREATE\s+(?:UNLOGGED\s+)?TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?)("[^".]+"|[A-Za-z_][A-Za-z0-9_$]*)(\s*\()"#,
    )
    .unwrap()
});
/// A schema-qualified `CREATE TABLE s.t (`, which [`CREATE_TABLE`] never matches: its schema and name.
static CREATE_QUALIFIED_TABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)CREATE\s+(?:UNLOGGED\s+)?TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?("[^".]+"|[A-Za-z_][A-Za-z0-9_$]*)\s*\.\s*("[^".]+"|[A-Za-z_][A-Za-z0-9_$]*)\s*\("#,
    )
    .unwrap()
});
static MISSING_TYPE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^type "([^"]+)" does not exist"#).unwrap());
/// An ICU collation: a provider named `icu`, a predefined `...-x-icu` collation, or an `icu_`
/// function.
static ICU: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)provider\s*=\s*['"]?icu\b|-x-icu\b|\bicu_[a-z]"#).unwrap()
});
static MISSING_FUNCTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^function ([A-Za-z0-9_$.]+)\(\) does not exist").unwrap());

/// `ddl` without each `DEFAULT name()` that calls the zero-argument function `name`, if it has any.
fn drop_defaults(ddl: &str, name: &str) -> Option<String> {
    let parts: Vec<String> = name
        .split('.')
        .map(|p| format!(r#""?{}"?"#, regex::escape(p)))
        .collect();
    // `DEFAULT f()`, `DEFAULT (f())`, either with a cast: `DEFAULT (f())::text`.
    let call = format!(r"{}\s*\(\s*\)", parts.join(r"\s*\.\s*"));
    let cast = r#"(?:\s*::\s*"?[A-Za-z_][A-Za-z0-9_$.]*"?(?:\s*\(\s*\d+(?:\s*,\s*\d+)?\s*\))?(?:\s*\[\])?)?"#;
    let re = Regex::new(&format!(r"(?i)\s+DEFAULT\s+(?:\(\s*{call}\s*\)|{call}){cast}")).ok()?;
    re.is_match(ddl).then(|| re.replace_all(ddl, "").into_owned())
}

const SKIP_SCHEMAS: &[&str] = &["pg_catalog", "public", "information_schema", "excluded", "new", "old"];

/// Every name that qualifies something in `text`: a superset of the schemas it names, and creating
/// an empty schema constrains nothing.
fn qualifiers(text: &str) -> BTreeSet<String> {
    QUAL.captures_iter(text)
        .filter_map(|c| c.get(1).or_else(|| c.get(2)).map(|m| m.as_str().to_string()))
        .filter(|s| !SKIP_SCHEMAS.contains(&s.to_lowercase().as_str()))
        .collect()
}

/// Create an unqualified `CREATE TABLE t` in the one schema `refs` names it by (`CREATE INDEX ... ON
/// s.t`), as captured DDL drops the schema from the table but not from its indexes.
///
/// A schema in which `ddl` itself creates a table of that name (`CREATE TABLE s.t`) does not count:
/// that `s.t` is another table, and the bare `t` stays where Postgres puts it with no search path,
/// in `public`. Schema and name are compared case-insensitively here: that can only rule out more
/// schemas, so at worst a table stays where it was written.
fn place_tables(ddl: &str, refs: &str) -> String {
    let own: BTreeSet<(String, String)> = CREATE_QUALIFIED_TABLE
        .captures_iter(ddl)
        .map(|c| {
            let part = |i: usize| c[i].trim_matches('"').to_lowercase();
            (part(1), part(2))
        })
        .collect();
    CREATE_TABLE
        .replace_all(ddl, |m: &regex::Captures| {
            let name = &m[2];
            let bare = name.trim_matches('"');
            let lower = bare.to_lowercase();
            let re = Regex::new(&format!(
                r#"(?:"([^"]+)"|([A-Za-z_][A-Za-z0-9_$]*))\s*\.\s*"?{}"?(?:[^A-Za-z0-9_$]|$)"#,
                regex::escape(bare)
            ))
            .unwrap();
            let schemas: BTreeSet<String> = re
                .captures_iter(refs)
                .filter_map(|c| c.get(1).or_else(|| c.get(2)).map(|m| m.as_str().to_string()))
                .filter(|s| !SKIP_SCHEMAS.contains(&s.to_lowercase().as_str()))
                .filter(|s| !own.contains(&(s.to_lowercase(), lower.clone())))
                .collect();
            if schemas.len() == 1 {
                let s = schemas.into_iter().next().unwrap();
                format!("{}{}.{}{}", &m[1], qi(&s), name, &m[3])
            } else {
                m[0].to_string()
            }
        })
        .into_owned()
}

/// Where one table's rows go: its relation, and for each of the generator's columns -- the
/// relation's own, in its order -- the column it fills (none for a column Postgres computes
/// itself).
struct Target {
    oid: i64,
    reg: String,
    nsp: String,
    cols: Vec<Option<String>>,
    overriding: bool,
    /// Every column's type, in table order: what `SELECT *` returns.
    types: Vec<String>,
    /// For each of the generator's columns, its declared type.
    col_types: Vec<Option<String>>,
    /// For each of the generator's columns, its type's oid and its typmod.
    col_oids: Vec<(i64, i32)>,
}

/// The relation the table keyed `key` is in Postgres, found by its name as the queries find it: in
/// the schema the key names, if it names one, and the one the search path finds first.
fn find_relation(db: &mut Db, key: &str) -> Result<i64, String> {
    let (nsp, name) = match key.rsplit_once('.') {
        Some((s, n)) => (Some(s.to_string()), n.to_string()),
        None => (None, key.to_string()),
    };
    db.trips += 1;
    let rows = db
        .c
        .query(
            "SELECT c.oid::int8 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE lower(c.relname) = $1 AND c.relkind IN ('r', 'p') \
               AND n.nspname NOT IN ('pg_catalog', 'information_schema') \
               AND ($2::text IS NULL OR lower(n.nspname) = $2) \
             ORDER BY pg_table_is_visible(c.oid) DESC, c.oid LIMIT 1",
            &[&name, &nsp],
        )
        .map_err(|e| msg(&e))?;
    rows.first()
        .map(|r| r.get(0))
        .ok_or(format!("no relation for table {key}"))
}

/// The table at `oid` as Postgres holds it once the DDL has run, and where its rows go.
///
/// The generator's columns are the relation's own, as Postgres names them, and each is NOT NULL
/// exactly where Postgres says it is (`attnotnull`): whatever the DDL did on the way -- a `DROP NOT
/// NULL`, a `RENAME COLUMN`, an `INHERITS`, a `LIKE` -- is what the catalog holds, so the rows are
/// rows of the real table, with a NULL wherever it admits one and every column filled. A column
/// keeps the domain `model` (the DDL as read) gives a column of its name where that is the domain
/// its type names too (a `numeric(p, s)` keeps its precision), and otherwise takes the one its type
/// names. The keys are the unique indexes Postgres enforces on every statement: over plain columns,
/// not partial, not deferred.
fn relation(db: &mut Db, oid: i64, model: Option<&Table>) -> Result<(Target, Table), String> {
    db.trips += 1;
    let rows = db
        .c
        .query(
            "SELECT c.oid::regclass::text, n.nspname::text, a.attname::text, a.attgenerated::text, \
                    a.attidentity::text, format_type(a.atttypid, a.atttypmod), a.attnotnull, \
                    coalesce(pg_get_expr(d.adbin, d.adrelid) LIKE 'nextval(%', false), \
                    a.atttypid::int8, a.atttypmod \
             FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
             LEFT JOIN pg_attribute a \
                    ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped \
             LEFT JOIN pg_attrdef d ON d.adrelid = c.oid AND d.adnum = a.attnum \
             WHERE c.oid = $1::int8::oid \
             ORDER BY a.attnum",
            &[&oid],
        )
        .map_err(|e| msg(&e))?;
    let first = rows.first().ok_or(format!("no relation {oid}"))?;
    let mut tg = Target {
        oid,
        reg: first.get(0),
        nsp: first.get(1),
        cols: Vec::new(),
        overriding: false,
        types: Vec::new(),
        col_types: Vec::new(),
        col_oids: Vec::new(),
    };
    let mut table = Table::default();
    for r in &rows {
        // A relation with no columns at all is one row of NULLs.
        let Some(att) = r.get::<_, Option<String>>(2) else {
            continue;
        };
        let generated = !r.get::<_, String>(3).is_empty();
        let identity: String = r.get(4);
        if identity == "a" {
            tg.overriding = true;
        }
        let ty: String = r.get(5);
        let name = att.to_lowercase();
        let declared = model.and_then(|m| m.cols.iter().find(|c| c.name == name));
        let (vt, array) = match (declared, vtype_of(&ty)) {
            (Some(c), Some((v, arr))) if c.vt.same_domain(v) && c.array == arr => (c.vt, c.array),
            (_, Some(named)) => named,
            (Some(c), None) => (c.vt, c.array),
            (None, None) => (VType::Varchar, ty.ends_with("[]")),
        };
        table.cols.push(Column {
            name,
            vt,
            notnull: r.get(6),
            array,
            sequenced: declared.is_some_and(|c| c.sequenced)
                || !identity.is_empty()
                || r.get::<_, bool>(7),
        });
        tg.cols.push((!generated).then(|| qi(&att)));
        tg.types.push(ty.clone());
        tg.col_types.push(Some(ty));
        tg.col_oids.push((r.get(8), r.get(9)));
    }
    db.trips += 1;
    let keys = db
        .c
        .query(
            "SELECT array_agg(lower(a.attname::text) ORDER BY k.ord)::text[], \
                    i.indnullsnotdistinct \
             FROM pg_index i \
             CROSS JOIN LATERAL unnest(i.indkey::int2[]) WITH ORDINALITY AS k(attnum, ord) \
             JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = k.attnum \
             WHERE i.indrelid = $1::int8::oid AND i.indisunique AND i.indpred IS NULL \
               AND i.indexprs IS NULL AND k.ord <= i.indnkeyatts \
               AND NOT EXISTS (SELECT 1 FROM pg_constraint x WHERE x.conindid = i.indexrelid \
                                 AND x.conrelid = i.indrelid AND x.condeferred) \
             GROUP BY i.indexrelid, i.indnullsnotdistinct \
             ORDER BY i.indexrelid",
            &[&oid],
        )
        .map_err(|e| msg(&e))?;
    for r in &keys {
        let cols: Vec<String> = r.get(0);
        if r.get::<_, bool>(1) {
            table.nnd_keys.push(cols.clone());
        }
        table.keys.push(cols);
    }
    Ok((tg, table))
}

/// Every table that inherits, directly or not, from one of `roots`: (root, descendant) by oid, in
/// creation order. A scan of a table reads the rows of each. A partitioned table's partitions are
/// not among them: a row inserted into it reaches them through it.
fn descendants(db: &mut Db, roots: &[i64]) -> Result<Vec<(i64, i64)>, String> {
    if roots.is_empty() {
        return Ok(Vec::new());
    }
    db.trips += 1;
    let rows = db
        .c
        .query(
            "WITH RECURSIVE d(root, child) AS ( \
                SELECT i.inhparent, i.inhrelid FROM pg_inherits i \
                 WHERE i.inhparent = ANY (ARRAY(SELECT r::oid FROM unnest($1::int8[]) AS r)) \
                UNION \
                SELECT d.root, i.inhrelid FROM d JOIN pg_inherits i ON i.inhparent = d.child) \
             SELECT d.root::int8, d.child::int8 FROM d \
             JOIN pg_class r ON r.oid = d.root JOIN pg_class c ON c.oid = d.child \
             WHERE r.relkind = 'r' AND c.relkind = 'r' \
             ORDER BY d.child, d.root",
            &[&roots],
        )
        .map_err(|e| msg(&e))?;
    Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
}

/// Every FOREIGN KEY that starts at one of `roots` or at a table reached from one through such a
/// key: (referencing table, referenced table) by oid, the referenced ones in creation order. Read
/// from the catalog and not from the DDL's text, so a constraint the DDL dropped on the way is not
/// followed. Only a constraint declared on the table counts (`conparentid = 0`): the copies
/// Postgres keeps for the partitions of either side name tables that rows reach through their
/// parent.
fn references(db: &mut Db, roots: &[i64]) -> Result<Vec<(i64, i64)>, String> {
    if roots.is_empty() {
        return Ok(Vec::new());
    }
    db.trips += 1;
    let rows = db
        .c
        .query(
            "WITH RECURSIVE e(child, parent) AS ( \
                SELECT c.conrelid, c.confrelid FROM pg_constraint c \
                 WHERE c.contype = 'f' AND c.conparentid = 0 \
                   AND c.conrelid = ANY (ARRAY(SELECT r::oid FROM unnest($1::int8[]) AS r)) \
                UNION \
                SELECT c.conrelid, c.confrelid FROM e JOIN pg_constraint c \
                    ON c.conrelid = e.parent AND c.contype = 'f' AND c.conparentid = 0) \
             SELECT e.child::int8, e.parent::int8 FROM e JOIN pg_class p ON p.oid = e.parent \
             WHERE p.relkind IN ('r', 'p') \
             ORDER BY e.parent, e.child",
            &[&roots],
        )
        .map_err(|e| msg(&e))?;
    Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
}

/// The positions of `oids` with each table after the tables it references (`refs`: referencing,
/// referenced), so that a row's parent is there when the row is inserted. Tables with no
/// reference between them keep their order, and so do tables that reference each other: their
/// rows go in on the second pass.
fn parents_first(oids: &[i64], refs: &[(i64, i64)]) -> Vec<usize> {
    let mut left: Vec<usize> = (0..oids.len()).collect();
    let mut out: Vec<usize> = Vec::with_capacity(oids.len());
    while !left.is_empty() {
        let ready = left.iter().position(|&i| {
            refs.iter()
                .filter(|(child, parent)| *child == oids[i] && parent != child)
                .all(|(_, parent)| !oids.contains(parent) || out.iter().any(|&o| oids[o] == *parent))
        });
        out.push(left.remove(ready.unwrap_or(0)));
    }
    out
}

/// A FOREIGN KEY as the catalog holds it: the referencing table and the referenced one by oid,
/// and the lower-cased names of the columns of each, in step.
type KeyColumns = (i64, i64, Vec<String>, Vec<String>);

/// Every FOREIGN KEY declared on one of the tables `oids`, column by column. Read from the
/// catalog, as [`references`] reads the tables.
fn reference_columns(db: &mut Db, oids: &[i64]) -> Result<Vec<KeyColumns>, String> {
    if oids.is_empty() {
        return Ok(Vec::new());
    }
    db.trips += 1;
    let rows = db
        .c
        .query(
            "SELECT c.conrelid::int8, c.confrelid::int8, \
                    ARRAY(SELECT lower(a.attname::text) \
                            FROM unnest(c.conkey) WITH ORDINALITY AS k(attnum, ord) \
                            JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.attnum \
                           ORDER BY k.ord)::text[], \
                    ARRAY(SELECT lower(a.attname::text) \
                            FROM unnest(c.confkey) WITH ORDINALITY AS k(attnum, ord) \
                            JOIN pg_attribute a ON a.attrelid = c.confrelid AND a.attnum = k.attnum \
                           ORDER BY k.ord)::text[] \
             FROM pg_constraint c \
             WHERE c.contype = 'f' AND c.conparentid = 0 \
               AND c.conrelid = ANY (ARRAY(SELECT r::oid FROM unnest($1::int8[]) AS r)) \
             ORDER BY c.conrelid, c.oid",
            &[&oids],
        )
        .map_err(|e| msg(&e))?;
    Ok(rows.iter().map(|r| (r.get(0), r.get(1), r.get(2), r.get(3))).collect())
}

/// The bare lower-cased name of a relation as `regclass` writes it (`s."T"` is `t`), which is
/// how [`constraints::checks`] names the table a `CHECK` is on.
fn bare_relation(reg: &str) -> String {
    reg.rsplit('.').next().unwrap_or(reg).trim_matches('"').to_lowercase()
}

/// What the catalog holds of one type at one typmod, as far as the extended values of a column go
/// ([`gen::extended`]).
struct TypeFacts {
    /// The type as `format_type` names it, the typmod included.
    name: String,
    /// `pg_type.typtype`: `b` for a base type, `c` a composite, `d` a domain, `e` an enum, `r` a
    /// range, `m` a multirange, `p` a pseudo-type.
    typtype: String,
    /// `pg_type.typcategory`, of which only `V`, a bit string, is read.
    category: String,
    /// A domain's base type, and the typmod the domain gives it.
    base: (i64, i32),
    /// An array's element type, and 0 for any other type.
    elem: i64,
    /// A range's subtype, and 0 for any other type.
    subtype: i64,
    /// A multirange's range type, and 0 for any other type.
    range: i64,
    /// An enum's labels, in their order.
    labels: Vec<String>,
    /// A composite's fields, in their order: the type and the typmod of each.
    fields: Vec<(i64, i32)>,
}

/// What the catalog holds of each of `keys`, a type's oid and a typmod, and of every type those
/// are made of, however far down: a domain's base type, an array's element type, a range's
/// subtype, a multirange's range type, a composite's field types.
///
/// An array is one whose element type names it as its array type, which `oidvector` and
/// `int2vector` are not, for all that they have an element type. One query, under a savepoint of
/// its own: where it fails, or a row of it cannot be read, there are no facts, and so no extended
/// values, and the transaction is as usable as it was.
fn type_facts(db: &mut Db, keys: &BTreeSet<(i64, i32)>) -> HashMap<(i64, i32), TypeFacts> {
    if keys.is_empty() {
        return HashMap::new();
    }
    let (oids, typmods): (Vec<i64>, Vec<i32>) = keys.iter().copied().unzip();
    let rows = db.guarded(|db| {
        db.trips += 1;
        db.c
            .query(
                "WITH RECURSIVE need(typ, typmod) AS ( \
                    SELECT u.typ::oid, u.typmod FROM unnest($1::int8[], $2::int4[]) AS u(typ, typmod) \
                    UNION \
                    SELECT k.typ, k.typmod FROM need n JOIN pg_type t ON t.oid = n.typ \
                     CROSS JOIN LATERAL ( \
                        SELECT t.typbasetype, t.typtypmod WHERE t.typtype = 'd' \
                        UNION ALL \
                        SELECT e.oid, n.typmod FROM pg_type e WHERE e.oid = t.typelem AND e.typarray = t.oid \
                        UNION ALL \
                        SELECT r.rngsubtype, -1 FROM pg_range r WHERE r.rngtypid = t.oid \
                        UNION ALL \
                        SELECT r.rngtypid, -1 FROM pg_range r WHERE r.rngmultitypid = t.oid \
                        UNION ALL \
                        SELECT a.atttypid, a.atttypmod FROM pg_attribute a \
                         WHERE t.typtype = 'c' AND a.attrelid = t.typrelid AND a.attnum > 0 \
                           AND NOT a.attisdropped) AS k(typ, typmod)) \
                 SELECT n.typ::int8, n.typmod, format_type(n.typ, n.typmod), t.typtype::text, \
                        t.typcategory::text, t.typbasetype::int8, t.typtypmod, \
                        coalesce((SELECT e.oid::int8 FROM pg_type e \
                                   WHERE e.oid = t.typelem AND e.typarray = t.oid), 0), \
                        coalesce((SELECT r.rngsubtype::int8 FROM pg_range r WHERE r.rngtypid = t.oid), 0), \
                        coalesce((SELECT r.rngtypid::int8 FROM pg_range r WHERE r.rngmultitypid = t.oid), 0), \
                        ARRAY(SELECT e.enumlabel::text FROM pg_enum e WHERE e.enumtypid = t.oid \
                               ORDER BY e.enumsortorder), \
                        ARRAY(SELECT a.atttypid::int8 FROM pg_attribute a \
                               WHERE t.typtype = 'c' AND a.attrelid = t.typrelid AND a.attnum > 0 \
                                 AND NOT a.attisdropped ORDER BY a.attnum), \
                        ARRAY(SELECT a.atttypmod FROM pg_attribute a \
                               WHERE t.typtype = 'c' AND a.attrelid = t.typrelid AND a.attnum > 0 \
                                 AND NOT a.attisdropped ORDER BY a.attnum) \
                 FROM need n JOIN pg_type t ON t.oid = n.typ",
                &[&oids, &typmods],
            )
            .map_err(|e| msg(&e))
    });
    let read = |r: &postgres::Row| -> Result<((i64, i32), TypeFacts), postgres::Error> {
        let (field_types, field_typmods): (Vec<i64>, Vec<i32>) = (r.try_get(11)?, r.try_get(12)?);
        let facts = TypeFacts {
            name: r.try_get(2)?,
            typtype: r.try_get(3)?,
            category: r.try_get(4)?,
            base: (r.try_get(5)?, r.try_get(6)?),
            elem: r.try_get(7)?,
            subtype: r.try_get(8)?,
            range: r.try_get(9)?,
            labels: r.try_get(10)?,
            fields: field_types.into_iter().zip(field_typmods).collect(),
        };
        Ok(((r.try_get(0)?, r.try_get(1)?), facts))
    };
    let Ok(rows) = rows else {
        return HashMap::new();
    };
    rows.iter().filter_map(|r| read(r).ok()).collect()
}

/// The type at `key`, an oid and a typmod, as [`gen::extended`] reads one: a domain as the type it
/// is over. Nothing for an array, whose column is read by its element type ([`column_shape`]), for
/// a pseudo-type, or for a type the catalog was not asked about.
fn shape_of(facts: &HashMap<(i64, i32), TypeFacts>, key: (i64, i32), depth: usize) -> Option<Shape> {
    // A type is made of others to no great depth, and a bound keeps a catalog that says otherwise
    // from being followed without end.
    if depth > 8 {
        return None;
    }
    let f = facts.get(&key)?;
    let below = |key: (i64, i32)| shape_of(facts, key, depth + 1);
    match f.typtype.as_str() {
        "d" => below(f.base),
        "e" => Some(Shape::Enum(f.labels.clone())),
        "r" => below((f.subtype, -1)).map(|s| Shape::Range(Box::new(s))),
        "m" => below((facts.get(&(f.range, -1))?.subtype, -1)).map(|s| Shape::Multirange(Box::new(s))),
        "c" => f.fields.iter().map(|k| below(*k)).collect::<Option<Vec<_>>>().map(Shape::Composite),
        "b" if f.elem == 0 && f.category == "V" => Some(Shape::Bits(f.name.clone())),
        "b" if f.elem == 0 => Some(Shape::Base(f.name.clone(), vtype_of(&f.name).map(|(vt, _)| vt))),
        _ => None,
    }
}

/// What an extended trial reads a column by, whose type is at `key`: the type, or for a column the
/// generator draws arrays for (`array`) its element type, as [`gen::extended`] reads one, and that
/// type's name, which a candidate value is checked against. Nothing where the generator and the
/// catalog disagree on whether the column is an array (a domain over an array type is none to the
/// generator), since a value of the one is no value of the other.
fn column_shape(
    facts: &HashMap<(i64, i32), TypeFacts>,
    key: (i64, i32),
    array: bool,
) -> Option<(Shape, String)> {
    let f = facts.get(&key)?;
    if (f.elem != 0) != array {
        return None;
    }
    // An array's typmod is its elements'.
    let key = if array { (f.elem, key.1) } else { key };
    Some((shape_of(facts, key, 0)?, facts.get(&key)?.name.clone()))
}

/// What an extended trial draws a column from.
#[derive(Clone, Debug, Default)]
struct Extended {
    /// The extended values the column's declared type reads, or its element type for an array
    /// column. Empty for a column that has none.
    pool: Vec<Val>,
    /// Whether the type has no ordinary domain, so that these are all the values the column takes.
    only: bool,
}

/// A value past the small domain for column `j` of `table`, and another each time
/// ([`crate::fuzz::gen::beyond`], counted by `past`): what a further round gives a row that
/// repeats an earlier one on a key ([`Table::widen`]). `None` for an array and for a column whose
/// type takes its own values alone (`own`), which holds none of them.
fn past_domain(table: &Table, own: Option<&Vec<Extended>>, j: usize, past: &mut usize) -> Option<Val> {
    let c = &table.cols[j];
    if c.array || own.is_some_and(|cols| cols[j].only) {
        return None;
    }
    let v = beyond(c.vt, *past)?;
    *past += 1;
    Some(v)
}

fn insert_sql(t: &Target, rows: &[&Vec<Val>]) -> Option<String> {
    let idx: Vec<usize> = (0..t.cols.len()).filter(|&j| t.cols[j].is_some()).collect();
    if idx.is_empty() || rows.is_empty() {
        return None;
    }
    let cols = idx
        .iter()
        .map(|&j| t.cols[j].clone().unwrap())
        .collect::<Vec<_>>()
        .join(", ");
    let values = rows
        .iter()
        .map(|r| {
            format!(
                "({})",
                idx.iter().map(|&j| pg_lit(&r[j])).collect::<Vec<_>>().join(", ")
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let over = if t.overriding {
        " OVERRIDING SYSTEM VALUE"
    } else {
        ""
    };
    Some(format!("INSERT INTO {} ({cols}){over} VALUES {values}", t.reg))
}

/// The generator's domain for a Postgres type named as `format_type` names it, and whether the type
/// is an array of it.
fn vtype_of(name: &str) -> Option<(VType, bool)> {
    if let Some(elem) = name.strip_suffix("[]") {
        return vtype_of(elem).filter(|(_, arr)| !arr).map(|(v, _)| (v, true));
    }
    let base = name.split('(').next().unwrap_or(name).trim();
    // An extension's type is named with its schema where that schema is not on the path.
    let base = base.strip_prefix("public.").unwrap_or(base);
    Some((
        match base {
            "smallint" | "integer" | "bigint" | "oid" => VType::Integer,
            // `money` reads a number, and its values compare as numbers do.
            "real" | "double precision" | "money" => VType::Double,
            "numeric" => VType::Decimal(38, 18),
            "boolean" => VType::Boolean,
            "date" => VType::Date,
            "timestamp without time zone" => VType::Timestamp,
            "timestamp with time zone" => VType::TimestampTz,
            "text" | "character varying" | "character" | "name" | "citext" => VType::Varchar,
            "uuid" => VType::Uuid,
            "json" | "jsonb" => VType::Json,
            "interval" => VType::Interval,
            // `time(3) with time zone` puts its typmod before the zone.
            "time" | "time without time zone" if !name.contains("with time zone") => VType::Time,
            "time" | "time with time zone" => VType::TimeTz,
            "inet" => VType::Inet,
            "cidr" => VType::Cidr,
            "macaddr" => VType::MacAddr,
            "macaddr8" => VType::MacAddr8,
            "hstore" => VType::Hstore,
            "xid" | "xid8" => VType::Xid,
            "tid" => VType::Tid,
            _ => return None,
        },
        false,
    ))
}

/// Whether a value of the generator's domain `l` is a valid input for a placeholder Postgres types `p`.
fn compatible(p: VType, l: VType) -> bool {
    p.same_domain(l)
        || p == VType::Varchar
        || (matches!(p, VType::Double | VType::Decimal(..)) && l == VType::Integer)
        || (matches!(p, VType::Timestamp | VType::TimestampTz) && l == VType::Date)
}

/// Whether a placeholder Postgres types `p` can be given the value a row holds in a column of
/// domain `l`: where [`compatible`] says so, and a date from a timestamp, whose text a date reads
/// (`'2020-01-02 12:00:00'::date` is `2020-01-02`, and `infinity` stays `infinity`). Apart from
/// `compatible`, which decides what every other trial draws and must go on saying what it said.
fn row_fits(p: VType, l: VType) -> bool {
    compatible(p, l) || (p == VType::Date && matches!(l, VType::Timestamp | VType::TimestampTz))
}

/// One parameter a row trial binds from a row of its table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Binding {
    param: u32,
    /// The index, among the table's columns, of the one it takes the row's value of.
    col: usize,
    param_array: bool,
    col_array: bool,
    /// Whether the comparison holds where the parameter is the column's own value
    /// ([`links::Link::selects`]).
    selects: bool,
}

impl Binding {
    /// Whether row trial `k` of the block binds this parameter.
    ///
    /// One whose comparison holds of the row's own value, always: that is what selects the row.
    /// One under `<`, `>`, `<>` or `IS DISTINCT FROM`, in every other trial. The row's own value
    /// is the one such a comparison excludes, and a boundary in its own right: a guard
    /// `c IS DISTINCT FROM $1` tells two statements apart exactly where `$1` is what the row
    /// holds. But bound there every time, `created_at >= $2 AND created_at < $3` is an empty
    /// range on every row trial, so in the other half `$3` stays as it was drawn.
    fn binds_in(&self, k: usize) -> bool {
        self.selects || k % 2 == 1
    }
}

/// What the row trials bind: per table, each parameter with the column it takes a row's value of.
///
/// From the comparisons the statements make ([`links::row_links`]), the ones that qualify:
///
/// * **The parameter's type reads the value**, as Postgres typed the parameter ([`row_fits`]). One
///   Postgres did not type is taken to be of its column's type, unless a cast stands between them.
/// * **Not a parameter that counts rows** (`neutral`), which no column's value is a value of.
/// * **Parameters are compared with two or more of the table's columns.** One column alone is
///   what every other trial draws toward already, so `a >= $1 AND a < $2` is no table to run row
///   trials for, however many parameters meet that column.
fn row_bindings(
    links: Vec<links::Link>,
    scan: &Schema,
    loaded: &[String],
    neutral: &HashMap<u32, Val>,
    pgtypes: &HashMap<u32, (VType, bool)>,
    parray: &BTreeSet<u32>,
) -> BTreeMap<String, Vec<Binding>> {
    let mut bound: BTreeMap<String, Vec<Binding>> = BTreeMap::new();
    for link in links {
        let Some(col) = scan.get(&link.table).and_then(|t| t.cols.get(link.col)) else { continue };
        if !loaded.contains(&link.table) || neutral.contains_key(&link.param) {
            continue;
        }
        let pg = pgtypes.get(&link.param).copied();
        let fits = match pg {
            Some((p, _)) => row_fits(p, col.vt),
            None => !link.cast,
        };
        if !fits {
            continue;
        }
        let param_array = pg.map_or_else(|| link.array || parray.contains(&link.param), |(_, arr)| arr);
        let params = bound.entry(link.table).or_default();
        // One parameter met twice by one column is bound once, as the comparison that selects.
        match params.iter_mut().find(|b| b.param == link.param && b.col == link.col) {
            Some(b) => b.selects |= link.selects,
            None => params.push(Binding {
                param: link.param,
                col: link.col,
                param_array,
                col_array: col.array,
                selects: link.selects,
            }),
        }
    }
    bound.retain(|_, params| params.iter().map(|b| b.col).collect::<BTreeSet<_>>().len() >= 2);
    bound
}

static PREPARED: AtomicUsize = AtomicUsize::new(0);

/// How many statements `sql` holds, cut where Postgres cuts them ([`crate::fuzz::lex::split_statements`]);
/// 0 if it does not lex.
fn statements(sql: &str) -> usize {
    crate::fuzz::lex::split_statements(sql).map_or(0, |s| s.len())
}

/// The type each of `sql`'s placeholders has once Postgres prepares it with `declared` (unknown where
/// absent), or nothing if it cannot. A number the side skips is declared `text`, since Postgres
/// cannot infer a parameter nothing uses.
fn side_types(
    db: &mut Db,
    sql: &str,
    ph: &[pat::Placeholder],
    declared: &BTreeMap<u32, String>,
) -> Option<BTreeMap<u32, String>> {
    let used: BTreeSet<u32> = ph.iter().map(|p| p.n).collect();
    let nmax = used.iter().max().copied().unwrap_or(0);
    let decl = if nmax == 0 {
        String::new()
    } else {
        let ts: Vec<String> = (1..=nmax)
            .map(|n| match declared.get(&n) {
                Some(t) => t.clone(),
                None if used.contains(&n) => "unknown".to_string(),
                None => "text".to_string(),
            })
            .collect();
        format!(" ({})", ts.join(", "))
    };
    // `PREPARE` takes one statement; given several, it would run the rest. And it is not
    // transactional: a prepared statement outlives the rollback that undoes everything else, so a
    // name is used once per process, never once per pair.
    if statements(sql) != 1 {
        return None;
    }
    let name = format!("sqleq_p{}", PREPARED.fetch_add(1, Ordering::Relaxed));
    let body = sql.trim_end().trim_end_matches(';').to_string();
    db.guarded(|db| {
        db.exec(&format!("PREPARE {name}{decl} AS {body}"))?;
        db.trips += 1;
        let rows = db
            .c
            .query(
                "SELECT t::text FROM pg_prepared_statements, \
                        unnest(parameter_types) WITH ORDINALITY AS u(t, i) \
                 WHERE name = $1 ORDER BY i",
                &[&name],
            )
            .map_err(|e| msg(&e))?;
        db.exec(&format!("DEALLOCATE {name}"))?;
        Ok(rows
            .iter()
            .enumerate()
            .map(|(i, r)| (i as u32 + 1, r.get::<_, String>(0)))
            .filter(|(n, _)| used.contains(n))
            .collect())
    })
    .ok()
}

/// Why a side did not run: the SQLSTATE when the server raised the error, and its message.
#[derive(Clone, Debug)]
struct SideError {
    code: Option<String>,
    msg: String,
}

/// Whether an error one side raised and the other did not tells the two statements apart, under
/// the gather rule: an error about the values and the statement themselves -- a datatype mismatch,
/// a value out of range or too long, a constraint the rows break, a row affected twice (classes 42,
/// 22, 23, 21). Not an error that says something is missing, which incomplete DDL explains as well
/// as the statement does (an undefined table, column, function, type or parameter), and not one
/// about the run itself: a timeout, a lock, a serialization failure, an internal error, a function
/// raising. Those trials are skipped.
fn tells_apart(code: Option<&str>) -> bool {
    const MISSING: [&str; 7] = ["42P01", "42703", "42883", "42704", "42P02", "42P08", "42P18"];
    match code {
        Some(c) => ["21", "22", "23", "42"].contains(&&c[..2.min(c.len())]) && !MISSING.contains(&c),
        None => false,
    }
}

/// Whether an error Postgres raised on planning a statement is about the statement: a name that is
/// not there, a syntax error, a cast it has not, a literal it cannot read, a construct it does not
/// support (classes 42, 3F, 22, 0A). Not one about the run, such as a timeout, which planning can
/// meet too, nor one that may be of this server alone. Of a statement with parameters, only a syntax
/// error, or a column, table or schema that is not there: any other may come of a parameter's type,
/// which nothing here knows.
fn about_the_statement(code: &str, message: &str, has_parameters: bool) -> bool {
    const WHATEVER_THE_TYPES: [&str; 4] = ["42601", "42703", "42P01", "3F000"];
    if has_parameters {
        return WHATEVER_THE_TYPES.contains(&code);
    }
    match code {
        // `'25/12/2023'`, which a server that reads the day first takes.
        "22008" => false,
        // A call made ambiguous by an extension that only this server has loaded.
        "42725" => false,
        // The code of a type that is not there, but also of a setting (`current_setting('app.tenant')`)
        // or a role, which the application makes.
        "42704" => message.starts_with("type "),
        // `appdb.public.t`, which a server takes when connected to the database `appdb`.
        "0A000" => !message.starts_with("cross-database references"),
        _ => ["0A", "22", "3F", "42"].contains(&&code[..2.min(code.len())]),
    }
}

/// Postgres's refusal of `side` as written: the error it raises when asked to plan it, where that is
/// about the statement.
fn refusal(db: &mut Db, side: &str) -> Option<String> {
    // Given several statements, `EXPLAIN` would plan the first and run the rest.
    if statements(side) != 1 {
        return None;
    }
    // Planning runs an `IMMUTABLE` function of constants, which may take long: it is given a second.
    db.exec("SAVEPOINT refusal; SET LOCAL statement_timeout = '1s'").ok()?;
    // `GENERIC_PLAN` takes a `$1` without a value, and keeps a side that begins `(ANALYZE)` from being
    // read as the option that runs it. The statement ends as `run_side` ends it, since a syntax error
    // at its end quotes what follows.
    let side_alone = side.trim_end().trim_end_matches(';');
    let planned = db.simple_coded(&format!("EXPLAIN (GENERIC_PLAN) {side_alone}\n;"));
    let _ = db.exec("ROLLBACK TO SAVEPOINT refusal");
    // Parameters that cannot be read (`$0`) count as parameters.
    let has_parameters = pat::placeholders(side).map_or(true, |ph| !ph.is_empty());
    let e = planned.err()?;
    about_the_statement(e.code.as_deref()?, &e.msg, has_parameters).then_some(e.msg)
}

/// A type as Postgres names it with no length (a parameter's type, a result column's), made safe
/// to cast a value to: `character` and `bit` with no length are `char(1)` and `bit(1)` written as
/// a type, which a value of those types is not, so they become `bpchar` and `varbit`. A cast to
/// the name as it stands keeps the first character, or the first bit, of the value.
fn param_type(t: &str) -> String {
    match t.strip_suffix("[]") {
        Some(elem) => format!("{}[]", param_type(elem)),
        None => match t {
            "character" => "bpchar".to_string(),
            "bit" => "varbit".to_string(),
            other => other.to_string(),
        },
    }
}

/// Render a counterexample under the gather rule: the clock and the time zone, where the trial set
/// them; the `VALUES` side's parameters and the arrays the `unnest` side was given for them; the
/// rows Postgres accepted; and, when one side raised and the other did not, which.
fn describe_gather(
    vals: &HashMap<u32, Val>,
    arrays: &HashMap<u32, Val>,
    kept: &RowData,
    session: &[String],
    raised: Option<String>,
) -> String {
    let params = |binds: &HashMap<u32, Val>| {
        let mut ps: Vec<(u32, &Val)> = binds.iter().map(|(k, v)| (*k, v)).collect();
        ps.sort_by_key(|(k, _)| *k);
        ps.iter().map(|(k, v)| format!("${k}={}", pg_lit(v))).collect::<Vec<_>>().join(", ")
    };
    let tables = describe(&HashMap::new(), kept, None);
    let mut parts: Vec<String> = session.to_vec();
    parts.push(format!("VALUES side: {}", params(vals)));
    parts.push(format!("unnest side: {}", params(arrays)));
    parts.push(tables);
    if let Some(r) = raised {
        parts.push(r);
    }
    parts.join("  |  ")
}

/// One observed bag: a label (the returned rows, or a table), its column types when known, and its
/// rows as Postgres's text.
#[derive(Clone, Debug, PartialEq)]
struct Bag {
    label: String,
    types: Option<Vec<String>>,
    rows: Vec<Vec<Option<String>>>,
}

impl Bag {
    fn keys(&self) -> Vec<String> {
        let mut k: Vec<String> = self
            .rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|c| c.as_deref().unwrap_or("\u{0}"))
                    .collect::<Vec<_>>()
                    .join("\u{1}")
            })
            .collect();
        k.sort();
        k
    }
}

fn row_of(r: &postgres::SimpleQueryRow) -> Vec<Option<String>> {
    (0..r.len()).map(|i| r.get(i).map(str::to_string)).collect()
}

/// Run one side under a savepoint of its own and return what it shows: the rows of a query, or a
/// mutation's returned rows and every target table's rows afterwards.
fn run_side(
    db: &mut Db,
    stmt: &str,
    is_query: bool,
    returning: bool,
    reset: &str,
    targets: &[(String, Target)],
) -> Result<Vec<Bag>, SideError> {
    let mut sql = String::from("SAVEPOINT side;\n");
    let mut skip = 1; // statements before the side's own
    if !is_query && !reset.is_empty() {
        sql.push_str(reset);
        sql.push_str(";\n");
        skip += 1;
    }
    sql.push_str(stmt.trim_end().trim_end_matches(';'));
    sql.push_str("\n;\n");
    let mut labels: Vec<String> = Vec::new();
    if is_query || returning {
        labels.push("\u{1}returning".to_string());
    } else {
        labels.push(String::new()); // the statement's own completion, no rows kept
    }
    if !is_query {
        for (key, t) in targets {
            sql.push_str(&format!("SELECT * FROM {};\n", t.reg));
            labels.push(key.clone());
        }
    }
    sql.push_str("ROLLBACK TO SAVEPOINT side");
    let msgs = match db.simple_coded(&sql) {
        Ok(m) => m,
        Err(e) => {
            // A syntax error rejects the whole batch before its savepoint is taken, so this can
            // fail too; the trial's own rollback, which follows, recovers either way. The error the
            // side raised is the one to report.
            let _ = db.exec("ROLLBACK TO SAVEPOINT side");
            return Err(e);
        }
    };
    // One segment of rows per statement, closed by its completion. The layout is known from both
    // ends -- the savepoint (and sequence reset) first, then the side's own statements, then one
    // `SELECT *` per target table, then the rollback -- so a mutation side may be several statements.
    let mut segments: Vec<Vec<Vec<Option<String>>>> = vec![Vec::new()];
    for m in &msgs {
        match m {
            SimpleQueryMessage::Row(r) => segments.last_mut().unwrap().push(row_of(r)),
            SimpleQueryMessage::CommandComplete(_) => segments.push(Vec::new()),
            _ => {}
        }
    }
    segments.pop(); // the empty segment after the last completion
    let tables = labels.len() - 1;
    let own = segments.len().saturating_sub(skip + tables + 1);
    if own == 0 || (is_query && own != 1) {
        return Err(SideError {
            code: None,
            msg: format!("side is not one statement ({} completions)", segments.len()),
        });
    }
    let mut bags: Vec<Bag> = Vec::new();
    if is_query || returning {
        bags.push(Bag {
            label: labels[0].clone(),
            types: None,
            rows: segments[skip..skip + own].concat(),
        });
    }
    for (i, l) in labels[1..].iter().enumerate() {
        bags.push(Bag {
            label: l.clone(),
            types: None,
            rows: std::mem::take(&mut segments[skip + own + i]),
        });
    }
    for b in bags.iter_mut() {
        if let Some((_, t)) = targets.iter().find(|(k, _)| *k == b.label) {
            b.types = Some(t.types.clone());
        }
    }
    Ok(bags)
}

fn finish(db: &mut Db) -> Result<(), String> {
    db.exec("ROLLBACK TO SAVEPOINT trial")
}

/// The result column types of `stmt`, by preparing it.
fn result_types(db: &mut Db, stmt: &str) -> Option<Vec<String>> {
    let st = db
        .guarded(|db| {
            db.trips += 1;
            db.c.prepare(stmt).map_err(|e| msg(&e))
        })
        .ok()?;
    let oids: Vec<u32> = st.columns().iter().map(|c| c.type_().oid()).collect();
    if oids.is_empty() {
        return Some(Vec::new());
    }
    db.trips += 1;
    let rows = db
        .c
        .query(
            "SELECT format_type(o, NULL) FROM unnest($1::oid[]) WITH ORDINALITY AS u(o, i) ORDER BY i",
            &[&oids],
        )
        .ok()?;
    Some(rows.iter().map(|r| r.get::<_, String>(0)).collect())
}

/// A type Postgres has no `=` for, as its error names it.
static NO_EQUALITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"could not identify an equality operator for type (.+)$").unwrap());

/// Whether two bags of one size hold the same rows: `Ok(true)` same, `Ok(false)` different, `Err`
/// when they cannot be compared.
///
/// Rows are the same when their values are equal under Postgres `=`. A type Postgres has no `=` for
/// (`json`, `xml`, `point`, ...) is compared by its text instead -- what `json` keeps verbatim and
/// what a client receives -- while every other column is still compared under `=`. Which types
/// those are is Postgres's to say: each one its error names is read as `text` (an array of it as
/// `text[]`) and the comparison is asked again. A record holding such a type cannot be read as
/// text that way, and stays uncomparable.
fn same_under_eq(db: &mut Db, a: &Bag, ta: &[String], b: &Bag, tb: &[String]) -> Result<bool, String> {
    let (mut ta, mut tb) = (ta.to_vec(), tb.to_vec());
    loop {
        match compare_under_eq(db, a, &ta, b, &tb) {
            Err(e) => {
                let Some(t) = NO_EQUALITY.captures(&e).map(|c| c[1].trim().to_string()) else {
                    return Err(e);
                };
                let changed = as_text(&mut ta, &t) | as_text(&mut tb, &t);
                if !changed {
                    return Err(e);
                }
            }
            done => return done,
        }
    }
}

/// Read every column of type `t`, or an array of it, as text. Whether any was.
fn as_text(types: &mut [String], t: &str) -> bool {
    let mut changed = false;
    for ty in types.iter_mut() {
        if ty == t {
            *ty = "text".to_string();
            changed = true;
        } else if ty.strip_suffix("[]") == Some(t) {
            *ty = "text[]".to_string();
            changed = true;
        }
    }
    changed
}

/// [`same_under_eq`] with the types as given: `Err` also when one of them has no `=`.
///
/// Each cell is read back as a value of its column's type, and the type is named as a value of it
/// can be cast to ([`param_type`]): a result column's type comes with no length, and a cast to
/// `character` or `bit` so named would keep one character, or one bit, of each value, and compare
/// two columns by that alone.
fn compare_under_eq(
    db: &mut Db,
    a: &Bag,
    ta: &[String],
    b: &Bag,
    tb: &[String],
) -> Result<bool, String> {
    if ta.is_empty() || tb.is_empty() {
        return Ok(true); // no columns: equal sizes are equal bags
    }
    let values = |bag: &Bag, types: &[String]| -> String {
        let rows = bag
            .rows
            .iter()
            .map(|r| {
                let cells = r
                    .iter()
                    .zip(types)
                    .map(|(c, t)| {
                        let t = param_type(t);
                        match c {
                            Some(s) => format!("CAST({} AS {t})", ql(s)),
                            None => format!("CAST(NULL AS {t})"),
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("({cells})")
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("(VALUES {rows})")
    };
    let va = values(a, ta);
    let vb = values(b, tb);
    let sql = format!(
        "SELECT ((SELECT count(*) FROM ({va} EXCEPT ALL {vb}) x) + \
                 (SELECT count(*) FROM ({vb} EXCEPT ALL {va}) y))::text"
    );
    // Bags whose rows have different widths, or no common type in some column, hold different rows.
    let msgs = match db.guarded(|db| db.simple(&sql)) {
        Ok(m) => m,
        Err(e)
            if e.contains("same number of columns")
                || e.contains("cannot be matched")
                || e.contains("could not convert type") =>
        {
            return Ok(false)
        }
        Err(e) => return Err(e),
    };
    for m in msgs {
        if let SimpleQueryMessage::Row(r) = m {
            return Ok(r.get(0) == Some("0"));
        }
    }
    Err("no comparison result".to_string())
}

/// Whether `theirs`, one query's rows as it returned them, holds at some place another value than
/// `own`, the other's, in the columns `own`'s query sorts by, under Postgres's `=`: `Ok(false)`
/// where the two lists agree there, and where the two key columns are of two types, under which
/// one value need not sort as the other does. Each side comes with its statement, for the types
/// of its columns. See [`order_broken`].
///
/// The text is compared first. Where it differs at some place, the two lists of keys are compared
/// as two bags of rows numbered by their place, so a `2.0` at a place where the other list has
/// `2.00` is the same value there, as it is to the sort.
fn order_differs(
    db: &mut Db,
    keys: &crate::SortKeys,
    (own, own_sql): (&Bag, &str),
    (theirs, their_sql): (&Bag, &str),
) -> Result<bool, String> {
    if order_broken(&own.rows, &theirs.rows, keys, |_, x, y| x != y).is_none() {
        return Ok(false);
    }
    let t_own = own.types.clone().or_else(|| result_types(db, own_sql));
    let t_theirs = theirs.types.clone().or_else(|| result_types(db, their_sql));
    let (Some(t_own), Some(t_theirs)) = (t_own, t_theirs) else {
        return Err("a side's column types are not known".to_string());
    };
    let of = |types: &[String]| -> Option<Vec<String>> {
        keys.columns.iter().map(|&k| types.get(k).cloned()).collect()
    };
    let (Some(k_own), Some(k_theirs)) = (of(&t_own), of(&t_theirs)) else {
        return Err("a side returns fewer columns than its rows have".to_string());
    };
    if k_own != k_theirs {
        return Ok(false);
    }
    let numbered = |bag: &Bag| Bag {
        label: String::new(),
        types: None,
        rows: bag
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| std::iter::once(Some(i.to_string())).chain(keys.columns.iter().map(|&k| r[k].clone())).collect())
            .collect(),
    };
    let types: Vec<String> = std::iter::once("bigint".to_string()).chain(k_own).collect();
    same_under_eq(db, &numbered(own), &types, &numbered(theirs), &types).map(|same| !same)
}

/// Render a counterexample: the clock, where the pair reads it, the bound params and the rows Postgres
/// accepted.
fn describe(binds: &HashMap<u32, Val>, kept: &RowData, clock: Option<&str>) -> String {
    let mut ps: Vec<(u32, &Val)> = binds.iter().map(|(k, v)| (*k, v)).collect();
    ps.sort_by_key(|(k, _)| *k);
    let params = ps
        .iter()
        .map(|(k, v)| format!("${k}={}", pg_lit(v)))
        .collect::<Vec<_>>()
        .join(", ");
    let tables = kept
        .iter()
        .map(|(t, rows)| {
            let rs = rows
                .iter()
                .map(|r| format!("({})", r.iter().map(pg_lit).collect::<Vec<_>>().join(",")))
                .collect::<Vec<_>>()
                .join("; ");
            format!("{t}=[{rs}]")
        })
        .collect::<Vec<_>>()
        .join("  ");
    let mut parts = Vec::new();
    if let Some(c) = clock {
        parts.push(format!("clock: {c}"));
    }
    if !params.is_empty() {
        parts.push(format!("params: {params}"));
    }
    parts.push(tables);
    parts.join("  |  ")
}

/// What a scan of a table reads, as the analyses see it: its own rows and those of every table that
/// inherits from it, `kids`. A key binds only the table it is declared on, so with any descendant
/// there is none, and a column is NOT NULL only where it is NOT NULL in every one of them (Postgres
/// lets a child drop a NOT NULL its parent has).
///
/// The analyses find a column by its lower-cased name, so two columns whose names differ only in
/// case (`"Id"` and `id`) are one name to them: such a column is NOT NULL in no key and in none of
/// them, and nothing that names it is a key.
fn scan_view(own: &Table, kids: &[&Table]) -> Table {
    let mut view = own.clone();
    let twins: BTreeSet<String> = own
        .cols
        .iter()
        .enumerate()
        .filter(|(i, c)| own.cols[..*i].iter().any(|d| d.name == c.name))
        .map(|(_, c)| c.name.clone())
        .collect();
    if !twins.is_empty() {
        view.keys.retain(|k| !k.iter().any(|c| twins.contains(c)));
        view.nnd_keys.retain(|k| !k.iter().any(|c| twins.contains(c)));
        for c in view.cols.iter_mut().filter(|c| twins.contains(&c.name)) {
            c.notnull = false;
        }
    }
    if !kids.is_empty() {
        view.keys.clear();
        view.nnd_keys.clear();
        for c in view.cols.iter_mut() {
            c.notnull &= kids
                .iter()
                .all(|kt| kt.cols.iter().any(|x| x.name == c.name && x.notnull));
        }
    }
    view
}

/// What the parameter, cut and choice analyses read off a pair, against one reading of its tables.
struct Analysis {
    /// Column name -> (table, index, element domain, is array), for drawing parameter values.
    colloc: HashMap<String, (String, usize, VType, bool)>,
    pneed: HashMap<u32, typing::Need>,
    /// The parameters that are a `LIKE` pattern, whatever else they are.
    plike: HashSet<u32>,
    pcol: HashMap<u32, String>,
    parray: BTreeSet<u32>,
    cuts: Vec<limits::Cut>,
    counted: BTreeMap<u32, BTreeSet<Count>>,
    neutral: HashMap<u32, Val>,
    /// A choice among tied rows that nothing about the result survives: no verdict at all.
    skip: bool,
    /// A choice among tied rows that leaves only the cardinality determined.
    nondet: bool,
}

/// The analyses `test_pair` makes, against the tables `schema` describes: which column each
/// placeholder is drawn from, which row cuts and tie-breaking choices the pair makes, and whether
/// they leave the rows, only their number, or nothing determined. `sides` are what the value
/// heuristics read (under the gather rule, the `VALUES` side alone), `pair` both statements.
///
/// Whether an order is total rests on the tables' keys and NOT NULLs, so it is only as sound as the
/// reading of them is true of the rows the trials load: run on the DDL as read it decides early
/// what cannot be compared at all, and run again on the tables as Postgres holds them it decides
/// what is.
fn analyze(
    sides: (&str, &str),
    pair: (&str, &str),
    finals: &[String],
    schema: &Schema,
    gathered: Option<&Gather>,
    ph_draw: &[pat::Placeholder],
) -> Analysis {
    let ((pa, pb), (a, b)) = (sides, pair);
    let mut coltype: HashSet<String> = HashSet::new();
    let mut colloc: HashMap<String, (String, usize, VType, bool)> = HashMap::new();
    for t in finals {
        for (j, c) in schema[t].cols.iter().enumerate() {
            coltype.insert(c.name.clone());
            colloc
                .entry(c.name.clone())
                .or_insert((t.clone(), j, c.vt, c.array));
        }
    }
    let coltypes: HashMap<String, VType> = colloc
        .iter()
        .filter(|(_, (_, _, _, array))| !array)
        .map(|(name, (_, _, vt, _))| (name.clone(), *vt))
        .collect();
    let pneed = typing::param_needs(pa, pb, &coltypes);
    let plike = typing::like_params(pa, pb);
    let mut pcol = pat::param_cols(pa, pb, &coltype);
    // Under the gather rule each `VALUES` parameter is linked to the column it fills, so it is
    // drawn from what that column holds.
    if let Some(g) = gathered {
        for p in ph_draw {
            if let Some(c) = g.column_of_param(p.n) {
                pcol.entry(p.n).or_insert_with(|| g.cols[c].clone());
            }
        }
    }
    let arraycols: HashSet<String> = colloc
        .iter()
        .filter(|(_, (_, _, _, arr))| *arr)
        .map(|(n, _)| n.clone())
        .collect();
    let parray = pat::array_params(pa, pb, &arraycols);

    let cuts: Vec<limits::Cut> = limits::cuts(a, schema)
        .into_iter()
        .chain(limits::cuts(b, schema))
        .collect();
    let mut counted: BTreeMap<u32, BTreeSet<Count>> = BTreeMap::new();
    for c in &cuts {
        for (n, kind) in &c.params {
            counted.entry(*n).or_default().insert(*kind);
        }
    }
    let neutral: HashMap<u32, Val> = counted
        .iter()
        .filter(|(n, kinds)| !pcol.contains_key(n) && kinds.len() == 1)
        .map(|(n, kinds)| {
            let v = match kinds.first() {
                Some(Count::Offset) => Val::Int(0),
                _ => Val::Int(1_000_000_000),
            };
            (*n, v)
        })
        .collect();
    let open = |c: &limits::Cut| {
        !c.total && (c.fixed || c.params.iter().any(|(n, _)| !neutral.contains_key(n)))
    };
    let cut_nondet = cuts.iter().any(open);
    let choice = limits::choices(a, schema).max(limits::choices(b, schema));
    // A cut under a level that can tell its tied rows apart leaves the cardinality open too, as a
    // `DISTINCT ON` there does ([`limits::Cut::counted`]).
    let skip = choice == limits::Choice::Unbounded || cuts.iter().any(|c| !c.counted && open(c));
    // `array_agg` with no order: DuckDB's path sorts list cells; text cannot be sorted faithfully
    // here, so such a pair compares only cardinality.
    let unordered_agg = [a, b]
        .iter()
        .any(|s| s.to_lowercase().contains("array_agg"));
    let nondet = cut_nondet
        || choice == limits::Choice::Cardinality
        || pat::has_nondet_agg(a, b)
        || unordered_agg;
    Analysis {
        colloc,
        pneed,
        plike,
        pcol,
        parray,
        cuts,
        counted,
        neutral,
        skip,
        nondet,
    }
}

/// Test one pair on Postgres, comparing the rows the two sides return and not their order. The
/// connection must not be inside a transaction.
pub fn test_pair_pg(client: &mut Client, a: &str, b: &str, ddl: &str, cfg: Config) -> Outcome {
    test_pair_pg_sorted(client, a, b, ddl, cfg, &[None, None])
}

/// [`test_pair_pg`], for a pair of queries whose final orderings the caller has read: `sort` is
/// the returned columns each query sorts by, `a`'s then `b`'s ([`crate::Orderings::sorted`]).
///
/// On a trial where the two queries return the same rows, each list is then held against the
/// other's ordering: a query's own list is sorted by its columns, and where the other's holds
/// another value in one of them at some place, under Postgres's `=`, the other returned a list
/// this query never does (`order_broken` in `fuzz::pair`). The pair's verdict is then
/// [`Verdict::NotEquivalentOrder`], unless a later trial tells the rows apart, which is the
/// stronger finding. Nothing is read of the order on a trial whose rows are not compared (a cut
/// among tied rows, [`crate::fuzz::limits`]), under the gather rule, where the two key columns
/// are of two types, or where a level groups by grouping sets that PostgreSQL 17 sorts wrongly
/// ([`limits::grouping_sets_missorted`]).
pub fn test_pair_pg_sorted(
    client: &mut Client,
    a: &str,
    b: &str,
    ddl: &str,
    cfg: Config,
    sort: &[Option<crate::SortKeys>; 2],
) -> Outcome {
    let mut db = Db { c: client, trips: 0 };
    let mut timing = Timing::default();
    let mut probe = None;
    let mut errors = [BTreeSet::new(), BTreeSet::new()];
    let mut verdict = match db.exec("BEGIN") {
        Ok(()) => match run_pair(&mut db, a, b, ddl, cfg, sort, &mut timing, &mut probe, &mut errors) {
            // The rejection probe refutes the pair or ends in the refusal it started from. A DDL
            // Postgres will not apply, or a value it cannot draw, stops it before its question and
            // says nothing about the pair.
            v @ Verdict::NotEquivalentGather(_) => v,
            v => probe.map_or(v, |why| Verdict::NotComparable(format!("gather: {why}"))),
        },
        Err(e) => Verdict::Error(e),
    };
    // Where a default was dropped for the function it calls, the application has functions the DDL does
    // not declare, and one that is missing here may be the application's.
    let may_be_the_applications = |error: &str| timing.dropped_defaults > 0 && error.starts_with("function ");
    // A type read as `text` may be all that is wrong with a statement on these tables.
    if matches!(verdict, Verdict::Error(_)) && timing.stand_ins == 0 {
        for (side, errors) in [a, b].into_iter().zip(&errors) {
            // A refused statement raises the same error in the trials. One that only `EXPLAIN` raises
            // (it takes no `TRUNCATE`) is no refusal.
            let refused = refusal(&mut db, side).filter(|e| errors.contains(e) && !may_be_the_applications(e));
            if let Some(error) = refused {
                timing.engine_refused = true;
                verdict = Verdict::Error(error);
                break;
            }
        }
    }
    let _ = db.exec("ROLLBACK");
    timing.round_trips = db.trips;
    Outcome { verdict, timing }
}

/// `probe_out` is set to the refusal the rejection probe started from, if the probe reads the pair.
/// `errors` takes the errors each statement raised, in Postgres's words, on every trial whose error a
/// verdict may report. The verdict reports one alone, which may be the other statement's, on rows it
/// cannot take.
#[allow(clippy::too_many_arguments)]
fn run_pair(
    db: &mut Db,
    a: &str,
    b: &str,
    ddl: &str,
    cfg: Config,
    sort: &[Option<crate::SortKeys>; 2],
    timing: &mut Timing,
    probe_out: &mut Option<String>,
    errors: &mut [BTreeSet<String>; 2],
) -> Verdict {
    // The clock is an input of each trial, like a placeholder: every read of it, in the DDL's
    // defaults and in both statements, reads the instant the trial sets (see [`clocks`]), as reads
    // of one transaction's clock agree.
    let (a, b, ddl) = (pat::clock_reads(a), pat::clock_reads(b), pat::clock_reads(ddl));
    let (a, b, ddl) = (a.as_str(), b.as_str(), ddl.as_str());
    let clocked = [a, b, ddl].iter().any(|s| s.contains(pat::CLOCK_SCHEMA));
    // A function body reads the real clock, not the trial's: a trigger that stamps a row would
    // stamp it with an instant a statement's own read never sees.
    if clocked && [a, b, ddl].iter().any(|s| pat::reads_clock_in_body(s)) {
        return Verdict::NotComparable("clock: a function body reads the clock".to_string());
    }
    if pat::has_explain(a, b) {
        return Verdict::NotComparable("explain".to_string());
    }
    if pat::has_hard_nondet(a, b) || pat::calls_nondet_function_of(a, b, ddl) {
        return Verdict::NondetSkip;
    }
    // Not every PostgreSQL 17 is built with ICU -- the one the build fetches is not -- so a pair that
    // needs an ICU collation would get a verdict on one machine and an error on another. It gets
    // neither, on any.
    if [a, b, ddl].iter().any(|s| ICU.is_match(s)) {
        return Verdict::NotComparable(
            "an ICU collation, which not every PostgreSQL build has".to_string(),
        );
    }
    let schema = parse_schema(ddl);
    if schema.is_empty() {
        return Verdict::NoSchema;
    }
    // A verdict is a claim about PostgreSQL 17 ([`MAJOR`]), and here 17 does not return what the
    // statement means (#433): its rows would refute a pair that is equivalent, or agree on one
    // that is not. To go when `MAJOR` is 18, which computes these right.
    if limits::grouping_sets_misread(a, &schema) || limits::grouping_sets_misread(b, &schema) {
        return Verdict::NotComparable(
            "grouping-sets: PostgreSQL 17 misreads a grouping column its WHERE holds to one value (right in 18)"
                .to_string(),
        );
    }
    // The same defect, where all it changes is the order of the rows: 17 drops the pinned column
    // from the sort, so the list it returns is not the statement's, and is not read.
    let unread: [Option<crate::SortKeys>; 2] = [None, None];
    let sort = if limits::grouping_sets_missorted(a, &schema) || limits::grouping_sets_missorted(b, &schema) {
        &unread
    } else {
        sort
    };
    let forms = table_forms(a, b, &schema);
    if forms.is_empty() {
        return Verdict::NoTables;
    }
    let finals: Vec<String> = forms.keys().cloned().collect();
    let (ph_a, ph_b) = match (pat::placeholders(a), pat::placeholders(b)) {
        (Ok(pa), Ok(pb)) => (pa, pb),
        (Err(e), _) | (_, Err(e)) => return Verdict::Error(e),
    };
    // A pair of the gather rule's shape is run under that rule: the `unnest` side's arrays are built
    // from the values drawn for the `VALUES` side, so the value heuristics read that side alone.
    //
    // One the rule cannot bind, because a `VALUES` cell has no parameter (a generator, an expression),
    // is still a refutation when Postgres will not prepare its `unnest` side as written while its
    // `VALUES` side runs. No array makes the first run, so no binding makes the two agree. That is
    // all the rejection probe (`probe`) asks: it compares nothing else, and every other outcome of it
    // is the refusal it started from (`test_pair_pg` makes it so).
    let (gathered, probe): (Option<Gather>, Option<String>) = match gather::recognize(a, b) {
        None => (None, None),
        Some(Ok(g)) => (Some(g), None),
        Some(Err(why)) if gather::probe_eligible(&why) => match gather::recognize_for_probe(a, b) {
            Some(g) => (Some(g), Some(why)),
            None => return Verdict::NotComparable(format!("gather: {why}")),
        },
        Some(Err(why)) => return Verdict::NotComparable(format!("gather: {why}")),
    };
    probe_out.clone_from(&probe);
    let (pa, pb, ph_draw) = match &gathered {
        Some(g) if g.values_first => (a, "", &ph_a),
        Some(_) => (b, "", &ph_b),
        None => (a, b, &ph_a),
    };
    let misaligned = if gathered.is_some() { None } else { pat::misalignment(a, b) };

    // --- the parameter, cut and choice analyses, as `test_pair` does them, on the DDL as read;
    // they run again on the tables as Postgres holds them once the DDL has run (below) ---
    let pcast = pat::param_casts(pa, pb);
    // The placeholders drawn for: under the gather rule, the `VALUES` side's alone.
    let pnums: BTreeSet<u32> = match &gathered {
        Some(_) => ph_draw.iter().map(|p| p.n).collect(),
        None => ph_a.iter().chain(&ph_b).map(|p| p.n).collect(),
    };
    let read = analyze((pa, pb), (a, b), &finals, &schema, gathered.as_ref(), ph_draw);
    // The probe compares no outcomes, so what makes them nondeterministic does not stop it.
    if read.skip && probe.is_none() {
        return Verdict::NondetSkip;
    }

    let is_query_a = is_query(a);
    let is_query_b = is_query(b);
    // A query one of whose bindings writes returns rows and leaves tables, as a mutation with a
    // `RETURNING` does, and is observed as one: its rows, then every table the pair names. So is
    // the other side: a query, whose tables are as they were where it writes nothing, or a
    // mutation, which is then compared with it. See [`pat::binding_writes`].
    let writing = (is_query_a && pat::binding_writes(a)) || (is_query_b && pat::binding_writes(b));
    if is_query_a != is_query_b && !writing {
        return Verdict::NotComparable(format!(
            "mixed-kind: {} vs {}",
            if is_query_a { "query" } else { "mutation" },
            if is_query_b { "query" } else { "mutation" },
        ));
    }
    let ret_a = pat::has_returning(a);
    let ret_b = pat::has_returning(b);
    // Whether each side returns rows: a query does, where the pair is observed by what it leaves.
    if (ret_a || (writing && is_query_a)) != (ret_b || (writing && is_query_b)) {
        return Verdict::NotComparable(format!(
            "one-sided RETURNING: {} vs {}",
            if ret_a || is_query_a { "returning" } else { "none" },
            if ret_b || is_query_b { "returning" } else { "none" },
        ));
    }
    // Nor is a list that reads a system column its own statement sets: the two runs differ in
    // those whatever the pair is. See [`pat::returns_row_version`].
    if let Some(why) = pat::returns_row_version(a).or_else(|| pat::returns_row_version(b)) {
        return Verdict::NotComparable(why);
    }

    // --- the schema, verbatim ---
    let started = Instant::now();
    let mut schemas = qualifiers(ddl);
    for parts in forms.values().flatten() {
        if parts.len() >= 2 {
            schemas.insert(parts[parts.len() - 2].clone());
        }
    }
    schemas.retain(|s| !SKIP_SCHEMAS.contains(&s.to_lowercase().as_str()));
    // Placed by the DDL's own references, so the DDL runs as captured; the queries' spelling is
    // honoured below, by moving the table once it exists.
    let mut placed = place_tables(ddl, ddl);
    let mut pre = String::new();
    for s in &schemas {
        pre.push_str(&format!("CREATE SCHEMA IF NOT EXISTS {};\n", qi(s)));
    }
    if !schemas.is_empty() {
        pre.push_str(&format!(
            "SET LOCAL search_path = public, {};\n",
            schemas.iter().map(|s| qi(s)).collect::<Vec<_>>().join(", ")
        ));
    }
    if !pre.is_empty() {
        if let Err(e) = db.exec(&pre) {
            return Verdict::Error(format!("ddl: {e}"));
        }
    }
    let mut stubs: Vec<String> = Vec::new();
    // The functions whose defaults were dropped, in the order the DDL met them.
    let mut dropped: Vec<String> = Vec::new();
    loop {
        let mut sql = String::from("SAVEPOINT ddl;\n");
        for s in &stubs {
            sql.push_str(&format!("CREATE DOMAIN {s} AS text;\n"));
        }
        sql.push_str(&placed);
        match db.exec(&sql) {
            Ok(()) => break,
            Err(e) => {
                if db.exec("ROLLBACK TO SAVEPOINT ddl").is_err() {
                    return Verdict::Error(format!("ddl: {e}"));
                }
                let missing = MISSING_TYPE.captures(&e).map(|c| {
                    c[1].trim_end_matches("[]")
                        .split('.')
                        .map(qi)
                        .collect::<Vec<_>>()
                        .join(".")
                });
                // A column default that calls a function nothing declares is dropped, as DuckDB drops
                // every default: only an INSERT that omits the column can tell.
                let without = MISSING_FUNCTION
                    .captures(&e)
                    .and_then(|c| drop_defaults(&placed, &c[1]).map(|d| (c[1].to_string(), d)));
                match (missing, without) {
                    (Some(m), _) if stubs.len() + dropped.len() < 25 && !stubs.contains(&m) => {
                        stubs.push(m)
                    }
                    (None, Some((f, d))) if stubs.len() + dropped.len() < 25 => {
                        placed = d;
                        dropped.push(f);
                    }
                    _ => return Verdict::Error(format!("ddl: {e}")),
                }
            }
        }
    }
    timing.stand_ins = stubs.len();
    timing.dropped_defaults = dropped.len();
    // A pair no trial ran, on a table whose default called a function of an extension this build
    // cannot load: not comparable here, rather than the error the dropped default caused.
    let unloaded = dropped.iter().find_map(|f| {
        extension_of(f).map(|ext| format!("ddl: {f}() from {ext} does not load here"))
    });
    let failed = |e: String| unloaded.clone().map_or(Verdict::Error(e), Verdict::NotComparable);

    // A table the queries name by one schema, created in another, moves there: it is one table under
    // the spelling the queries use. Named by two schemas, it is two tables to the queries.
    let mut targets: Vec<(String, Target)> = Vec::new();
    // The tables the rows are generated for, as Postgres holds them now: whatever the DDL did to
    // them on the way is what its catalog says.
    let mut tables: BTreeMap<String, Table> = BTreeMap::new();
    for t in &finals {
        let quals: BTreeSet<&String> = forms[t]
            .iter()
            .filter(|p| p.len() >= 2)
            .map(|p| &p[p.len() - 2])
            .collect();
        if quals.len() > 1 {
            return Verdict::NotComparable(format!("table {t} named in several schemas"));
        }
        let found = find_relation(db, t).and_then(|oid| relation(db, oid, Some(&schema[t])));
        let (mut tg, mut table) = match found {
            Ok(found) => found,
            Err(e) => return Verdict::Error(e),
        };
        if let Some(s) = quals.first() {
            if tg.nsp.to_lowercase() != **s {
                if let Err(e) = db.exec(&format!("ALTER TABLE {} SET SCHEMA {}", tg.reg, qi(s))) {
                    return Verdict::Error(format!("ddl: {e}"));
                }
                (tg, table) = match relation(db, tg.oid, Some(&schema[t])) {
                    Ok(found) => found,
                    Err(e) => return Verdict::Error(e),
                };
            }
        }
        targets.push((t.clone(), tg));
        tables.insert(t.clone(), table);
    }
    // A scan of a table reads the rows of every table that inherits from it, so each of those gets
    // rows too: the queries' tables first, in the order they were drawn before, then these.
    let roots: Vec<i64> = targets.iter().map(|(_, tg)| tg.oid).collect();
    let below = match descendants(db, &roots) {
        Ok(d) => d,
        Err(e) => return Verdict::Error(e),
    };
    let mut keyed: HashMap<i64, String> =
        targets.iter().map(|(k, tg)| (tg.oid, k.clone())).collect();
    let mut loaded: Vec<String> = finals.clone();
    for &(_, child) in &below {
        if keyed.contains_key(&child) {
            continue;
        }
        let (tg, table) = match relation(db, child, None) {
            Ok(found) => found,
            Err(e) => return Verdict::Error(e),
        };
        let mut key = tg.reg.clone();
        if tables.contains_key(&key) {
            key = format!("{key}#{child}");
        }
        keyed.insert(child, key.clone());
        loaded.push(key.clone());
        tables.insert(key.clone(), table);
        targets.push((key, tg));
    }
    // The tables above are the ones a statement reads or writes. A row of one is accepted only
    // where each table it references holds the row it names, so every table reached from them
    // through a FOREIGN KEY gets rows as well, after all of those: a pair with no such table draws
    // what it drew before. No statement names one of these, so what is asked of the tables the
    // statements touch (a volatile default, a trigger, the rows a mutation leaves) is not asked
    // of them.
    let scanned = targets.len();
    let roots: Vec<i64> = targets.iter().map(|(_, tg)| tg.oid).collect();
    let refs = match references(db, &roots) {
        Ok(r) => r,
        Err(e) => return Verdict::Error(e),
    };
    for &(_, parent) in &refs {
        if keyed.contains_key(&parent) {
            continue;
        }
        let (tg, table) = match relation(db, parent, None) {
            Ok(found) => found,
            Err(e) => return Verdict::Error(e),
        };
        let mut key = tg.reg.clone();
        if tables.contains_key(&key) {
            key = format!("{key}#{parent}");
        }
        keyed.insert(parent, key.clone());
        loaded.push(key.clone());
        tables.insert(key.clone(), table);
        targets.push((key, tg));
    }
    // The order rows are inserted in: a referenced table before the ones that reference it.
    let all_oids: Vec<i64> = targets.iter().map(|(_, tg)| tg.oid).collect();
    let insert_order = parents_first(&all_oids, &refs);
    // Each table's foreign keys by the place of their tables and columns here, for the
    // constraint trials below (`constraints::refer`). A pair with no foreign key asks nothing.
    let key_columns = if refs.is_empty() {
        Vec::new()
    } else {
        match reference_columns(db, &all_oids) {
            Ok(k) => k,
            Err(e) => return Verdict::Error(e),
        }
    };
    let fks: Vec<Vec<Fk>> = targets
        .iter()
        .map(|(k, tg)| {
            let place = |key: &String, name: &String| tables[key].cols.iter().position(|c| c.name == *name);
            key_columns
                .iter()
                .filter(|(child, ..)| *child == tg.oid)
                .filter_map(|(_, parent, cols, to)| {
                    let parent = targets.iter().position(|(_, p)| p.oid == *parent)?;
                    let cols: Option<Vec<usize>> = cols.iter().map(|c| place(k, c)).collect();
                    let to: Option<Vec<usize>> = to.iter().map(|c| place(&targets[parent].0, c)).collect();
                    Some(Fk { cols: cols?, parent, to: to? })
                })
                .collect()
        })
        .collect();
    // The analyses run again on what a scan of each of the queries' tables reads, since an order
    // they found total on the DDL as read need not be total on the rows loaded.
    let mut scan: Schema = schema.clone();
    for (k, tg) in targets.iter().filter(|(k, _)| finals.contains(k)) {
        let kids: Vec<&Table> = below
            .iter()
            .filter(|(root, _)| *root == tg.oid)
            .filter_map(|(_, c)| keyed.get(c))
            .map(|ck| &tables[ck])
            .collect();
        scan.insert(k.clone(), scan_view(&tables[k], &kids));
    }
    let held = analyze((pa, pb), (a, b), &finals, &scan, gathered.as_ref(), ph_draw);
    if held.skip && probe.is_none() {
        return Verdict::NondetSkip;
    }
    let nondet = read.nondet || held.nondet;
    let Analysis {
        colloc,
        pneed,
        plike,
        pcol,
        parray,
        cuts,
        counted,
        neutral,
        ..
    } = held;
    let mutates = !is_query_a || !is_query_b || writing;
    let reset = if mutates {
        db.trips += 1;
        match db.c.query(
            "SELECT coalesce('DO $r$ BEGIN ' || string_agg(format('PERFORM setval(%L, %s, false);', \
                    c.oid::regclass::text, s.seqstart), ' ') || ' END $r$', '') \
             FROM pg_sequence s JOIN pg_class c ON c.oid = s.seqrelid",
            &[],
        ) {
            Ok(rows) => rows.first().map(|r| r.get::<_, String>(0)).unwrap_or_default(),
            Err(e) => return Verdict::Error(msg(&e)),
        }
    } else {
        String::new()
    };
    // A column default that calls a volatile function (`gen_random_uuid()`, `clock_timestamp()`, a
    // user function not declared otherwise) draws a value of its own on each side, so two inserts
    // that omit the column fill it differently whatever they are; only the number of rows each side
    // leaves is a fact about the statements. `nextval` is the exception: sequences are reset before
    // each side. Every function a default calls, built-in or not, is named in its stored expression
    // tree, as a `:funcid` or an operator's `:opfuncid`; `pg_depend` would miss the built-in ones,
    // on which no dependency is recorded.
    let volatile_default = mutates && {
        let regs: Vec<String> = targets[..scanned].iter().map(|(_, t)| t.reg.clone()).collect();
        db.trips += 1;
        match db.c.query(
            "SELECT EXISTS (SELECT 1 FROM pg_attrdef ad \
               CROSS JOIN LATERAL regexp_matches(ad.adbin::text, ':(?:op)?funcid ([0-9]+)', 'g') AS m \
               JOIN pg_proc p ON p.oid = m[1]::oid \
              WHERE ad.adrelid = ANY (ARRAY(SELECT r::regclass::oid FROM unnest($1::text[]) AS r)) \
                AND p.provolatile = 'v' AND p.oid <> 'nextval(regclass)'::regprocedure)",
            &[&regs],
        ) {
            Ok(rows) => rows.first().map(|r| r.get::<_, bool>(0)).unwrap_or(true),
            Err(e) => return Verdict::Error(msg(&e)),
        }
    };
    let nondet = nondet || volatile_default;
    // What Postgres stored decides, not the text: a default that still reads the real clock (a
    // spelling the rewrite does not know) would give an insert an instant no statement reads.
    if clocked && mutates {
        let regs: Vec<String> = targets[..scanned].iter().map(|(_, t)| t.reg.clone()).collect();
        db.trips += 1;
        match db.c.query(
            "SELECT EXISTS (SELECT 1 FROM pg_attrdef ad \
              WHERE ad.adrelid = ANY (ARRAY(SELECT r::regclass::oid FROM unnest($1::text[]) AS r)) \
                AND regexp_replace(pg_get_expr(ad.adbin, ad.adrelid), 'sqleq_clock\\.\\w+\\(\\)', '', 'g') \
                    ~* '\\m(now|statement_timestamp|transaction_timestamp)\\(|\\m(current_timestamp|current_date|current_time|localtimestamp|localtime)\\M|''(now|today|tomorrow|yesterday)''')",
            &[&regs],
        ) {
            Ok(rows) if rows.first().is_some_and(|r| r.get::<_, bool>(0)) => {
                return Verdict::NotComparable("clock: a column default reads the clock".to_string());
            }
            Ok(_) => {}
            Err(e) => return Verdict::Error(msg(&e)),
        }
    }
    let clocks = clocks();
    // Each side's parameter types: inferred by Postgres, or failing that, inferred with the
    // heuristics' column links declared as hints. The generator's domain for a placeholder is taken
    // only where both sides agree on it.
    let hints: BTreeMap<u32, String> = pnums
        .iter()
        .filter_map(|n| {
            let (t, idx, _, col_array) = colloc.get(pcol.get(n)?)?;
            let ty = targets.iter().find(|(k, _)| k == t)?.1.col_types[*idx].clone()?;
            Some((*n, if parray.contains(n) && !col_array { format!("{ty}[]") } else { ty }))
        })
        .collect();
    let infer = |db: &mut Db, sql: &str, ph: &[pat::Placeholder]| {
        side_types(db, sql, ph, &BTreeMap::new())
            .or_else(|| side_types(db, sql, ph, &hints))
            .unwrap_or_default()
    };
    let types_a = infer(db, a, &ph_a);
    let types_b = infer(db, b, &ph_b);
    // Under the gather rule the two sides number their parameters apart, so neither side's types say
    // anything about the other's: the steps below that bind `$N` alike are skipped, and the one
    // check is whether each side prepares as written. Postgres types a gather pair's parameters from
    // its cells and casts, and a side it cannot prepare can never run, whatever a literal written in
    // its place makes of it.
    let prepares = |db: &mut Db, sql: &str, ph: &[pat::Placeholder]| {
        side_types(db, sql, ph, &BTreeMap::new()).is_some()
    };
    let prepared = gathered
        .as_ref()
        .map(|_| (prepares(db, a, &ph_a), prepares(db, b, &ph_b)));
    // The probe goes on only where Postgres will not prepare the `unnest` side as written and will
    // prepare the `VALUES` side. Anywhere else the arrays it would hand an opaque cell's column are
    // made up, and nothing run under them is an outcome of the pair.
    if let (Some(why), Some(g), Some((pa, pb))) = (&probe, &gathered, prepared) {
        let (values_prepares, unnest_prepares) = if g.values_first { (pa, pb) } else { (pb, pa) };
        if unnest_prepares || !values_prepares {
            return Verdict::NotComparable(format!("gather: {why}"));
        }
    }
    // One `$N` is one value, of one type, in both statements. Where a side leaves a placeholder
    // untyped (`SELECT $2 AS x`, which Postgres cannot prepare without being told), the type the
    // other side gives it is the one the application bound; untyped, it would be read as text.
    let fill = |db: &mut Db,
                sql: &str,
                ph: &[pat::Placeholder],
                mine: &BTreeMap<u32, String>,
                other: &BTreeMap<u32, String>| {
        if gathered.is_some() || ph.iter().all(|p| mine.contains_key(&p.n)) {
            return mine.clone();
        }
        let mut declared = hints.clone();
        declared.extend(other.iter().map(|(n, t)| (*n, t.clone())));
        declared.extend(mine.iter().map(|(n, t)| (*n, t.clone())));
        side_types(db, sql, ph, &declared).unwrap_or_else(|| mine.clone())
    };
    let types_b = fill(db, b, &ph_b, &types_b, &types_a);
    let types_a = fill(db, a, &ph_a, &types_a, &types_b);
    // An array on one side and a scalar on the other is not one value bound to both: the caller
    // pairs those placeholders some other way (a row of a VALUES list and an element of an array,
    // say), so no binding by index compares what the caller paired. Postgres would even run such a
    // pair -- an array assigns to a text column as its text -- and refute what it never meant.
    // Where Postgres cannot type a side, the casts that side writes itself still say which of its
    // placeholders are arrays.
    let shapes = |sql: &str, types: &BTreeMap<u32, String>| {
        let mut out = pat::param_cast_shapes(sql);
        out.extend(types.iter().map(|(n, t)| (*n, t.clone())));
        out
    };
    let (shapes_a, shapes_b) = (shapes(a, &types_a), shapes(b, &types_b));
    for n in pnums.iter().filter(|_| gathered.is_none()) {
        if let (Some(x), Some(y)) = (shapes_a.get(n), shapes_b.get(n)) {
            if x.ends_with(']') != y.ends_with(']') {
                return Verdict::NotComparable(format!(
                    "param-shape: ${n} is {x} on one side and {y} on the other"
                ));
            }
        }
    }
    // Postgres resolves a placeholder nothing constrains -- `SELECT $2 AS x` -- to `text`. That is a
    // default, not evidence: where the other side gives the same `$N` a specific type, that type is
    // the one the application bound, and the defaulted side is prepared again with it declared.
    // A side that casts the placeholder itself (`$1::text`) typed it on purpose, and keeps its type.
    let prefer = |db: &mut Db,
                  sql: &str,
                  ph: &[pat::Placeholder],
                  mine: BTreeMap<u32, String>,
                  other: &BTreeMap<u32, String>| {
        let cast = pat::param_casts(sql, "");
        let declared: BTreeMap<u32, String> = mine
            .iter()
            .map(|(n, t)| match other.get(n) {
                Some(o)
                    if t == "text"
                        && o != "text"
                        && !o.ends_with("[]")
                        && !cast.contains_key(n) =>
                {
                    (*n, o.clone())
                }
                _ => (*n, t.clone()),
            })
            .collect();
        if gathered.is_some() || declared == mine {
            return mine;
        }
        side_types(db, sql, ph, &declared).unwrap_or(mine)
    };
    let types_b = prefer(db, b, &ph_b, types_b, &types_a);
    let types_a = prefer(db, a, &ph_a, types_a, &types_b);
    let mut pgtypes: HashMap<u32, (VType, bool)> = HashMap::new();
    // The type Postgres named for each of those, which says more than its domain does: `money`
    // is drawn as a number and holds no `NaN`.
    let mut ptext: HashMap<u32, String> = HashMap::new();
    let types_vals = match &gathered {
        Some(g) if !g.values_first => &types_b,
        _ => &types_a,
    };
    for &n in pnums.iter().filter(|_| gathered.is_some()) {
        if let Some(x) = types_vals.get(&n).and_then(|t| vtype_of(t)) {
            pgtypes.insert(n, x);
            ptext.insert(n, types_vals[&n].clone());
        }
    }
    for &n in pnums.iter().filter(|_| gathered.is_none()) {
        let va = types_a.get(&n).and_then(|t| vtype_of(t));
        let vb = types_b.get(&n).and_then(|t| vtype_of(t));
        match (va, vb) {
            (Some(x), Some(y)) if x == y => {
                pgtypes.insert(n, x);
                // Two names for one domain (`numeric` and `money`) say nothing more than it.
                if types_a.get(&n) == types_b.get(&n) {
                    ptext.insert(n, types_a[&n].clone());
                }
            }
            (Some(x), None) if !types_b.contains_key(&n) => {
                pgtypes.insert(n, x);
                ptext.insert(n, types_a[&n].clone());
            }
            (None, Some(y)) if !types_a.contains_key(&n) => {
                pgtypes.insert(n, y);
                ptext.insert(n, types_b[&n].clone());
            }
            _ => {}
        }
    }
    // Under the gather rule: the values worth trying for each `VALUES` parameter, and why, if at all,
    // one side raising where the other does not says nothing about the pair here.
    let plan = match &gathered {
        Some(g) => {
            let declared = |col: &str| -> Vec<String> {
                targets[..scanned]
                    .iter()
                    .flat_map(|(k, tg)| {
                        tables[k].cols.iter().zip(&tg.col_types).filter_map(|(c, t)| {
                            (c.name.to_lowercase() == col).then(|| t.clone()).flatten()
                        })
                    })
                    .collect()
            };
            let mut boundary: BTreeMap<u32, Vec<String>> = BTreeMap::new();
            let mut meets: BTreeMap<u32, Vec<String>> = BTreeMap::new();
            let mut zoned = false;
            for &n in &pnums {
                let (Some(c), Some(ty)) = (g.column_of_param(n), types_vals.get(&n)) else {
                    continue;
                };
                if ty.ends_with(']') {
                    continue;
                }
                let mut meet = g.types_meeting(c);
                for col in g.columns_fed(c) {
                    meet.extend(declared(col));
                }
                let (vs, z) = gather::boundary_values(ty, &meet);
                zoned |= z;
                if !vs.is_empty() {
                    boundary.insert(n, vs);
                }
                meets.insert(n, meet);
            }
            let regs: Vec<String> = targets[..scanned].iter().map(|(_, t)| t.reg.clone()).collect();
            db.trips += 1;
            let rewritten = match db.c.query(
                "SELECT EXISTS (SELECT 1 FROM pg_trigger WHERE NOT tgisinternal \
                   AND tgrelid = ANY (ARRAY(SELECT r::regclass::oid FROM unnest($1::text[]) AS r))) \
                 OR EXISTS (SELECT 1 FROM pg_rewrite WHERE rulename <> '_RETURN' \
                   AND ev_class = ANY (ARRAY(SELECT r::regclass::oid FROM unnest($1::text[]) AS r)))",
                &[&regs],
            ) {
                Ok(rows) => rows.first().is_none_or(|r| r.get::<_, bool>(0)),
                Err(e) => return Verdict::Error(msg(&e)),
            };
            let unheard = if timing.stand_ins + timing.dropped_defaults > 0 {
                Some("the DDL was repaired to run")
            } else if rewritten {
                Some("a target table has a trigger or a rule")
            } else {
                None
            };
            Some((boundary, zoned, unheard, meets))
        }
        None => None,
    };
    timing.ddl_ms = started.elapsed().as_secs_f64() * 1000.0;

    // The literals each column is compared with, as values of its type, per table in column order.
    // Where there are any, another `--trials / 4` trials, drawn from a stream of their own after
    // all the others, give each such column one of them in about half its rows. The trials before
    // them draw exactly what they drew without, so a pair can only gain a counterexample.
    let lits = literals::harvest(a, b);
    let mut literal_pools: BTreeMap<String, Vec<Vec<Val>>> = BTreeMap::new();
    for t in &loaded {
        let tg = targets.iter().find(|(k, _)| k == t).map(|(_, tg)| tg);
        let pools: Vec<Vec<Val>> = tables[t]
            .cols
            .iter()
            .enumerate()
            .map(|(j, c)| {
                let ty = tg.and_then(|tg| tg.col_types.get(j).cloned().flatten());
                match (lits.get(&c.name), ty) {
                    (Some(ls), Some(ty)) if !c.array => literals::values(c.vt, &ty, ls),
                    _ => Vec::new(),
                }
            })
            .collect();
        if pools.iter().any(|p| !p.is_empty()) {
            literal_pools.insert(t.clone(), pools);
        }
    }
    let literal_trials = if literal_pools.is_empty() { 0 } else { cfg.trials / 4 };

    // The special values of each column's type (`gen::specials`): the infinities of a date or a
    // timestamp, `NaN` and the infinities of a `numeric` or a float, the empty string. Where a
    // column or a parameter has any, another `--trials / 4` trials, after the literal ones and
    // from a stream of their own, give each such column one in about half its rows and each such
    // parameter one about half the time. So here too a pair can only gain a counterexample. A
    // trial of these that raises says nothing of the pair (`'infinity'::date - 'infinity'::date`
    // is an error), and is not the run's last error.
    let mut special_pools: BTreeMap<String, Vec<Vec<Val>>> = BTreeMap::new();
    for t in &loaded {
        let tg = targets.iter().find(|(k, _)| k == t).map(|(_, tg)| tg);
        let pools: Vec<Vec<Val>> = tables[t]
            .cols
            .iter()
            .enumerate()
            .map(|(j, c)| match tg.and_then(|tg| tg.col_types.get(j).cloned().flatten()) {
                Some(ty) if !c.array => specials(c.vt, Some(&ty)),
                _ => Vec::new(),
            })
            .collect();
        if pools.iter().any(|p| !p.is_empty()) {
            special_pools.insert(t.clone(), pools);
        }
    }
    let special_params =
        pgtypes.iter().any(|(n, (vt, _))| !specials(*vt, ptext.get(n).map(String::as_str)).is_empty());
    let special_trials = if special_pools.is_empty() && !special_params { 0 } else { cfg.trials / 4 };

    // The wider reading of the pair's literals (`literals::harvest_wide`): one compared with an
    // expression of a column, one a `CASE` holds its operand against, and a constant with a cast
    // or an operator in it, which the server is asked for once. Where it gives a column a value
    // its literal pool has not got, another `--trials / 4` trials, after every other and from a
    // stream of their own, draw from both. The literal trials keep their pools, so here too a
    // pair can only gain a counterexample.
    let wide = literals::harvest_wide(a, b);
    let mut asked: Vec<String> = Vec::new();
    for side in wide.values().flatten() {
        if let literals::Side::Constant(q) = side {
            if !asked.contains(q) {
                asked.push(q.clone());
            }
        }
    }
    let made = if asked.is_empty() { BTreeMap::new() } else { constants(db, &asked) };
    // Per table and column: the values the wider reading adds, and the column's type.
    let mut added: BTreeMap<String, Vec<(Vec<Val>, String)>> = BTreeMap::new();
    for t in &loaded {
        let tg = targets.iter().find(|(k, _)| k == t).map(|(_, tg)| tg);
        let narrow = literal_pools.get(t);
        let cols: Vec<(Vec<Val>, String)> = tables[t]
            .cols
            .iter()
            .enumerate()
            .map(|(j, c)| {
                let ty = tg.and_then(|tg| tg.col_types.get(j).cloned().flatten());
                let (Some(sides), Some(ty), false) = (wide.get(&c.name), ty, c.array) else {
                    return (Vec::new(), String::new());
                };
                let lits: Vec<literals::Lit> = sides
                    .iter()
                    .filter_map(|s| match s {
                        literals::Side::Lit(l) => Some(l.clone()),
                        literals::Side::Constant(q) => made.get(q).cloned(),
                    })
                    .collect();
                let held = narrow.map_or(&[][..], |p| p[j].as_slice());
                let new = literals::values(c.vt, &ty, &lits).into_iter().filter(|v| !held.contains(v));
                (new.collect(), ty)
            })
            .collect();
        added.insert(t.clone(), cols);
    }
    // A literal held against an expression need not be a value of the column under it
    // (`EXTRACT(year FROM ts) = 2020`), and a row with one would only be rejected. An integer or a
    // date is made to fit (`literals::values`); any other is kept where the type reads it.
    let texts = |v: &Val| match v {
        Val::Str(s) | Val::Uuid(s) => Some(s.clone()),
        _ => None,
    };
    let candidates: Vec<(String, String)> = added
        .values()
        .flatten()
        .flat_map(|(vals, ty)| vals.iter().filter_map(texts).map(move |s| (ty.clone(), s)))
        .collect();
    if let Some(read) = readable(db, &candidates) {
        let mut read = read.into_iter();
        for (vals, _) in added.values_mut().flatten() {
            vals.retain(|v| texts(v).is_none() || read.next().unwrap_or(true));
        }
    }
    let mut wide_pools: BTreeMap<String, Vec<Vec<Val>>> = BTreeMap::new();
    for (t, cols) in added {
        if cols.iter().all(|(vals, _)| vals.is_empty()) {
            continue;
        }
        let narrow = literal_pools.get(&t);
        let pools = cols
            .into_iter()
            .enumerate()
            .map(|(j, (vals, _))| narrow.map_or(Vec::new(), |p| p[j].clone()).into_iter().chain(vals).collect())
            .collect();
        wide_pools.insert(t, pools);
    }
    let wide_trials = if wide_pools.is_empty() { 0 } else { cfg.trials / 4 };

    // Each parameter is drawn on its own: toward a value its column holds, not toward the values
    // of one row. So where a difference shows only on a row that several parameters must select,
    // `tenant = $1 AND status = $2 AND kind = $3 AND created_at::date = $4`, the chance that they
    // agree on one falls with every parameter. Where parameters are compared with two or more
    // columns of one table, a last `--trials / 4` trials, from a stream of their own after every
    // other, bind them to the values of one row the table holds. The columns they are bound from
    // take their special values there as well, since the row that tells two statements apart is
    // often the one that holds one (`created_at = 'infinity'`). Not under the gather rule, whose
    // parameters are the rows a statement stores and are drawn to meet none; nor for a pair whose
    // parameters do not line up.
    //
    // Which column a parameter is compared with is read off the parsed statements
    // (`links::row_links`), not off `pcol`, which goes by a bare word beside `$N`: it reads no
    // quoted name, and takes the first table that has a column of that name. Which of those
    // comparisons bind is `row_bindings`'s to say, and in which of the trials, `Binding::binds_in`'s.
    let row_links = if gathered.is_none() && misaligned.is_none() {
        row_bindings(links::row_links(pa, pb, &scan), &scan, &loaded, &neutral, &pgtypes, &parray)
    } else {
        BTreeMap::new()
    };
    // The pools a row trial draws from: a column's literals, as a wide or else a literal trial
    // draws them, and for a column a parameter is bound from its special values too. A column no
    // parameter is bound from takes none, so that a test of it (`deleted_at IS NULL`) keeps the
    // odds an ordinary trial gives it.
    let mut row_pools: BTreeMap<String, Vec<Vec<Val>>> = BTreeMap::new();
    if !row_links.is_empty() {
        for t in &loaded {
            let literals = wide_pools.get(t).or_else(|| literal_pools.get(t));
            let pools: Vec<Vec<Val>> = (0..tables[t].cols.len())
                .map(|j| {
                    let mut pool = literals.map_or(Vec::new(), |p| p[j].clone());
                    if row_links.get(t).is_some_and(|ps| ps.iter().any(|b| b.col == j)) {
                        for v in special_pools.get(t).map_or(&[][..], |p| p[j].as_slice()) {
                            if !pool.contains(v) {
                                pool.push(v.clone());
                            }
                        }
                    }
                    pool
                })
                .collect();
            if pools.iter().any(|p| !p.is_empty()) {
                row_pools.insert(t.clone(), pools);
            }
        }
    }
    let row_trials = if row_links.is_empty() { 0 } else { cfg.trials / 4 };

    // The values no trial above draws (`gen::extended`, #329). Ordinary ones the small domains
    // leave out: a negative integer and one of two digits, a fraction, a string of more than one
    // character or in upper case. And every value of a column whose type the
    // generator has no domain for, a range, a multirange, a bit string, an enum or a composite,
    // or a domain over one: such a column is drawn as an integer or a string, Postgres rejects
    // each row that holds one, and its table stays empty, or NULL wherever the column is.
    //
    // What a column's type is made of is read off the catalog (`type_facts`), and a value is kept
    // only where the column's declared type reads it (`readable`), so that `ab` is no value of a
    // `varchar(1)` and `-1` none of a domain whose check refuses it. Where a column or a
    // parameter has any, a last `--trials / 4` trials, after every other and from a stream of
    // their own, draw them: a column in about half its cells, or in every cell that is not NULL
    // where its type has no ordinary domain, and a parameter of a number or a string type about
    // half the time. These trials count toward nothing, as the row trials do not, so a pair can
    // only gain a counterexample. Not under the gather rule, nor for a pair whose parameters do
    // not line up, as for the row trials.
    let mut extended_pools: BTreeMap<String, Vec<Extended>> = BTreeMap::new();
    let mut extended_params = false;
    if gathered.is_none() && misaligned.is_none() {
        let keys: BTreeSet<(i64, i32)> =
            targets.iter().flat_map(|(_, tg)| tg.col_oids.iter().copied()).collect();
        let facts = type_facts(db, &keys);
        // Per type, typmod and whether the generator draws arrays for the column: the values, and
        // the name of the type each is checked against.
        let mut by_type: BTreeMap<((i64, i32), bool), (Extended, String)> = BTreeMap::new();
        for (t, tg) in &targets {
            for (c, key) in tables[t].cols.iter().zip(&tg.col_oids) {
                if by_type.contains_key(&(*key, c.array)) {
                    continue;
                }
                if let Some((shape, name)) = column_shape(&facts, *key, c.array) {
                    let drawn = Extended {
                        pool: gen::extended(&shape),
                        only: !matches!(shape, Shape::Base(..)),
                    };
                    by_type.insert((*key, c.array), (drawn, name));
                }
            }
        }
        let candidates: Vec<(String, String)> = by_type
            .values()
            .flat_map(|(drawn, name)| drawn.pool.iter().map(move |v| (name.clone(), scalar_text(v))))
            .collect();
        let mut read = readable_each(db, &candidates).into_iter();
        for (drawn, _) in by_type.values_mut() {
            drawn.pool.retain(|_| read.next().unwrap_or(false));
        }
        for (t, tg) in &targets {
            let pools: Vec<Extended> = tables[t]
                .cols
                .iter()
                .zip(&tg.col_oids)
                .map(|(c, key)| by_type.get(&(*key, c.array)).map(|(drawn, _)| drawn.clone()).unwrap_or_default())
                .collect();
            if pools.iter().any(|drawn| !drawn.pool.is_empty()) {
                extended_pools.insert(t.clone(), pools);
            }
        }
        // A parameter that counts rows keeps its count, and takes none.
        extended_params = pgtypes.keys().any(|n| {
            !neutral.contains_key(n) && ptext.get(n).is_some_and(|ty| !extended_scalars(ty).is_empty())
        });
    }
    let extended_trials = if extended_pools.is_empty() && !extended_params { 0 } else { cfg.trials / 4 };

    // A parameter bound to NULL (#382). Two statements are equivalent when they agree under every
    // binding, and NULL is one: `a = $1` selects no row under it, and `a IS NOT DISTINCT FROM $1`
    // the rows where `a` is NULL. No trial above binds one, since every draw for a parameter is
    // of a value. So a last `--trials / 4` trials, after every other and from a stream of their
    // own, each bind one parameter to NULL, the parameters in turn, and draw the rows and the
    // other parameters as a literal trial does.
    //
    // A parameter takes part where every side that uses it has a type for it, so that the NULL
    // is written as a parameter of that type bound to NULL is read (`CAST(NULL AS integer)`): a
    // bare `NULL` is of no type, and Postgres resolves it otherwise than a typed parameter where
    // an operator or a function is chosen by it. An array parameter is NULL as a whole. A
    // parameter that counts rows keeps its count: `LIMIT NULL` is no limit, which is a question
    // of how many rows come back and not of which.
    //
    // These trials count toward nothing, as the row and the extended trials do not, so a pair can
    // only gain a counterexample. Not under the gather rule, where a NULL parameter is a NULL
    // cell and the rule reads those itself, nor for a pair whose parameters do not line up.
    let null_params: Vec<u32> = if gathered.is_none() && misaligned.is_none() {
        let typed = |n: u32, ph: &[pat::Placeholder], types: &BTreeMap<u32, String>| {
            !ph.iter().any(|p| p.n == n) || types.contains_key(&n)
        };
        pnums
            .iter()
            .copied()
            .filter(|n| !neutral.contains_key(n) && typed(*n, &ph_a, &types_a) && typed(*n, &ph_b, &types_b))
            .collect()
    } else {
        Vec::new()
    };
    let null_trials = if null_params.is_empty() { 0 } else { cfg.trials / 4 };

    // The pattern of a `LIKE` matched against a column (#520). `c LIKE $1` links `$1` to `c` as
    // `c = $1` does, so every draw above is of a value the column holds or of one of its type,
    // and none has a wildcard in it: `LIKE` is `=` on every trial, whatever the seed, and
    // `c LIKE $1` is never told from `c = $1`. So a last `--trials / 4` trials, after every other
    // and from a stream of their own, draw the rows and the parameters as a literal trial does,
    // and such a parameter about half the time as a pattern with a wildcard
    // ([`gen::like_pattern`]).
    //
    // A parameter takes part where it is the pattern of a `LIKE`, an `ILIKE` or a `SIMILAR TO`
    // in either statement ([`typing::like_params`], whatever else the slot is), the pair links
    // it to a text column that the type Postgres gave it fits, and no cast makes it anything but
    // text. These trials count toward nothing, as the NULL trials do not, so a pair can only gain
    // a counterexample; and by the NULL trials' rule, not under the gather rule nor for a pair
    // whose parameters do not line up.
    let pattern_params: HashSet<u32> = if gathered.is_none() && misaligned.is_none() {
        pnums
            .iter()
            .copied()
            .filter(|n| {
                let pg = pgtypes.get(n).copied();
                let is_array = match pg {
                    Some((_, arr)) => arr,
                    None => parray.contains(n),
                };
                let cast = pcast
                    .get(n)
                    .map(|t| if is_array { array_element_type(t) } else { t.clone() })
                    .and_then(|t| cast_target(&t));
                plike.contains(n)
                    && !neutral.contains_key(n)
                    && cast.is_none_or(|ct| ct == CastTarget::V(VType::Varchar))
                    && pcol.get(n).and_then(|c| colloc.get(c)).is_some_and(|(_, _, vt, _)| {
                        *vt == VType::Varchar && pg.is_none_or(|(p, _)| compatible(p, *vt))
                    })
            })
            .collect()
    } else {
        HashSet::new()
    };
    let pattern_trials = if pattern_params.is_empty() { 0 } else { cfg.trials / 4 };

    // The rows the schema's own constraints let in (#603). Every draw above is of a small
    // domain or of a value the pair names, column by column. So a table takes no drawn row
    // where a `CHECK` holds a `NOT NULL` column to other values (`state IN ('on', 'off')`,
    // `level >= 10`), and seldom one where its rows must name a row of another table by a key
    // of several columns; the pair is then compared with that table empty on every trial.
    // Where the schema has a `CHECK` that holds a column against constants, or a foreign key,
    // a last `--trials / 4` trials, after every other and from a stream of their own, draw for
    // it (`constraints`):
    //
    // - a column so held takes the values its `CHECK` accepts, and the pair's literals for it as
    //   far as the `CHECK` leaves room, in every cell that is not NULL;
    // - a column of a type with no ordinary domain takes its extended values, as in an
    //   extended trial, and any other column is drawn as in a literal trial;
    // - the tables are drawn and loaded one by one, a referenced table first, and a foreign key
    //   is filled from a row Postgres accepted into the table it references, all its columns
    //   together.
    //
    // Postgres still decides which rows are valid. These trials count toward nothing, as the
    // pattern trials do not, so a pair can only gain a counterexample; and by the same rule,
    // not under the gather rule nor for a pair whose parameters do not line up.
    let mut constraint_pools: Vec<Vec<Pool<Val>>> = Vec::new();
    if gathered.is_none() && misaligned.is_none() {
        let held_to = constraints::checks(&constraints::read_postgres(ddl));
        for (t, tg) in &targets {
            let checked = held_to.get(&bare_relation(&tg.reg));
            let literals = wide_pools.get(t).or_else(|| literal_pools.get(t));
            let pools = tables[t]
                .cols
                .iter()
                .enumerate()
                .map(|(j, c)| {
                    let (Some(ty), false) = (tg.col_types.get(j).cloned().flatten(), c.array) else {
                        return Pool::default();
                    };
                    let held = checked.and_then(|h| h.get(&c.name)).map_or(&[][..], Vec::as_slice);
                    let room = constraints::room(c.vt, held);
                    let takes = |v: &Val| room.takes(constraints::measure(c.vt, v));
                    let own = literals.map_or(&[][..], |p| p[j].as_slice());
                    Pool::new(!held.is_empty(), constraints::values(c.vt, &ty, held), own, takes)
                })
                .collect();
            constraint_pools.push(pools);
        }
    }
    let constrained = fks.iter().any(|f| !f.is_empty()) || constraint_pools.iter().flatten().any(|p| p.held);
    let constraint_trials =
        if constrained && gathered.is_none() && misaligned.is_none() { cfg.trials / 4 } else { 0 };
    timing.trials = cfg.total_trials() + literal_trials + special_trials + wide_trials;
    timing.row_trials = row_trials;
    timing.extended_trials = extended_trials;
    timing.null_trials = null_trials;
    timing.pattern_trials = pattern_trials;
    timing.constraint_trials = constraint_trials;

    let mut full_rng = StdRng::seed_from_u64(cfg.seed);
    let mut small_rng = StdRng::seed_from_u64(cfg.seed ^ SMALL_STREAM);
    let mut literal_rng = StdRng::seed_from_u64(cfg.seed ^ LITERAL_STREAM);
    let mut special_rng = StdRng::seed_from_u64(cfg.seed ^ SPECIAL_STREAM);
    let mut wide_rng = StdRng::seed_from_u64(cfg.seed ^ WIDE_STREAM);
    let mut row_rng = StdRng::seed_from_u64(cfg.seed ^ ROW_STREAM);
    let mut extended_rng = StdRng::seed_from_u64(cfg.seed ^ EXTENDED_STREAM);
    let mut null_rng = StdRng::seed_from_u64(cfg.seed ^ NULL_STREAM);
    let mut pattern_rng = StdRng::seed_from_u64(cfg.seed ^ PATTERN_STREAM);
    let mut constraint_rng = StdRng::seed_from_u64(cfg.seed ^ CONSTRAINT_STREAM);
    // Set once a special trial has run into the statement timeout: the rest of them are skipped.
    // And the same for the row trials, for the extended trials, for the NULL trials, for the
    // pattern trials and for the constraint trials.
    let mut constraint_over = false;
    let mut special_over = false;
    let mut row_over = false;
    let mut extended_over = false;
    let mut null_over = false;
    let mut pattern_over = false;
    let small_trials = cfg.trials / 4;
    let mut last_err: Option<String> = None;
    let mut ok_trials = 0usize;
    // The first instance on which the two sides returned the same rows as two lists, where the
    // caller says how each is sorted (`sort`).
    let mut out_of_order: Option<String> = None;
    // Under the gather rule: the trials whose drawn values failed their parameters' types, and the
    // last such trial's casts, one per parameter.
    let mut cast_failures = 0usize;
    let mut failed_casts: Vec<(u32, String, String)> = Vec::new();
    let mut typed: HashSet<u32> = HashSet::new();
    if let Err(e) = db.exec("SAVEPOINT trial") {
        return Verdict::Error(e);
    }

    // What the trials before the row, the extended, the NULL and the pattern trials found, which
    // those leave as it is.
    let mut before_rows: Option<(Option<String>, usize)> = None;
    let given = timing.trials + row_trials + extended_trials + null_trials + pattern_trials + constraint_trials;
    for i in 0..given {
        // A further round is over at its time, whatever it has run ([`crate::fuzz::Further`]).
        if cfg.over() {
            break;
        }
        let block = trial_block(
            i,
            cfg.total_trials(),
            literal_trials,
            special_trials,
            wide_trials,
            row_trials,
            extended_trials,
            null_trials,
            pattern_trials,
        );
        let (literal, special, wide, row) =
            (block == Block::Literal, block == Block::Special, block == Block::Wide, block == Block::Row);
        let extended = block == Block::Extended;
        let null = block == Block::Null;
        let pattern = block == Block::Pattern;
        let constraint = block == Block::Constraint;
        // A row trial, an extended trial, a NULL trial, a pattern trial and a constraint trial
        // count toward nothing the verdict rests on: none is one of the trials that ran, and
        // what one raises is not reported.
        let uncounted = row || extended || null || pattern || constraint;
        if (special && special_over) || (row && row_over) {
            continue;
        }
        // The extended trials are given up once one of them has run into the statement timeout,
        // and are not begun where a special or a row trial has: a statement that one value keeps
        // running may be kept running by another. Nor are they begun where no trial before them
        // ran both sides: the pair's verdict is then the error those raised, which is no verdict
        // to turn into a counterexample.
        if extended && (special_over || row_over || extended_over || ok_trials == 0) {
            continue;
        }
        // And the NULL trials by the same rule.
        if null && (special_over || row_over || extended_over || null_over || ok_trials == 0) {
            continue;
        }
        // And the pattern trials.
        if pattern && (special_over || row_over || extended_over || null_over || pattern_over || ok_trials == 0) {
            continue;
        }
        // And the constraint trials.
        let any_over = special_over || row_over || extended_over || null_over || pattern_over || constraint_over;
        if constraint && (any_over || ok_trials == 0) {
            continue;
        }
        if uncounted && before_rows.is_none() {
            before_rows = Some((last_err.clone(), ok_trials));
        }
        let t_trial = Instant::now();
        // A further round gives a statement less time than the session does, and no more than is
        // left of the round. Set in the trial, so that it is gone with it.
        if let Some(limit) = cfg.statement_limit() {
            if let Err(e) = db.exec(&format!("SET LOCAL statement_timeout = {}", limit.as_millis().max(1))) {
                return Verdict::Error(e);
            }
        }
        // By the trial's number, not the generator, so every value drawn is the one it would be.
        let clock = clocked.then(|| clocks[i % clocks.len()].as_str());
        if let Some(c) = clock {
            if let Err(e) = db.exec(&format!("SET LOCAL sqleq.clock = '{c}'")) {
                return Verdict::Error(e);
            }
        }
        // Where a `timestamp` and a `timestamptz` meet under the gather rule, every other trial runs
        // in a zone with daylight saving, the one setting under which the two read a value apart.
        let zone = match &plan {
            Some((_, true, _, _)) if i % 2 == 1 => Some(gather::DST_ZONE),
            _ => None,
        };
        if let Some(z) = zone {
            if let Err(e) = db.exec(&format!("SET LOCAL TimeZone = '{z}'")) {
                return Verdict::Error(e);
            }
        }
        let session: Vec<String> = clock
            .map(|c| format!("clock: {c}"))
            .into_iter()
            .chain(zone.map(|z| format!("TimeZone: {z}")))
            .collect();
        let small = block == Block::Ordinary && i % 5 == 4 && i / 5 < small_trials;
        let rng: &mut StdRng = if constraint {
            &mut constraint_rng
        } else if pattern {
            &mut pattern_rng
        } else if null {
            &mut null_rng
        } else if extended {
            &mut extended_rng
        } else if row {
            &mut row_rng
        } else if wide {
            &mut wide_rng
        } else if special {
            &mut special_rng
        } else if literal {
            &mut literal_rng
        } else if small {
            &mut small_rng
        } else {
            &mut full_rng
        };
        let mut rowdata: RowData = RowData::new();
        // A constraint trial draws each table as it loads it, below.
        for t in loaded.iter().filter(|_| !constraint) {
            let table = &tables[t];
            let size = if small {
                small_size(rng, cfg.nrows)
            } else {
                cfg.nrows
            };
            let mut rows: Vec<Vec<Val>> = Vec::with_capacity(size);
            let pools = if row {
                row_pools.get(t)
            } else if wide {
                wide_pools.get(t)
            } else if special {
                special_pools.get(t)
            } else {
                // A NULL trial draws the pair's literals too: what a parameter's NULL changes is
                // seen on the rows the rest of the statement selects. And so does a pattern trial.
                literal_pools.get(t).filter(|_| literal || null || pattern)
            };
            // An extended trial draws each column its own way (`randval_extended`), and from no
            // other pool.
            let extended_cols = extended_pools.get(t).filter(|_| extended);
            let mut past = 0usize;
            for _ in 0..size {
                let mut row: Vec<Val> = table
                    .cols
                    .iter()
                    .enumerate()
                    .map(|(j, c)| match (extended_cols, pools.map(|p| &p[j])) {
                        (Some(cols), _) => randval_extended(c, &cols[j].pool, cols[j].only, rng),
                        (None, Some(pool)) if !pool.is_empty() && rng.random_bool(0.5) => {
                            pool.choose(rng).unwrap().clone()
                        }
                        _ => randval_col(c, rng),
                    })
                    .collect();
                if cfg.further.is_some() {
                    let own = |j: usize| past_domain(table, extended_pools.get(t), j, &mut past);
                    table.widen(&rows, &mut row, &Val::Null, rng, own);
                }
                if table.admits(&rows, &row) {
                    rows.push(row);
                }
            }
            rowdata.insert(t.clone(), rows);
        }
        // A constraint trial: the tables in the order they are inserted in, each drawn and then
        // loaded, so that a row's foreign keys are filled from rows Postgres has accepted into
        // the tables they reference. A table's rows go in as one statement, and row by row
        // where Postgres rejects that. The rows it kept are the trial's rows: the parameters
        // are drawn toward what they hold, as toward the rows drawn in any other trial.
        if constraint {
            let mut taken: Vec<Vec<Vec<Val>>> = vec![Vec::new(); targets.len()];
            for &ti in &insert_order {
                let (t, tg) = &targets[ti];
                let table = &tables[t];
                let nullable: Vec<bool> = table.cols.iter().map(|c| !c.notnull).collect();
                let own_values = extended_pools.get(t);
                let mut rows: Vec<Vec<Val>> = Vec::with_capacity(cfg.nrows);
                let mut past = 0usize;
                for _ in 0..cfg.nrows {
                    let mut row: Vec<Val> = table
                        .cols
                        .iter()
                        .enumerate()
                        .map(|(j, c)| {
                            let drawn = constraint_pools[ti][j].cell(!c.notnull, &Val::Null, rng);
                            drawn.unwrap_or_else(|| match own_values.map(|cols| &cols[j]) {
                                Some(values) if values.only => randval_extended(c, &values.pool, true, rng),
                                _ => randval_col(c, rng),
                            })
                        })
                        .collect();
                    constraints::refer(&mut row, &fks[ti], ti, &taken, &rows, &nullable, &Val::Null, rng);
                    if cfg.further.is_some() {
                        let own = |j: usize| past_domain(table, own_values, j, &mut past);
                        table.widen(&rows, &mut row, &Val::Null, rng, own);
                    }
                    if table.admits(&rows, &row) {
                        rows.push(row);
                    }
                }
                let drawn = rows.len();
                let batched = match insert_sql(tg, &rows.iter().collect::<Vec<_>>()) {
                    None => true,
                    Some(sql) => db.exec(&format!("SAVEPOINT ins; {sql}; RELEASE SAVEPOINT ins")).is_ok(),
                };
                if batched {
                    taken[ti] = rows;
                } else {
                    if let Err(e) = db.exec("ROLLBACK TO SAVEPOINT ins") {
                        return Verdict::Error(e);
                    }
                    for row in rows {
                        let Some(sql) = insert_sql(tg, &[&row]) else { continue };
                        match db.exec(&format!("SAVEPOINT r; {sql}; RELEASE SAVEPOINT r")) {
                            Ok(()) => taken[ti].push(row),
                            Err(_) => {
                                if let Err(e) = db.exec("ROLLBACK TO SAVEPOINT r") {
                                    return Verdict::Error(e);
                                }
                            }
                        }
                    }
                }
                // Not among the rows the verdict rests on, but among the table's own: a table
                // these trials got a row into was not empty on every instance the pair was run
                // on ([`Timing::caveat`]).
                let by_table = timing.rows_by_table.entry(t.clone()).or_default();
                by_table.0 += drawn;
                by_table.1 += taken[ti].len();
            }
            for ((t, _), rows) in targets.iter().zip(taken) {
                rowdata.insert(t.clone(), rows);
            }
        }

        let mut binds: HashMap<u32, Val> = HashMap::new();
        let mut cutting: HashSet<u32> = HashSet::new();
        for &n in &pnums {
            // The type Postgres inferred decides the placeholder's shape, and the heuristics' column
            // link and cast only where their type fits it: a link to a same-named column of another
            // table, or of another type, is a wrong link.
            let pg = pgtypes.get(&n).copied();
            let fits = |vt: VType| pg.is_none_or(|(p, _)| compatible(p, vt));
            let linked = pcol.get(&n).and_then(|c| colloc.get(c));
            let loc = linked.filter(|(_, _, vt, _)| fits(*vt));
            let is_array = match pg {
                Some((_, arr)) => arr,
                None => parray.contains(&n),
            };
            if loc.is_none() != linked.is_none() || is_array != parray.contains(&n) {
                typed.insert(n);
            }
            let present: Vec<Val> = match loc {
                Some((t, idx, _, col_array)) => rowdata[t]
                    .iter()
                    .filter(|r| r[*idx] != Val::Null)
                    .flat_map(|r| match (&r[*idx], col_array) {
                        (Val::List(elems), true) => elems
                            .iter()
                            .filter(|e| **e != Val::Null)
                            .cloned()
                            .collect::<Vec<_>>(),
                        (v, _) => vec![v.clone()],
                    })
                    .collect(),
                None => Vec::new(),
            };
            let cast = pcast
                .get(&n)
                .map(|t| {
                    if is_array {
                        array_element_type(t)
                    } else {
                        t.clone()
                    }
                })
                .and_then(|t| cast_target(&t))
                .filter(|ct| loc.is_none() || *ct != CastTarget::V(VType::Varchar))
                .filter(|ct| match ct {
                    CastTarget::V(v) => fits(*v),
                    _ => true,
                });
            let col_survives_cast = match (cast, loc) {
                (Some(CastTarget::V(v)), Some((_, _, vt, _))) => v == *vt,
                (Some(_), _) => false,
                (None, _) => true,
            };
            // The heuristics' need types a column by its bare name, which may be a same-named
            // column of another table, so it too decides only where it fits.
            let need = pneed.get(&n).copied().filter(|need| match need {
                typing::Need::Type(CastTarget::V(v)) => fits(*v),
                typing::Need::NumericString => fits(VType::Integer) || fits(VType::Varchar),
                _ => true,
            });
            if need != pneed.get(&n).copied() {
                typed.insert(n);
            }
            // The special values of the type the parameter is drawn at: its cast's, else its
            // column's, else the one Postgres gave it. By the type as it is named, so that a type
            // the generator only stands in for (`money`, drawn as a number) takes none.
            let special_vals: Vec<Val> = if !special {
                Vec::new()
            } else {
                match (cast, loc, pg) {
                    (Some(CastTarget::V(v)), _, _) => {
                        let text = pcast.get(&n).map(|t| if is_array { array_element_type(t) } else { t.clone() });
                        specials(v, text.as_deref())
                    }
                    (Some(_), _, _) => Vec::new(),
                    (None, Some((t, idx, vt, _)), _) => {
                        let text = targets.iter().find(|(k, _)| k == t).and_then(|(_, tg)| tg.col_types.get(*idx).cloned().flatten());
                        specials(*vt, text.as_deref())
                    }
                    (None, None, Some((vt, _))) => specials(vt, ptext.get(&n).map(String::as_str)),
                    (None, None, None) => Vec::new(),
                }
            };
            // The extended values of that type, read by the same three. A parameter's type is
            // known by its name alone, so only a number or a string type has any.
            let extended_vals: Vec<Val> = if !extended {
                Vec::new()
            } else {
                let text = match (cast, loc, pg) {
                    (Some(CastTarget::V(_)), _, _) => {
                        pcast.get(&n).map(|t| if is_array { array_element_type(t) } else { t.clone() })
                    }
                    (Some(_), _, _) => None,
                    (None, Some((t, idx, _, _)), _) => targets
                        .iter()
                        .find(|(k, _)| k == t)
                        .and_then(|(_, tg)| tg.col_types.get(*idx).cloned().flatten()),
                    (None, None, Some(_)) => ptext.get(&n).cloned(),
                    (None, None, None) => None,
                };
                text.map_or(Vec::new(), |t| extended_scalars(&t))
            };
            let mut pick = |rng: &mut StdRng| -> Val {
                if need == Some(typing::Need::NumericString) {
                    return randval_need(typing::Need::NumericString, rng);
                }
                // On a special trial, about half the time, one of them.
                if !special_vals.is_empty() && rng.random_bool(0.5) {
                    return special_vals.choose(rng).unwrap().clone();
                }
                // And on an extended trial, one of those.
                if !extended_vals.is_empty() && rng.random_bool(0.5) {
                    return extended_vals.choose(rng).unwrap().clone();
                }
                // On a pattern trial, about half the time, a pattern with a wildcard for the
                // parameter that is one: a value of the column never has one.
                if pattern && pattern_params.contains(&n) && rng.random_bool(0.5) {
                    return like_pattern(&present, rng);
                }
                if col_survives_cast && !present.is_empty() && rng.random_bool(0.75) {
                    present.choose(rng).unwrap().clone()
                } else if let Some(ct) = cast {
                    randval_cast(ct, rng)
                } else if let Some((_, _, vt, _)) = loc {
                    randval(*vt, false, rng)
                } else if let Some(need) = need {
                    randval_need(need, rng)
                } else if let Some((vt, _)) = pg {
                    // Where `test_pair` falls back to an integer drawn from nothing, the type
                    // Postgres inferred for the placeholder decides the domain.
                    typed.insert(n);
                    randval(vt, false, rng)
                } else {
                    randval(VType::Integer, false, rng)
                }
            };
            let v = if let Some(v) = neutral.get(&n) {
                if small && rng.random_bool(0.5) {
                    cutting.insert(n);
                    let count = match counted.get(&n).and_then(|k| k.first()) {
                        Some(Count::Offset) => rng.random_range(1..=cfg.nrows.max(1)),
                        _ => rng.random_range(0..=cfg.nrows),
                    };
                    Val::Int(count as i64)
                } else {
                    v.clone()
                }
            } else if is_array {
                let k = rng.random_range(1..=3);
                let mut elems = Vec::with_capacity(k);
                for _ in 0..k {
                    elems.push(pick(rng));
                }
                Val::List(elems)
            } else {
                pick(rng)
            };
            binds.insert(n, v);
        }
        // A NULL trial: one parameter is NULL, the one whose turn it is.
        if null {
            let k = i - (timing.trials + row_trials + extended_trials);
            binds.insert(null_params[k % null_params.len()], Val::Null);
        }

        // The gather rule: on every other trial each parameter takes a value of its own, out of the
        // domains the draws share with the tables (`gather::fresh`), so that the rows meet neither
        // the table's nor each other on a key. These are the trials that run in another zone too.
        if let (true, Some((_, _, _, meets))) = (i % 2 == 1, &plan) {
            for (n, v) in binds.iter_mut() {
                let meet = meets.get(n).map_or(&[][..], Vec::as_slice);
                *v = gather::fresh(v, *n, types_vals.get(n).map_or("", String::as_str), meet);
            }
        }
        // On some trials a parameter takes a value just past a narrower type its value meets, then
        // the `unnest` side's array `$p` is `VALUES` column `p`, row by row.
        let mut arrays: HashMap<u32, Val> = HashMap::new();
        // Whether a boundary value was given: such a trial's error does not replace an earlier
        // one, which says more about why the ordinary trials did not run.
        let mut boundary_trial = false;
        if let (Some(g), Some((boundary, _, _, _))) = (&gathered, &plan) {
            if i % 3 == 2 {
                for (n, vs) in boundary {
                    if rng.random_bool(0.5) {
                        binds.insert(*n, Val::Str(vs.choose(rng).unwrap().clone()));
                        boundary_trial = true;
                    }
                }
            }
            for (p, _) in &g.args {
                let c = Gather::column_of(*p);
                let column = g
                    .rows
                    .iter()
                    .map(|r| match &r[c] {
                        gather::Cell::Param(n, _) => binds.get(n).cloned().unwrap_or(Val::Null),
                        // Only the probe binds a pair with one, and it compares nothing run under
                        // what is made up here (see `probe`).
                        gather::Cell::Null | gather::Cell::Opaque => Val::Null,
                    })
                    .collect();
                arrays.insert(*p, Val::List(column));
            }
            // A value its parameter's own type does not hold is no binding of the `VALUES` side.
            let mut checks: Vec<(u32, String, String)> = binds
                .iter()
                .filter_map(|(n, v)| {
                    let t = types_vals.get(n)?;
                    Some((*n, t.clone(), format!("CAST({} AS {})", pg_lit(v), param_type(t))))
                })
                .collect();
            checks.sort();
            if !checks.is_empty() {
                let casts: Vec<&str> = checks.iter().map(|(_, _, c)| c.as_str()).collect();
                let sql = format!("SELECT {}", casts.join(", "));
                if let Err(e) = db.guarded(|db| db.simple(&sql)) {
                    if let Err(e2) = finish(db) {
                        return Verdict::Error(e2);
                    }
                    cast_failures += 1;
                    // A special trial's values are not the ones to say what the others lacked.
                    if !special {
                        failed_casts = checks;
                        if !boundary_trial || last_err.is_none() {
                            last_err = Some(format!(
                                "gather: a value drawn is not of its parameter's type: {e}"
                            ));
                        }
                    }
                    timing.trial_ms.push(t_trial.elapsed().as_secs_f64() * 1000.0);
                    continue;
                }
            }
        }

        // Load the instance, a referenced table before the ones that reference it: one statement
        // per table when every row is accepted, else row by row, twice, so that the rows of tables
        // that reference each other still find the row they name.
        let mut kept: RowData = RowData::new();
        // A constraint trial's rows are loaded already, and are all kept.
        let all: Vec<String> = insert_order
            .iter()
            .filter(|_| !constraint)
            .map(|&i| &targets[i])
            .filter_map(|(k, t)| insert_sql(t, &rowdata[k].iter().collect::<Vec<_>>()))
            .collect();
        // A row trial's rows are not counted among the ones the verdict rests on, here and below:
        // whether a table was empty on every trial is said of the trials that count. Nor are an
        // extended trial's.
        if !uncounted {
            timing.rows_tried += rowdata.values().map(Vec::len).sum::<usize>();
        }
        let batched = all.is_empty()
            || db
                .exec(&format!("SAVEPOINT ins; {}; RELEASE SAVEPOINT ins", all.join("; ")))
                .is_ok();
        if batched {
            kept = rowdata.clone();
        } else {
            if let Err(e) = db.exec("ROLLBACK TO SAVEPOINT ins") {
                return Verdict::Error(e);
            }
            let mut pending: Vec<(String, usize)> = insert_order
                .iter()
                .map(|&i| &targets[i].0)
                .flat_map(|k| (0..rowdata[k].len()).map(move |j| (k.clone(), j)))
                .collect();
            for _pass in 0..2 {
                let mut failed = Vec::new();
                for (k, j) in pending {
                    let t = &targets.iter().find(|(kk, _)| *kk == k).unwrap().1;
                    let Some(sql) = insert_sql(t, &[&rowdata[&k][j]]) else {
                        continue;
                    };
                    match db.exec(&format!("SAVEPOINT r; {sql}; RELEASE SAVEPOINT r")) {
                        Ok(()) => kept.entry(k.clone()).or_default().push(rowdata[&k][j].clone()),
                        Err(_) => {
                            if let Err(e) = db.exec("ROLLBACK TO SAVEPOINT r") {
                                return Verdict::Error(e);
                            }
                            failed.push((k, j));
                        }
                    }
                }
                pending = failed;
            }
        }
        for t in &loaded {
            kept.entry(t.clone()).or_default();
        }
        if !uncounted {
            timing.rows_kept += kept.values().map(Vec::len).sum::<usize>();
            for t in &loaded {
                let e = timing.rows_by_table.entry(t.clone()).or_default();
                e.0 += rowdata.get(t).map_or(0, Vec::len);
                e.1 += kept.get(t).map_or(0, Vec::len);
            }
        }

        // A row trial: the parameters compared with one table's columns take the values of one row
        // the table holds. Of the rows Postgres kept, since a row it rejected is in no instance; and
        // of those the ones with the fewest NULLs in the columns bound from, since a parameter is
        // left as it was drawn where the row holds NULL, which no comparison selects.
        if row {
            // Which of the block's row trials this is, which decides whether the parameters whose
            // comparison excludes the row's own value are bound too (`Binding::binds_in`).
            let k = i - timing.trials;
            for (t, params) in &row_links {
                let rows = &kept[t];
                let nulls = |r: &Vec<Val>| params.iter().filter(|b| r[b.col] == Val::Null).count();
                let Some(fewest) = rows.iter().map(nulls).min() else { continue };
                let candidates: Vec<&Vec<Val>> = rows.iter().filter(|r| nulls(r) == fewest).collect();
                let chosen = candidates[rng.random_range(0..candidates.len())];
                // The ones that select the row last, so that a parameter met both ways keeps the
                // value that selects.
                let in_order = params.iter().filter(|b| !b.selects).chain(params.iter().filter(|b| b.selects));
                for &Binding { param: n, col: idx, param_array, col_array, .. } in in_order.filter(|b| b.binds_in(k)) {
                    // A date parameter given a timestamp's text reads its date: say so in the
                    // value, so that a counterexample shows what the statement compared.
                    let as_param = |v: &Val| match (v, pgtypes.get(&n)) {
                        (Val::Ts(s), Some((VType::Date, _))) => {
                            Val::Date(s.split(' ').next().unwrap_or(s).to_string())
                        }
                        _ => v.clone(),
                    };
                    let value = match (&chosen[idx], col_array) {
                        (Val::Null, _) => continue,
                        (Val::List(elems), true) if param_array => Val::List(elems.clone()),
                        (Val::List(elems), true) => match elems.iter().find(|e| **e != Val::Null) {
                            Some(e) => as_param(e),
                            None => continue,
                        },
                        (v, _) => as_param(v),
                    };
                    match binds.get_mut(&n) {
                        // An array parameter compared with a scalar column: its first element.
                        Some(Val::List(elems)) if param_array && !matches!(value, Val::List(_)) => match elems.first_mut()
                        {
                            Some(first) => *first = value,
                            None => elems.push(value),
                        },
                        Some(bound) => *bound = value,
                        None => {}
                    }
                }
            }
        }

        let (sub_a, sub_b) = match &gathered {
            // The `VALUES` side's parameters as Postgres types them; the `unnest` side's arrays as
            // literals, which each argument's own cast types.
            Some(g) => {
                let typed: BTreeMap<u32, String> =
                    types_vals.iter().map(|(n, t)| (*n, param_type(t))).collect();
                let (vals, ph_vals, unn, ph_unn) =
                    if g.values_first { (a, &ph_a, b, &ph_b) } else { (b, &ph_b, a, &ph_a) };
                let sv = substitute(vals, ph_vals, &binds, &typed);
                let su = substitute(unn, ph_unn, &arrays, &BTreeMap::new());
                if g.values_first {
                    (sv, su)
                } else {
                    (su, sv)
                }
            }
            None => (substitute(a, &ph_a, &binds, &types_a), substitute(b, &ph_b, &binds, &types_b)),
        };
        // What each side is observed by: `(false, true)`, a statement's rows and its tables, for a
        // query that writes.
        let (seen_a, seen_b) = ((is_query_a && !writing, ret_a || writing), (is_query_b && !writing, ret_b || writing));
        let side_a = run_side(db, &sub_a, seen_a.0, seen_a.1, &reset, &targets[..scanned]);
        // Under the gather rule a side that raises is an outcome to compare, so the other runs too.
        let side_b = match &side_a {
            Ok(_) => run_side(db, &sub_b, seen_b.0, seen_b.1, &reset, &targets[..scanned]),
            Err(_) if gathered.is_some() => run_side(db, &sub_b, seen_b.0, seen_b.1, &reset, &targets[..scanned]),
            Err(_) => Err(SideError { code: None, msg: String::new() }),
        };
        let (ra, rb) = match (side_a, side_b) {
            (Ok(ra), Ok(rb)) => (ra, rb),
            (side_a, side_b) => {
                if let Err(e2) = finish(db) {
                    return Verdict::Error(e2);
                }
                let e = match (&side_a, &side_b) {
                    (Err(e), _) | (_, Err(e)) => e.clone(),
                    _ => unreachable!("one side failed"),
                };
                if !special && !uncounted {
                    for (errors, side) in errors.iter_mut().zip([&side_a, &side_b]) {
                        if let Err(SideError { code: Some(_), msg }) = side {
                            errors.insert(msg.clone());
                        }
                    }
                }
                if e.msg.contains("statement timeout") {
                    // A special value can make a statement run without end (a recursion that
                    // stops at a date it never reaches, since `infinity + 1` is `infinity`), which
                    // says nothing of the pair. The next special trial would wait out the
                    // timeout too, so the rest of them are given up.
                    if special {
                        special_over = true;
                        timing.trial_ms.push(t_trial.elapsed().as_secs_f64() * 1000.0);
                        continue;
                    }
                    // A row trial's rows hold special values too.
                    if row {
                        row_over = true;
                        timing.trial_ms.push(t_trial.elapsed().as_secs_f64() * 1000.0);
                        continue;
                    }
                    // And an extended trial's a negative integer, from which a recursion that
                    // counts down to zero never gets there.
                    if extended {
                        extended_over = true;
                        timing.trial_ms.push(t_trial.elapsed().as_secs_f64() * 1000.0);
                        continue;
                    }
                    // And a NULL trial's a count that is no number (`generate_series(1, NULL)` ends
                    // at once; a recursion that stops at `n = $1` never does).
                    if null {
                        null_over = true;
                        timing.trial_ms.push(t_trial.elapsed().as_secs_f64() * 1000.0);
                        continue;
                    }
                    // And a pattern trial's `%` selects every row where a value selects a few.
                    if pattern {
                        pattern_over = true;
                        timing.trial_ms.push(t_trial.elapsed().as_secs_f64() * 1000.0);
                        continue;
                    }
                    // And a constraint trial's a value a `CHECK` lets in, far from the small
                    // domains, and tables as full as their foreign keys allow.
                    if constraint {
                        constraint_over = true;
                        timing.trial_ms.push(t_trial.elapsed().as_secs_f64() * 1000.0);
                        continue;
                    }
                    return Verdict::Error(e.msg);
                }
                // The gather rule's one outcome beside two result sets: one side raises and the other
                // does not. It counts only when nothing but the two statements explains it.
                let one_sided = match (&side_a, &side_b, prepared) {
                    (Ok(_), Err(e), Some((ran, _))) => Some(("B", "A", e, ran)),
                    (Err(e), Ok(_), Some((_, ran))) => Some(("A", "B", e, ran)),
                    _ => None,
                };
                // The `VALUES` side must prepare as written whichever side raised: its parameters
                // need not be cast, so where Postgres cannot type them, a client declaring their
                // types could make it run, or fail, otherwise than here. The `unnest` side casts
                // every parameter, so its failing to prepare is the statement's own.
                let values_prepares = match (&gathered, prepared) {
                    (Some(g), Some((pa, pb))) => if g.values_first { pa } else { pb },
                    _ => false,
                };
                if let (Some((who, other, e, ran)), Some((_, _, unheard, _))) = (one_sided, &plan) {
                    let code = e.code.as_deref().unwrap_or("-");
                    let why_not = if !tells_apart(e.code.as_deref()) {
                        Some("an error that does not tell the statements apart")
                    } else if !ran {
                        Some("the side that ran does not prepare as written")
                    } else if !values_prepares {
                        Some("the VALUES side does not prepare as written")
                    } else {
                        *unheard
                    };
                    // Under the probe only the `unnest` side raising is a finding: it is the side that
                    // does not prepare. The `VALUES` side raising says that trial's values did not run.
                    let unnest_side = match &gathered {
                        Some(g) if g.values_first => "B",
                        _ => "A",
                    };
                    let why_not = match why_not {
                        None if probe.is_some() && who != unnest_side => {
                            Some("under the probe, only the unnest side's raising is a finding")
                        }
                        w => w,
                    };
                    match why_not {
                        None => {
                            timing.typed_params = typed.len();
                            let raised = match &probe {
                                Some(_) => format!(
                                    "{who} does not prepare as written: {code} ({}); {other} runs",
                                    e.msg
                                ),
                                None => format!("{who} raises {code} ({}); {other} does not", e.msg),
                            };
                            let w = describe_gather(&binds, &arrays, &kept, &session, Some(raised));
                            return Verdict::NotEquivalentGather(w);
                        }
                        Some(_) if special || uncounted || (boundary_trial && last_err.is_some()) => {}
                        Some(w) => {
                            last_err =
                                Some(format!("{who} alone raised {code}: {} (skipped: {w})", e.msg))
                        }
                    }
                } else if !e.msg.is_empty() && !special && !uncounted && (!boundary_trial || last_err.is_none()) {
                    last_err = Some(e.msg);
                }
                timing.trial_ms.push(t_trial.elapsed().as_secs_f64() * 1000.0);
                continue;
            }
        };
        // A side that does not prepare as written can never run; a literal in its place running is
        // no outcome of it.
        if prepared.is_some_and(|(pa, pb)| !(pa && pb)) {
            if let Err(e2) = finish(db) {
                return Verdict::Error(e2);
            }
            last_err = Some("gather: a side ran that does not prepare as written".to_string());
            timing.trial_ms.push(t_trial.elapsed().as_secs_f64() * 1000.0);
            continue;
        }
        // A row trial is not counted among the trials that ran. Where every earlier trial raised,
        // the pair's verdict is that error, and a trial added here can only turn a verdict into a
        // counterexample. An extended trial is not counted either, nor a NULL trial, and none of
        // either runs where every earlier trial raised.
        if !uncounted {
            ok_trials += 1;
        }
        if misaligned.is_some() {
            let _ = finish(db);
            break;
        }
        let cuts_here =
            |c: &limits::Cut| !c.total && c.params.iter().any(|(n, _)| cutting.contains(n));
        let trial_nondet = nondet || cuts.iter().any(cuts_here);
        // A count bound to cut, in a cut whose tied rows a level above can tell apart: nothing to
        // compare on this trial.
        let trial_blind = cuts.iter().any(|c| !c.counted && cuts_here(c));
        let size = |bags: &[Bag]| bags.iter().map(|b| b.rows.len()).sum::<usize>();
        let differs = ra.len() != rb.len()
            || ra.iter().zip(&rb).any(|(x, y)| x.label != y.label || x.keys() != y.keys());
        let mut verdict = None;
        // Whether the trial shows the two sides to return the same rows: as text, or under `=`
        // below. Not where it compares their number alone, or nothing.
        let mut same_rows = !differs && !trial_blind && !trial_nondet;
        if differs && !trial_blind && !(trial_nondet && size(&ra) == size(&rb)) {
            // Text differs. A bag whose sizes differ is a difference whatever the values; one of
            // equal size may still hold the same values under `=`.
            let mut real = false;
            let mut unknown = false;
            for (x, y) in ra.iter().zip(&rb) {
                if x.keys() == y.keys() {
                    continue;
                }
                if x.rows.len() != y.rows.len() || x.label != y.label {
                    real = true;
                    break;
                }
                let tx = x.types.clone().or_else(|| result_types(db, &sub_a));
                let ty = y.types.clone().or_else(|| result_types(db, &sub_b));
                match (tx, ty) {
                    (Some(tx), Some(ty)) => match same_under_eq(db, x, &tx, y, &ty) {
                        Ok(true) => {}
                        Ok(false) => {
                            real = true;
                            break;
                        }
                        Err(e) => {
                            unknown = true;
                            // Not from a row or an extended trial, which leaves the verdict of
                            // the trials before it as it found it.
                            if !uncounted {
                                last_err = Some(format!("uncomparable: {e}"));
                            }
                        }
                    },
                    _ => unknown = true,
                }
            }
            if ra.len() != rb.len() {
                real = true;
            }
            if real && gathered.is_some() {
                let w = describe_gather(&binds, &arrays, &kept, &session, None);
                verdict = Some(Verdict::NotEquivalentGather(w));
            } else if real {
                verdict = Some(Verdict::NotEquivalent(describe(&binds, &kept, clock)));
            } else if uncounted {
                // Counted for the trials before it only.
            } else if unknown {
                timing.uncomparable += 1;
            } else {
                timing.eq_agreed += 1;
            }
            same_rows = !real && !unknown && !trial_nondet;
        }
        // The same rows: are they the same list? Read once per pair, on the first trial that
        // tells the two lists apart; the trials go on, since one that tells the rows apart is the
        // stronger finding.
        if same_rows && out_of_order.is_none() && gathered.is_none() && is_query_a && is_query_b {
            // A query's rows are the first thing it shows, and the only one unless it writes.
            if let (Some(x), Some(y)) = (ra.first(), rb.first()) {
                let sides = [("A", "B", &sort[0], x, y, &sub_a, &sub_b), ("B", "A", &sort[1], y, x, &sub_b, &sub_a)];
                for (sorted, other, keys, own, theirs, own_sql, their_sql) in sides {
                    let Some(keys) = keys else { continue };
                    // An order that cannot be compared on this trial is one nothing is said of.
                    if order_differs(db, keys, (own, own_sql), (theirs, their_sql)) == Ok(true) {
                        out_of_order = Some(order_witness(sorted, other, keys, &describe(&binds, &kept, clock)));
                        break;
                    }
                }
            }
        }
        if let Err(e) = finish(db) {
            return Verdict::Error(e);
        }
        timing.trial_ms.push(t_trial.elapsed().as_secs_f64() * 1000.0);
        if let Some(v) = verdict {
            timing.typed_params = typed.len();
            return v;
        }
    }
    timing.typed_params = typed.len();
    // A row trial adds a counterexample or nothing, and so do an extended trial and a NULL trial:
    // what the earlier trials found stands.
    debug_assert!(
        before_rows.as_ref().is_none_or(|(err, ok)| *err == last_err && *ok == ok_trials),
        "a row, an extended, a NULL, a pattern or a constraint trial changed what the trials before it found"
    );

    if let Some(why) = &probe {
        return Verdict::NotComparable(format!("gather: {why}"));
    }
    if gathered.is_some() {
        // No trial ran because no value drawn was of its parameter's type: a type the generator
        // has no domain for, which says nothing about the pair. The last such trial's casts, one at
        // a time, say which.
        if ok_trials == 0 && cast_failures == timing.trials {
            for (n, t, cast) in &failed_casts {
                if db.guarded(|db| db.simple(&format!("SELECT {cast}"))).is_err() {
                    return Verdict::NotComparable(format!(
                        "gather: no value drawn is of type {t} (${n})"
                    ));
                }
            }
        }
        return match (ok_trials, last_err) {
            (0, Some(e)) => failed(e),
            (ok, e) => Verdict::NoCounterexampleGather(e.map(|e| (ok, e))),
        };
    }
    if let Some(detail) = misaligned {
        return match (ok_trials, last_err) {
            (0, Some(e)) => failed(e),
            _ => Verdict::ParamMisaligned(detail),
        };
    }
    // No trial told the rows apart, and one told the two lists apart.
    if let Some(witness) = out_of_order {
        return Verdict::NotEquivalentOrder(witness);
    }
    match (ok_trials, last_err) {
        (0, Some(e)) => failed(e),
        (_, Some(e)) => Verdict::NoCounterexamplePartial {
            ok: ok_trials,
            last_err: e,
        },
        (_, None) => Verdict::NoCounterexample,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fetched PostgreSQL is under `target/<profile>/`, and an executable looks for it from
    /// where cargo put it: a binary, a test harness under cargo's layout up to 1.99, and one under
    /// its layout from 1.100, which counted levels did not reach.
    #[test]
    fn the_fetched_postgres_is_found_from_every_place_cargo_puts_an_executable() {
        let rel = "postgresql/postgresql-17.11.0-x86_64-unknown-linux-gnu/bin";
        let want = Path::new("/w/target/debug").join(rel);
        for dir in ["/w/target/debug", "/w/target/debug/deps", "/w/target/debug/build/sqleq/0123456789abcdef/out"] {
            assert!(fetched_candidates(Path::new(dir), rel).any(|c| c == want), "{dir}");
        }
        // Not from any depth: a harness is four levels down at most.
        let deeper = Path::new("/w/target/debug/build/sqleq/0123456789abcdef/out/more");
        assert!(!fetched_candidates(deeper, rel).any(|c| c == want));
    }

    /// `tools/lean_replay.py --setup` prepares the database the Lean replay runs in as the template
    /// here is prepared: the same extensions, and the same `uuid-ossp` stand-ins where the
    /// extension does not load. It keeps its own copy of both, being a standalone script, and this
    /// holds the copies equal, so that a Lean proof is replayed in the environment its pair was
    /// tested in (an `ltree` column stayed inconclusive there while the list was five long).
    #[test]
    fn the_lean_replay_prepares_its_database_as_the_template_is_prepared() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tools/lean_replay.py");
        let Ok(py) = std::fs::read_to_string(path) else {
            // The package crates.io receives has no `tools/`.
            eprintln!("skipped, no {path}");
            return;
        };
        let after = |marker: &str| py.split(marker).nth(1).unwrap_or_else(|| panic!("no `{marker}` in {path}"));
        let list = after("EXTENSIONS = (").split(')').next().expect("a closing parenthesis");
        let theirs: Vec<&str> = list.split(',').map(|e| e.trim().trim_matches('"')).filter(|e| !e.is_empty()).collect();
        assert_eq!(theirs, EXTENSIONS, "the extensions --setup installs");
        let squeeze = |sql: &str| sql.split_whitespace().collect::<Vec<_>>().join(" ");
        for (name, ours) in [("UUID_OSSP_CORE", UUID_OSSP_CORE), ("UUID_OSSP_V5", UUID_OSSP_V5)] {
            let theirs = after(&format!("{name} = \"\"\"")).split("\"\"\"").next().expect("a closing quote");
            assert_eq!(squeeze(theirs), squeeze(ours), "{name}");
        }
    }

    /// The `uuid-ossp` stand-ins give what the extension gives: RFC 4122's name-based uuids exactly,
    /// and a fresh version-1 uuid per call from the time-based ones. Defined in a scratch schema, so
    /// this holds whether or not the build's own extension loads.
    #[test]
    fn the_uuid_ossp_stand_ins_compute_what_the_extension_does() {
        let server = match Server::start(1) {
            Ok(s) => s,
            Err(e) if std::env::var_os("SQLEQ_PG_REQUIRED").is_none() => {
                eprintln!("skipped, no PostgreSQL {MAJOR}: {e}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let mut c = server.worker(0).expect("connect");
        c.batch_execute("BEGIN; CREATE SCHEMA ossp_check; SET LOCAL search_path = ossp_check, public")
            .expect("schema");
        c.batch_execute(UUID_OSSP_CORE).expect("core stand-ins");
        let one = |c: &mut Client, q: &str| -> String { c.query_one(q, &[]).expect(q).get(0) };
        assert_eq!(
            one(&mut c, "SELECT ossp_check.uuid_generate_v3(ossp_check.uuid_ns_dns(), 'python.org')::text"),
            "6fa459ea-ee8a-3ca4-894e-db77e160355e"
        );
        assert_eq!(
            one(&mut c, "SELECT ossp_check.uuid_generate_v3(ossp_check.uuid_ns_url(), 'https://example.com/a')::text"),
            "a257f385-897f-3805-9a3a-db29b1f92977"
        );
        for f in ["uuid_generate_v1", "uuid_generate_v1mc"] {
            let (a, b): (String, String) = {
                let r = c
                    .query_one(&format!("SELECT ossp_check.{f}()::text, ossp_check.{f}()::text"), &[])
                    .expect(f);
                (r.get(0), r.get(1))
            };
            assert_ne!(a, b, "{f} gave one value twice");
            assert_eq!(&a[14..15], "1", "{f} is not version 1: {a}");
        }
        let has_digest: bool = c
            .query_one("SELECT to_regprocedure('public.digest(bytea,text)') IS NOT NULL", &[])
            .expect("digest")
            .get(0);
        if has_digest {
            c.batch_execute(UUID_OSSP_V5).expect("v5 stand-in");
            assert_eq!(
                one(&mut c, "SELECT ossp_check.uuid_generate_v5(ossp_check.uuid_ns_dns(), 'python.org')::text"),
                "886313e1-3b8a-5372-9b90-0c9aee199e5d"
            );
        }
        c.batch_execute("ROLLBACK").expect("rollback");
    }

    #[test]
    fn a_uuid_ossp_function_is_known_by_its_extension() {
        assert_eq!(extension_of("uuid_generate_v1mc"), Some("uuid-ossp"));
        assert_eq!(extension_of("public.uuid_generate_v1"), Some("uuid-ossp"));
        assert_eq!(extension_of("gen_id"), None);
    }

    /// A scan of a table that another inherits from reads the other's rows too, which its key does
    /// not bind: an order by that key is no total order there, and a NOT NULL the child dropped is
    /// none there either.
    #[test]
    fn a_scan_of_an_inherited_table_has_no_key() {
        let schema = parse_schema(r#"create table "p" ("id" INTEGER PRIMARY KEY, "v" INTEGER)"#);
        let child = parse_schema(r#"create table "c" ("id" INTEGER, "v" INTEGER, "x" INTEGER)"#);
        let view = scan_view(&schema["p"], &[&child["c"]]);
        assert!(view.keys.is_empty(), "{:?}", view.keys);
        assert!(!view.cols[0].notnull);
        assert_eq!(scan_view(&schema["p"], &[]).keys, schema["p"].keys);
        // Columns that differ only in case are one name to the analyses.
        let mut twins = schema["p"].clone();
        twins.cols.push(Column { notnull: true, ..twins.cols[0].clone() });
        let view = scan_view(&twins, &[]);
        assert!(view.keys.is_empty() && !view.cols[0].notnull && !view.cols[2].notnull);
        let sql = r#"SELECT "v" FROM "p" ORDER BY "id" LIMIT 1"#;
        let total = |s: &Schema| limits::cuts(sql, s)[0].total;
        assert!(total(&schema));
        let mut scan = schema.clone();
        scan.insert("p".to_string(), view);
        assert!(!total(&scan));
    }

    #[test]
    fn untyped_literals_quote_every_value() {
        assert_eq!(pg_lit(&Val::Int(1)), "'1'");
        assert_eq!(pg_lit(&Val::Str("o'k".into())), "'o''k'");
        assert_eq!(pg_lit(&Val::Null), "NULL");
        assert_eq!(
            pg_lit(&Val::List(vec![Val::Str("a\"b".into()), Val::Int(2)])),
            r#"'{"a\"b","2"}'"#
        );
    }

    #[test]
    fn only_errors_about_the_statements_tell_them_apart() {
        for c in ["42804", "42846", "22003", "22001", "22P02", "23505", "23502", "21000", "42P10"] {
            assert!(tells_apart(Some(c)), "{c}");
        }
        // Something missing from the DDL, the run itself, a function raising, or no SQLSTATE.
        for c in [
            "42P01", "42703", "42883", "42704", "42P18", "57014", "40001", "55P03", "XX000", "P0001",
            "0A000",
        ] {
            assert!(!tells_apart(Some(c)), "{c}");
        }
        assert!(!tells_apart(None));
    }

    #[test]
    fn a_refusal_is_an_error_about_the_statement_and_not_about_the_run() {
        for c in ["42601", "42703", "42P01", "42803", "42846", "42883", "22P02", "22007", "22012", "3F000", "0A000"] {
            assert!(about_the_statement(c, "", false), "{c}");
        }
        for c in ["22008", "42725", "57014", "53200", "54001", "55P03", "40001", "25P02", "XX000", "P0001", ""] {
            assert!(!about_the_statement(c, "", false), "{c}");
        }
        assert!(about_the_statement("42704", "type \"datetime\" does not exist", false));
        assert!(!about_the_statement("42704", "unrecognized configuration parameter \"app.tenant\"", false));
        assert!(!about_the_statement("0A000", "cross-database references are not implemented", false));
        // Beside a parameter, not one its undeclared type can cause.
        for c in ["42601", "42703", "42P01", "3F000"] {
            assert!(about_the_statement(c, "", true), "{c}");
        }
        for c in ["42725", "42883", "42804", "42P08", "42P18", "22P02", "57014"] {
            assert!(!about_the_statement(c, "", true), "{c}");
        }
    }

    #[test]
    fn a_parameter_type_with_a_default_length_is_cast_to_without_one() {
        assert_eq!(param_type("character"), "bpchar");
        assert_eq!(param_type("character[]"), "bpchar[]");
        assert_eq!(param_type("bit"), "varbit");
        assert_eq!(param_type("character varying"), "character varying");
        assert_eq!(param_type("integer[]"), "integer[]");
    }

    #[test]
    fn an_icu_collation_is_recognised() {
        for s in [
            "CREATE COLLATION ci (provider = icu, locale = 'und-u-ks-level2', deterministic = false)",
            "CREATE COLLATION c2 (PROVIDER = 'icu', LOCALE = 'de')",
            r#"SELECT a FROM t ORDER BY a COLLATE "und-x-icu""#,
            "SELECT icu_unicode_version()",
        ] {
            assert!(ICU.is_match(s), "{s}");
        }
        for s in [
            "CREATE COLLATION c3 (provider = libc, locale = 'C')",
            "SELECT unicode FROM t",
            r#"SELECT a FROM t ORDER BY a COLLATE "C""#,
        ] {
            assert!(!ICU.is_match(s), "{s}");
        }
    }

    #[test]
    fn a_default_calling_a_missing_function_is_dropped() {
        let ddl = "CREATE TABLE t (id uuid NOT NULL DEFAULT ext.gen_id(), n int DEFAULT 0);";
        assert_eq!(
            drop_defaults(ddl, "ext.gen_id").unwrap(),
            "CREATE TABLE t (id uuid NOT NULL, n int DEFAULT 0);"
        );
        assert!(drop_defaults(ddl, "other").is_none());
        let cast = "CREATE TABLE t (id text NOT NULL DEFAULT (gen_id())::text, b uuid DEFAULT gen_id()::uuid);";
        assert_eq!(
            drop_defaults(cast, "gen_id").unwrap(),
            "CREATE TABLE t (id text NOT NULL, b uuid);"
        );
    }

    #[test]
    fn a_table_named_by_one_schema_elsewhere_is_created_there() {
        let ddl = "CREATE TABLE t (id int);\nCREATE INDEX i ON app.t (id);";
        let placed = place_tables(ddl, ddl);
        assert!(placed.starts_with("CREATE TABLE \"app\".t (id int);"), "{placed}");
        // Two schemas, or none: left as written.
        let two = "CREATE TABLE t (id int); CREATE INDEX i ON a.t (id); CREATE INDEX j ON b.t (id);";
        assert_eq!(place_tables(two, two), two);
        let none = "CREATE TABLE t (id int); CREATE INDEX i ON public.t (id);";
        assert_eq!(place_tables(none, none), none);
    }

    /// A bare `t` beside a `CREATE TABLE s.t` of the DDL's own (issue #125).
    mod a_table_the_ddl_creates_in_a_schema {
        use super::super::place_tables;

        #[test]
        fn does_not_draw_the_bare_one_into_that_schema() {
            let ddl = r#"create table "t" ("a" INTEGER);
create table "s"."t" ("a" INTEGER);"#;
            assert_eq!(place_tables(ddl, ddl), ddl);
            // Nor does an index that names the same `s.t`.
            let indexed = format!("{ddl}\nCREATE INDEX i ON s.t (a);");
            assert_eq!(place_tables(&indexed, &indexed), indexed);
            // Either header form, with the words `CREATE_TABLE` allows.
            let unlogged =
                "CREATE TABLE IF NOT EXISTS t (a int); CREATE UNLOGGED TABLE IF NOT EXISTS s . t (a int);";
            assert_eq!(place_tables(unlogged, unlogged), unlogged);
        }

        #[test]
        fn is_matched_whatever_the_case() {
            for ddl in [
                r#"create table "t" ("a" INTEGER); create table "S"."t" ("a" INTEGER);"#,
                r#"create table "t" ("a" INTEGER); create table S.T ("a" INTEGER); CREATE INDEX i ON S.t (a);"#,
            ] {
                assert_eq!(place_tables(ddl, ddl), ddl);
            }
        }

        #[test]
        fn leaves_another_schema_that_names_the_table() {
            // `s.t` is the DDL's own; `app.t` is the one place the rest of the DDL names `t` by.
            let ddl = "CREATE TABLE t (id int);\nCREATE TABLE s.t (id int);\nCREATE INDEX i ON app.t (id);";
            let placed = place_tables(ddl, ddl);
            assert!(placed.starts_with("CREATE TABLE \"app\".t (id int);"), "{placed}");
            // A table of another name in that schema does not count.
            let other = "CREATE TABLE t (id int);\nCREATE TABLE s.u (id int);\nCREATE INDEX i ON s.t (id);";
            let placed = place_tables(other, other);
            assert!(placed.starts_with("CREATE TABLE \"s\".t (id int);"), "{placed}");
        }
    }

    #[test]
    fn a_row_trial_binds_the_parameters_compared_with_two_columns_or_more() {
        // #301's review. What each statement binds per table, as `(parameter, column)`: first in
        // every row trial, then in every other one as well.
        let schema = parse_schema(
            "CREATE TABLE t (id int PRIMARY KEY, tenant text, status text, created_at timestamp, tags text[]); \
             CREATE TABLE u (uid int, tenant text)",
        );
        let loaded = vec!["t".to_string(), "u".to_string()];
        type Bound = Vec<(u32, String)>;
        let bound = |sql: &str, pg: &[(u32, VType)], neutral: &[u32]| -> Vec<(String, Bound, Bound)> {
            let pgtypes: HashMap<u32, (VType, bool)> = pg.iter().map(|(n, vt)| (*n, (*vt, false))).collect();
            let neutral: HashMap<u32, Val> = neutral.iter().map(|n| (*n, Val::Int(1))).collect();
            row_bindings(links::row_links(sql, "", &schema), &schema, &loaded, &neutral, &pgtypes, &BTreeSet::new())
                .into_iter()
                .map(|(t, ps)| {
                    let named = |k: usize| -> Bound {
                        ps.iter().filter(|b| b.binds_in(k)).map(|b| (b.param, schema[&t].cols[b.col].name.clone())).collect()
                    };
                    // An even trial and an odd one stand for all of theirs.
                    assert_eq!((named(0), named(1)), (named(28), named(29)));
                    let (always, every_other) = (named(0), named(1));
                    let also = every_other.into_iter().filter(|b| !always.contains(b)).collect();
                    (t, always, also)
                })
                .collect()
        };
        let on = |t: &str, always: &[(u32, &str)], also: &[(u32, &str)]| {
            let named = |ps: &[(u32, &str)]| ps.iter().map(|(n, c)| (*n, c.to_string())).collect::<Bound>();
            (t.to_string(), named(always), named(also))
        };
        let text = VType::Varchar;

        // A range: the bound that holds of the row's own value in every row trial, and the strict
        // one in every other, so the range is not empty on all of them.
        assert_eq!(
            bound("SELECT id FROM t WHERE tenant = $1 AND created_at >= $2 AND created_at < $3", &[], &[]),
            vec![on("t", &[(1, "tenant"), (2, "created_at")], &[(3, "created_at")])]
        );
        // Both ends where both hold of it.
        assert_eq!(
            bound("SELECT id FROM t WHERE tenant = $1 AND created_at BETWEEN $2 AND $3", &[], &[]),
            vec![on("t", &[(1, "tenant"), (2, "created_at"), (3, "created_at")], &[])]
        );
        // A guard that excludes the row's own value is bound to it in every other trial: that
        // value is where `status IS DISTINCT FROM $2` tells two statements apart.
        assert_eq!(
            bound("SELECT id FROM t WHERE tenant = $1 AND status IS DISTINCT FROM $2", &[], &[]),
            vec![on("t", &[(1, "tenant")], &[(2, "status")])]
        );
        assert_eq!(
            bound("SELECT id FROM t WHERE tenant NOT IN ($1) AND status <> $2", &[], &[]),
            vec![on("t", &[], &[(1, "tenant"), (2, "status")])]
        );
        // A parameter one column meets both ways is bound as the one that selects.
        assert_eq!(
            bound("SELECT id FROM t WHERE tenant = $1 AND (status = $2 OR status <> $2)", &[], &[]),
            vec![on("t", &[(1, "tenant"), (2, "status")], &[])]
        );
        // One column alone is no table to run row trials for, however many parameters meet it.
        assert_eq!(bound("SELECT id FROM t WHERE created_at >= $1 AND created_at < $2", &[], &[]), vec![]);
        assert_eq!(bound("SELECT id FROM t WHERE tenant = $1 OR tenant = $2 OR tenant <> $3", &[], &[]), vec![]);
        // Each table by its own columns.
        assert_eq!(
            bound("SELECT 1 FROM t JOIN u ON u.tenant = t.tenant WHERE t.tenant = $1 AND t.status = $2 AND u.uid = $3", &[], &[]),
            vec![on("t", &[(1, "tenant"), (2, "status")], &[])]
        );
        // Through a cast of the column, where Postgres gave the parameter a type that reads the
        // value: a `date` reads a timestamp, an integer does not, and untyped it is not bound.
        let cast = "SELECT id FROM t WHERE tenant = $1 AND created_at::date = $2";
        assert_eq!(bound(cast, &[(1, text), (2, VType::Date)], &[]), vec![on("t", &[(1, "tenant"), (2, "created_at")], &[])]);
        assert_eq!(bound(cast, &[(1, text), (2, VType::Integer)], &[]), vec![]);
        assert_eq!(bound(cast, &[], &[]), vec![]);
        // A parameter that counts rows is none of a column's values.
        assert_eq!(bound("SELECT id FROM t WHERE tenant = $1 AND id = $2", &[], &[2]), vec![]);
    }

    #[test]
    fn the_row_trials_change_the_block_of_no_earlier_trial() {
        // The classification as it was before there were row trials, written out.
        let before = |i: usize, total: usize, literal: usize, special: usize| {
            let wide = i >= total + literal + special;
            let special = !wide && i >= total + literal;
            let literal = !special && !wide && i >= total;
            match (literal, special, wide) {
                (true, _, _) => Block::Literal,
                (_, true, _) => Block::Special,
                (_, _, true) => Block::Wide,
                _ => Block::Ordinary,
            }
        };
        for (total, literal, special, wide) in
            [(150, 30, 30, 30), (150, 0, 30, 0), (150, 30, 0, 30), (150, 0, 0, 30), (150, 0, 0, 0), (5, 1, 1, 1)]
        {
            let earlier = total + literal + special + wide;
            for i in 0..earlier {
                assert_eq!(trial_block(i, total, literal, special, wide, 40, 0, 0, 0), before(i, total, literal, special), "{i}");
            }
            for i in earlier..earlier + 40 {
                assert_eq!(trial_block(i, total, literal, special, wide, 40, 0, 0, 0), Block::Row, "{i}");
            }
        }
    }

    #[test]
    fn the_extended_trials_change_the_block_of_no_earlier_trial() {
        // The classification as it was before there were extended trials, written out: whatever
        // was past the wide trials was a row trial.
        let before = |i: usize, total: usize, literal: usize, special: usize, wide: usize| {
            if i < total {
                Block::Ordinary
            } else if i < total + literal {
                Block::Literal
            } else if i < total + literal + special {
                Block::Special
            } else if i < total + literal + special + wide {
                Block::Wide
            } else {
                Block::Row
            }
        };
        for (total, literal, special, wide, row) in [
            (150, 30, 30, 30, 30),
            (150, 0, 30, 0, 30),
            (150, 30, 0, 30, 0),
            (150, 0, 0, 0, 30),
            (150, 0, 0, 0, 0),
            (5, 1, 1, 1, 1),
        ] {
            let earlier = total + literal + special + wide + row;
            for i in 0..earlier {
                assert_eq!(trial_block(i, total, literal, special, wide, row, 40, 0, 0), before(i, total, literal, special, wide), "{i}");
            }
            // What is past them is an extended trial, with row trials before it or without.
            for i in earlier..earlier + 40 {
                assert_eq!(trial_block(i, total, literal, special, wide, row, 40, 0, 0), Block::Extended, "{i}");
            }
        }
    }

    #[test]
    fn the_null_trials_change_the_block_of_no_earlier_trial() {
        // The classification as it was before there were NULL trials, written out: whatever was
        // past the row trials was an extended trial.
        let before = |i: usize, total: usize, literal: usize, special: usize, wide: usize, row: usize| {
            if i < total {
                Block::Ordinary
            } else if i < total + literal {
                Block::Literal
            } else if i < total + literal + special {
                Block::Special
            } else if i < total + literal + special + wide {
                Block::Wide
            } else if i < total + literal + special + wide + row {
                Block::Row
            } else {
                Block::Extended
            }
        };
        for (total, literal, special, wide, row, extended) in [
            (150, 30, 30, 30, 30, 30),
            (150, 0, 30, 0, 30, 0),
            (150, 30, 0, 30, 0, 30),
            (150, 0, 0, 0, 0, 30),
            (150, 0, 0, 0, 0, 0),
            (5, 1, 1, 1, 1, 1),
        ] {
            let earlier = total + literal + special + wide + row + extended;
            for i in 0..earlier {
                assert_eq!(
                    trial_block(i, total, literal, special, wide, row, extended, 40, 0),
                    before(i, total, literal, special, wide, row),
                    "{i}"
                );
            }
            // Whatever is past them is a NULL trial, with extended trials before it or without.
            for i in earlier..earlier + 40 {
                assert_eq!(trial_block(i, total, literal, special, wide, row, extended, 40, 0), Block::Null, "{i}");
            }
        }
    }

    #[test]
    fn the_pattern_trials_change_the_block_of_no_earlier_trial() {
        // The classification as it was before there were pattern trials, written out: whatever
        // was past the extended trials was a NULL trial.
        let before = |i: usize, total: usize, literal: usize, special: usize, wide: usize, row: usize, extended: usize| {
            if i < total {
                Block::Ordinary
            } else if i < total + literal {
                Block::Literal
            } else if i < total + literal + special {
                Block::Special
            } else if i < total + literal + special + wide {
                Block::Wide
            } else if i < total + literal + special + wide + row {
                Block::Row
            } else if i < total + literal + special + wide + row + extended {
                Block::Extended
            } else {
                Block::Null
            }
        };
        for (total, literal, special, wide, row, extended, null) in [
            (150, 30, 30, 30, 30, 30, 30),
            (150, 0, 30, 0, 30, 0, 30),
            (150, 30, 0, 30, 0, 30, 0),
            (150, 0, 0, 0, 0, 0, 30),
            (150, 0, 0, 0, 0, 0, 0),
            (5, 1, 1, 1, 1, 1, 1),
        ] {
            let earlier = total + literal + special + wide + row + extended + null;
            for i in 0..earlier {
                assert_eq!(
                    trial_block(i, total, literal, special, wide, row, extended, null, 40),
                    before(i, total, literal, special, wide, row, extended),
                    "{i}"
                );
            }
            // Whatever is past them is a pattern trial, with NULL trials before it or without.
            for i in earlier..earlier + 40 {
                assert_eq!(
                    trial_block(i, total, literal, special, wide, row, extended, null, 40),
                    Block::Pattern,
                    "{i}"
                );
            }
        }
    }

    #[test]
    fn the_constraint_trials_change_the_block_of_no_earlier_trial() {
        // The classification as it was before there were constraint trials, written out:
        // whatever was past the NULL trials was a pattern trial.
        #[allow(clippy::too_many_arguments)]
        fn before(
            i: usize,
            total: usize,
            literal: usize,
            special: usize,
            wide: usize,
            row: usize,
            extended: usize,
            null: usize,
        ) -> Block {
            if i < total {
                Block::Ordinary
            } else if i < total + literal {
                Block::Literal
            } else if i < total + literal + special {
                Block::Special
            } else if i < total + literal + special + wide {
                Block::Wide
            } else if i < total + literal + special + wide + row {
                Block::Row
            } else if i < total + literal + special + wide + row + extended {
                Block::Extended
            } else if i < total + literal + special + wide + row + extended + null {
                Block::Null
            } else {
                Block::Pattern
            }
        }
        for (total, literal, special, wide, row, extended, null, pattern) in [
            (150, 30, 30, 30, 30, 30, 30, 30),
            (150, 0, 30, 0, 30, 0, 30, 0),
            (150, 30, 0, 30, 0, 30, 0, 30),
            (150, 0, 0, 0, 0, 0, 0, 30),
            (150, 0, 0, 0, 0, 0, 0, 0),
            (5, 1, 1, 1, 1, 1, 1, 1),
        ] {
            let earlier = total + literal + special + wide + row + extended + null + pattern;
            for i in 0..earlier {
                assert_eq!(
                    trial_block(i, total, literal, special, wide, row, extended, null, pattern),
                    before(i, total, literal, special, wide, row, extended, null),
                    "{i}"
                );
            }
            // Whatever is past them is a constraint trial, with pattern trials before it or without.
            for i in earlier..earlier + 40 {
                assert_eq!(
                    trial_block(i, total, literal, special, wide, row, extended, null, pattern),
                    Block::Constraint,
                    "{i}"
                );
            }
        }
    }

    #[test]
    fn a_row_gives_a_date_parameter_a_timestamp_and_nothing_else_new() {
        use VType::*;
        assert!(row_fits(Date, Timestamp) && row_fits(Date, TimestampTz));
        assert!(!compatible(Date, Timestamp), "which the other trials must go on refusing");
        // Everything else is what `compatible` says.
        for (p, l) in [(Integer, Varchar), (Varchar, Integer), (Timestamp, Date), (Integer, Date), (Boolean, Integer)] {
            assert_eq!(row_fits(p, l), compatible(p, l), "{p:?} {l:?}");
        }
    }
}
