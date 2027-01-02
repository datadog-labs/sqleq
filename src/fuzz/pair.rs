// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The per-pair test loop: generate valid instances, run both sides, look for a counterexample.

use rand::rngs::StdRng;
use rand::RngExt;

use sqlparser::ast::{SetExpr, Statement};
use sqlparser::dialect::PostgreSqlDialect;

// DuckDB's test loop, `test_pair`, below: the rest of this module is shared with the Postgres engine.
#[cfg(feature = "duckdb")]
use {
    crate::fuzz::duck::{accepted_rows, open_db, run_side},
    crate::fuzz::forms::{table_forms, Forms, RowData},
    crate::fuzz::gen::{
        array_element_type, cast_target, like_pattern, lit, randval, randval_cast, randval_col,
        randval_need, CastTarget, Val,
    },
    crate::fuzz::limits::{self, Count},
    crate::fuzz::patterns as pat,
    crate::fuzz::rewrite,
    crate::fuzz::schema::{parse_schema, Schema, VType},
    crate::fuzz::typing,
    rand::seq::IndexedRandom,
    rand::SeedableRng,
    std::collections::{BTreeMap, BTreeSet, HashMap},
};

/// Test configuration.
///
/// `trials` instances give every table `nrows` generated rows (fewer once the constraints drop the
/// rows that violate them), so joins, `GROUP BY` and `DISTINCT` collide. Another `trials / 4`,
/// interleaved with them and drawn from a stream of their own, give each table a size from `0` to
/// `nrows` with most of the weight on 0 and 1: an empty or one-row table is where an aggregate over no
/// rows, `EXISTS`, a scalar subquery or an outer join tells two queries apart, and a full-size
/// instance never has one. The full-size trials draw exactly what they drew before the small ones
/// existed, so adding them can only add refutations.
///
/// `further` is `None` for the trials above, the ones a verdict rests on, and `Some` for a further
/// round ([`Further`]), a run that counts toward nothing and is kept only where it finds a
/// counterexample.
#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub trials: usize,
    pub nrows: usize,
    pub seed: u64,
    pub further: Option<Further>,
}

/// What a further round runs under: the trials past a pair's fixed schedule, which `sqleq-fuzz
/// --budget` and `--further` ask for once that schedule has found nothing.
///
/// A round is a run of an engine's own schedule at another size and seed ([`Config::round`]), with
/// three things of its own:
///
/// * no trial is begun after `until`, and a statement is given at most half of what is left to
///   it, so that the round is over by then;
/// * a statement is given `statement` and no longer, where a trial of the fixed schedule gives it
///   ten seconds: a table eight or sixteen times the usual size is where a join of four of them
///   stops being a matter of milliseconds, and one statement that ran into its limit ends the
///   round;
/// * a row that repeats an earlier row on a key takes a value of its own there
///   ([`crate::fuzz::schema::Table::widen`]), so that a table with a one-column key holds as many
///   rows as the round draws and not the three its small domain has.
#[derive(Clone, Copy, Debug)]
pub struct Further {
    /// When the round is over, whatever it has run; `None` for a round that runs all its trials.
    pub until: Option<std::time::Instant>,
    /// How long one statement may run.
    pub statement: std::time::Duration,
}

/// How long one statement of a further round may run ([`Further::statement`]).
pub const FURTHER_STATEMENT: std::time::Duration = std::time::Duration::from_secs(1);

/// The rounds past the fixed schedule, as `(rows, trials)`: round `r`, counting from 1, is
/// `ROUNDS[(r - 1) % ROUNDS.len()]` with a seed of its own ([`Config::round`]). Every size is
/// past the fixed schedule's five rows, up to sixteen times it, since a `HAVING count(*) >= 5` or
/// a `LIMIT 10` is told apart only on a table that large. Measured on pairs known to differ, a
/// round at the fixed schedule's own size found the least, where the fixed schedule had already
/// looked, and the sizes past it about as much as one another. A round of larger tables has
/// fewer trials, so that each takes about as long.
pub const ROUNDS: [(usize, usize); 4] = [(12, 40), (40, 16), (24, 24), (80, 8)];

/// Sets the seeds of the further rounds apart from the fixed schedule's and from one another's.
const FURTHER_STREAM: u64 = 0x9e37_79b9_7f4a_7c15;

/// Seeds the small-instance trials' stream, apart from the full-size trials' own.
pub(crate) const SMALL_STREAM: u64 = 0x5eed_0fe3_177a_b100;

/// Seeds the stream of the trials that give a `LIKE` parameter a pattern, apart from every other.
pub(crate) const PATTERN_STREAM: u64 = 0x11ce_9a77_5eed_0101;

/// The size of one table in a small-instance trial: 0 or 1 rows three times in ten each, otherwise
/// anything from 2 to `nrows`.
pub(crate) fn small_size(rng: &mut StdRng, nrows: usize) -> usize {
    match rng.random_range(0..10) {
        0..=2 => 0,
        3..=5 => nrows.min(1),
        _ => rng.random_range(nrows.min(2)..=nrows),
    }
}

impl Config {
    /// How many trials a pair gets in all: the full-size ones and the small ones.
    pub fn total_trials(&self) -> usize {
        self.trials + self.trials / 4
    }

    /// Further round `r` of a pair run at `self`, counting from 1: its size and its number of
    /// trials from [`ROUNDS`], scaled by what `--rows` and `--trials` are to their defaults, and a
    /// seed no other round and no fixed schedule of a nearby seed has. Fixed by `self` and `r`
    /// alone, so that round `r` draws today what it drew when it found a counterexample.
    pub fn round(&self, r: usize, until: Option<std::time::Instant>) -> Config {
        let (rows, trials) = ROUNDS[(r.max(1) - 1) % ROUNDS.len()];
        let default = Config::default();
        Config {
            trials: (trials * self.trials).div_ceil(default.trials).max(4),
            nrows: (rows * self.nrows).div_ceil(default.nrows),
            seed: self.seed ^ FURTHER_STREAM.wrapping_mul(r as u64),
            further: Some(Further { until, statement: FURTHER_STATEMENT }),
        }
    }

    /// Whether the run is over before its next trial: a further round past its time.
    pub(crate) fn over(&self) -> bool {
        self.further.and_then(|f| f.until).is_some_and(|t| std::time::Instant::now() >= t)
    }

    /// How long a statement begun now may run, where that is not the engine's usual limit: in a
    /// further round, [`Further::statement`], and no more than half of what is left of the round,
    /// so that a trial's two statements are through by its end.
    pub(crate) fn statement_limit(&self) -> Option<std::time::Duration> {
        let f = self.further?;
        let left = f.until.map(|t| t.saturating_duration_since(std::time::Instant::now()) / 2);
        Some(left.map_or(f.statement, |left| left.min(f.statement)).max(std::time::Duration::from_millis(10)))
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            trials: 120,
            nrows: 5,
            seed: 0,
            further: None,
        }
    }
}

/// The outcome of testing one pair.
#[derive(Clone, Debug)]
pub enum Verdict {
    /// A truly nondeterministic function is present, or a choice among tied rows that nothing about
    /// the result survives ([`crate::fuzz::limits::Choice::Unbounded`]) — untestable.
    NondetSkip,
    /// The two sides cannot be compared soundly, so no verdict is given either way (carries why).
    /// Either they have no shared observable -- a side is an `EXPLAIN`, which has query plans rather
    /// than query results (see [`crate::fuzz::patterns::has_explain`]), or one side is a query and the
    /// other a mutation -- or the generated instances cannot stand for the DDL: a constraint that
    /// could not be read, a table spelled two ways in a mutation pair (see `test_pair`). The
    /// Postgres engine adds its own reasons ([`crate::fuzz::pg`]).
    NotComparable(String),
    /// No parseable table schema.
    NoSchema,
    /// No known table is referenced by the queries.
    NoTables,
    /// The two queries number their parameters differently, so binding one value per `$N` across the
    /// pair tests a statement the caller never made — no verdict either way (carries the evidence).
    /// See [`crate::fuzz::patterns::misalignment`] for why this is a withdrawal and not a counterexample.
    ParamMisaligned(String),
    /// A counterexample instance was found (carries a human-readable description).
    NotEquivalent(String),
    /// An instance on which the two queries returned the same rows, and one of them in an order
    /// the other's final `ORDER BY` never gives (carries which, and the instance): the two bags
    /// are one and the two lists are not (`order_broken`). Found only where the caller says
    /// which columns each query sorts by ([`crate::Orderings`]), and reported only where no
    /// instance told the rows apart.
    NotEquivalentOrder(String),
    /// No counterexample found within the trial budget.
    NoCounterexample,
    /// No counterexample found, but only some trials ran: `ok` of them really compared both sides.
    /// Labelled `NO-COUNTEREXAMPLE` (that *is* the finding); the count is reported alongside so thin
    /// coverage stays visible instead of masquerading as a full run.
    NoCounterexamplePartial { ok: usize, last_err: String },
    /// A counterexample under the gather rule, the binding the Lean axis proves under: the `unnest`
    /// side's arrays built from the `VALUES` side's values ([`crate::fuzz::gather`]). Not a claim about
    /// the pair under index binding. Only the Postgres engine finds one.
    NotEquivalentGather(String),
    /// No counterexample under the gather rule, within the budget; `Some` with how many trials
    /// compared both sides and the last error, when not all of them did.
    NoCounterexampleGather(Option<(usize, String)>),
    /// *No* trial ever ran both sides — genuinely untestable (carries the last error message).
    Error(String),
}

impl Verdict {
    /// The corpus-compatible label (matches the Python tester's verdict strings).
    pub fn label(&self) -> String {
        match self {
            Verdict::NondetSkip => "NONDET-SKIP".to_string(),
            Verdict::NotComparable(d) => format!("NOT-COMPARABLE:{d}"),
            Verdict::NoSchema => "NO-SCHEMA".to_string(),
            Verdict::NoTables => "NO-TABLES".to_string(),
            // Label plus evidence, like `ERROR:` — a consumer that buckets on the part before the
            // first `:` sees `PARAM-MISALIGNED` and one that reads the whole string sees why.
            Verdict::ParamMisaligned(d) => format!("PARAM-MISALIGNED:{d}"),
            Verdict::NotEquivalent(_) => "NOT-EQUIVALENT".to_string(),
            Verdict::NotEquivalentOrder(_) => "NOT-EQUIVALENT-ORDER".to_string(),
            Verdict::NoCounterexample | Verdict::NoCounterexamplePartial { .. } => {
                "NO-COUNTEREXAMPLE".to_string()
            }
            Verdict::NotEquivalentGather(_) => "NOT-EQUIVALENT-GATHER".to_string(),
            Verdict::NoCounterexampleGather(_) => "NO-COUNTEREXAMPLE-GATHER".to_string(),
            Verdict::Error(e) => format!("ERROR:{e}"),
        }
    }

    /// Whether the verdict is that no counterexample was found under index binding: the one
    /// verdict the order of the two lists bears on ([`Verdict::label_ordered`]).
    pub fn found_none(&self) -> bool {
        matches!(self, Verdict::NoCounterexample | Verdict::NoCounterexamplePartial { .. })
    }

    /// [`Verdict::label`], for a pair whose two final orderings the frontend finds `order`
    /// ([`crate::pair_order`]).
    ///
    /// The two outputs are compared as sorted multisets, so a trial on which they agree says the
    /// two queries returned the same rows and nothing of the order they came in. Where a query ends
    /// in an `ORDER BY` and the frontend does not show the two lists ordered alike, no
    /// counterexample is `NO-COUNTEREXAMPLE-UNORDERED`: the word every other part of sqleq puts on
    /// such a pair (#474). A counterexample is one whatever the frontend finds, in the rows or in
    /// their order ([`Verdict::NotEquivalentOrder`]), and the gather verdicts are about `INSERT`s,
    /// which return no list.
    pub fn label_ordered(&self, order: Option<crate::Order>) -> String {
        match order {
            Some(crate::Order::Unordered(_)) if self.found_none() => "NO-COUNTEREXAMPLE-UNORDERED".to_string(),
            _ => self.label(),
        }
    }

    /// For a partially-run pair, how many trials compared both sides and what the last error was.
    pub fn partial(&self) -> Option<(usize, &str)> {
        match self {
            Verdict::NoCounterexamplePartial { ok, last_err } => Some((*ok, last_err.as_str())),
            Verdict::NoCounterexampleGather(Some((ok, last_err))) => Some((*ok, last_err.as_str())),
            _ => None,
        }
    }
}

/// The first place at which `other`, the list one query returned, does not hold what `own`, the
/// other query's list, holds in the columns `own`'s query sorts by (`keys`): `None` where there
/// is none, and where the two lists are not of one size and of the width the columns were read
/// against, which is no result to say this of. `differ` says whether two cells of a column hold
/// two values.
///
/// The two lists are taken to hold the same rows, which the caller has checked. `own` is sorted by
/// those columns, and so is every list its query can return: the database may put two rows in
/// either order only where they tie on every key, and then they hold the same values in these
/// columns. So each of those lists holds the same key values at each place, and a list that holds
/// another at some place is one the query never returns. Rows that tie change nothing here, since
/// only the keys are read.
pub(crate) fn order_broken<C>(
    own: &[Vec<C>],
    other: &[Vec<C>],
    keys: &crate::SortKeys,
    differ: impl Fn(usize, &C, &C) -> bool,
) -> Option<usize> {
    let read = |rows: &[Vec<C>]| rows.iter().all(|r| r.len() == keys.width);
    if own.len() != other.len() || !read(own) || !read(other) || keys.columns.iter().any(|&k| k >= keys.width) {
        return None;
    }
    own.iter().zip(other).position(|(x, y)| keys.columns.iter().any(|&k| differ(k, &x[k], &y[k])))
}

/// What a [`Verdict::NotEquivalentOrder`] carries: which query's order the other's list broke
/// (`sorted` is `A` or `B`, `other` the other), by which columns, counted from 1, and the
/// instance.
pub(crate) fn order_witness(sorted: &str, other: &str, keys: &crate::SortKeys, instance: &str) -> String {
    let columns: Vec<String> = keys.columns.iter().map(|k| (k + 1).to_string()).collect();
    let noun = if columns.len() == 1 { "column" } else { "columns" };
    format!(
        "order: the same rows, and {other}'s are not in the order of {sorted}'s ORDER BY ({noun} {} of the result)  |  \
         {instance}",
        columns.join(", ")
    )
}

/// Whether a side is a *query* — something with rows to read — as opposed to a statement whose
/// effect is on the tables.
///
/// The distinction decides how DuckDB's `run_side` observes the side: a query is observed by the rows it
/// returns, a statement by the contents of every table afterwards. Getting it wrong on one side of
/// a pair compares the two sides on *different observables*, and then `NO-COUNTEREXAMPLE` is not
/// reachable at all — every such pair reports as refuted, whatever it is.
///
/// Which is why the leading keyword cannot decide it. sqlparser parses `WITH t AS (..) DELETE ..`
/// as a [`Statement::Query`] whose body is a [`SetExpr::Delete`] — the CTEs attach to a query
/// wrapper, but the statement is still a `DELETE` and still has no rows to read. A leading `WITH`
/// therefore has to be parsed before it can be believed; the other prefixes are unambiguous, so
/// they keep the cheap path and an unparseable `WITH` falls back to the old reading.
pub(crate) fn is_query(stmt: &str) -> bool {
    let t = stmt.trim_start();
    if t.starts_with('(') {
        return true; // `(SELECT ...) UNION ...`
    }
    let verb = t.split_whitespace().next().unwrap_or("").to_uppercase();
    if verb == "SELECT" {
        return true;
    }
    if verb != "WITH" {
        return false;
    }
    match crate::parse::sql(&PostgreSqlDialect {}, stmt).as_deref() {
        Ok([Statement::Query(q)]) => !matches!(
            &*q.body,
            SetExpr::Delete(_) | SetExpr::Insert(_) | SetExpr::Update(_)
        ),
        _ => true,
    }
}

/// The first line of a DuckDB error, bounded so a verdict stays one grep-able line.
///
/// The width is not arbitrary. What identifies the *cause* of a binder error is the argument-type
/// list — `'~~(VARCHAR, INTEGER_LITERAL)'` says a parameter was typed wrong, `'~~(VARCHAR, VARCHAR)'`
/// would say something else entirely — and in DuckDB's phrasing that list starts past column 90. Cut
/// there and every such row reads as the same undifferentiated failure.
#[cfg(feature = "duckdb")]
fn err_msg(e: &duckdb::Error) -> String {
    e.to_string()
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(240)
        .collect()
}

/// Render a found counterexample (bound params + the instance rows) for reporting.
#[cfg(feature = "duckdb")]
fn describe(binds: &HashMap<u32, Val>, rowdata: &RowData) -> String {
    let mut ps: Vec<(u32, &Val)> = binds.iter().map(|(k, v)| (*k, v)).collect();
    ps.sort_by_key(|(k, _)| *k);
    let params = ps
        .iter()
        .map(|(k, v)| format!("${k}={}", lit(v)))
        .collect::<Vec<_>>()
        .join(", ");
    let tables = rowdata
        .iter()
        .map(|(t, rows)| {
            let rs = rows
                .iter()
                .map(|r| format!("({})", r.iter().map(lit).collect::<Vec<_>>().join(",")))
                .collect::<Vec<_>>()
                .join("; ");
            format!("{t}=[{rs}]")
        })
        .collect::<Vec<_>>()
        .join("  ");
    if params.is_empty() {
        tables
    } else {
        format!("params: {params}  |  {tables}")
    }
}

/// Test one query pair against its DDL. Any difference on a valid, deterministic instance is a sound
/// counterexample → NOT-EQUIVALENT.
///
/// Except on a pair whose two queries number their parameters differently, where substituting one value
/// per `$N` compares two queries the caller never paired: **a misaligned pair's *claim* is withdrawn,
/// and its untestability is reported as it is.** Both halves matter. `NOT-EQUIVALENT` and
/// `NO-COUNTEREXAMPLE` are the only things this function says about the *pair*, and index binding is
/// what taints them, so they become `PARAM-MISALIGNED`. Everything else it emits — `NONDET-SKIP`,
/// `NO-SCHEMA`, `NO-TABLES`, `NOT-COMPARABLE`, `ERROR` — is a statement about sqleq-fuzz's own reach, is true whatever the
/// numbering is, and is what a reader triaging that reach needs to see; so those win, which also keeps
/// the `PARAM-MISALIGNED` bucket meaning *"the numbering is the only thing in the way"*.
///
/// The frontend's rule at the same fork is two-directional — a misalignment outranks any refusal it
/// could have manufactured and yields to any it could not, decided by a counterfactual re-run
/// (`params::root_cause_lowered`). It has to be: there the competing refusals are the frontend's own
/// unlowerable constructs, so which one is reported is a real question. Here they are not comparable,
/// so the fork does not need deciding and no counterfactual is built. The price is that an `ERROR` the
/// identification did itself provoke — a value drawn from an `integer` column landing in a `uuid`
/// comparison — still reports as that type error. Surveying real pairs that land here, about half carry
/// an error no binding could have produced (a name or a type DuckDB does not have); the rest are
/// parameter-typing errors that the identification *can* provoke but that this crate's own
/// `VType::Integer` fallback produces on well-aligned pairs too, so which of the two it was is not
/// separated here. It stays
/// recoverable either way: whether a pair is misaligned is a text-level property of the row, independent
/// of any verdict.
#[cfg(feature = "duckdb")]
pub fn test_pair(a: &str, b: &str, ddl: &str, cfg: Config) -> Verdict {
    // First, because it is a fact about what kind of statement each side *is* rather than about
    // anything inside it: an explained statement has no rows to compare, so nothing downstream —
    // nondeterminism, schema, parameters — is a question worth asking about the pair.
    if pat::has_explain(a, b) {
        return Verdict::NotComparable("explain".to_string());
    }
    if pat::has_hard_nondet(a, b) || pat::calls_nondet_function_of(a, b, ddl) {
        return Verdict::NondetSkip;
    }
    let schema = parse_schema(ddl);
    if schema.is_empty() {
        return Verdict::NoSchema;
    }
    // What DuckDB needs to run the statement at all, and nothing that changes what it means: a
    // `s.t.*` wildcard its parser rejects becomes `t.*`, a `public.` qualifier it has no schema for is
    // dropped, and the clock is frozen. One closure, applied to both sides, so the two sides cannot
    // drift apart in how they are prepared. Neither rewrite adds or removes a `$N`, so the
    // misalignment check below sees the numbering the caller wrote.
    let prep = |sql: &str| -> Result<String, String> {
        let unqualified = rewrite::unqualify_stars(sql);
        let stripped = rewrite::strip_public(&unqualified);
        Ok(pat::freeze_time(&stripped))
    };
    let (a, b) = match (prep(a), prep(b)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(why), _) | (_, Err(why)) => return Verdict::NotComparable(why),
    };
    let forms = table_forms(&a, &b, &schema);
    if forms.is_empty() {
        return Verdict::NoTables;
    }
    let finals: Vec<String> = forms.keys().cloned().collect();
    // Placeholders are read off the tokens, once: substitution splices values in at these offsets on
    // every trial. A placeholder Postgres would reject (`$0`, a number past `u32`) is an error in the
    // statement, not something to bind.
    let (ph_a, ph_b) = match (pat::placeholders(&a), pat::placeholders(&b)) {
        (Ok(pa), Ok(pb)) => (pa, pb),
        (Err(e), _) | (_, Err(e)) => return Verdict::Error(e),
    };

    // Held, not returned: the pair still runs, because whether it runs *at all* is the one question a
    // misaligned pair has left and only the trials can answer it.
    let misaligned = pat::misalignment(&a, &b);

    // Column name -> membership, and column name -> (table, index, element type, is array) for
    // drawing param values. `vt` is the *element* domain when the column is an array, so every
    // consumer below has to say which of the two it means.
    let mut coltype: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut colloc: HashMap<String, (String, usize, VType, bool)> = HashMap::new();
    for t in &finals {
        for (j, c) in schema[t].cols.iter().enumerate() {
            coltype.insert(c.name.clone());
            colloc
                .entry(c.name.clone())
                .or_insert((t.clone(), j, c.vt, c.array));
        }
    }

    // Types the syntax fixes, for the slots no column evidence reaches. Read from both queries into
    // one map, like every other param analysis here, so the pair still binds one value per `$N`.
    //
    // Array columns are deliberately withheld. `param_needs` types a `$N` from the column across a
    // comparison, and an array column would type it as the scalar element domain -- re-introducing,
    // one layer up, the very confusion between `text` and `text[]` this change removes. Declining is
    // the correct answer: `array_params` and `param_casts` are what reach those slots.
    let coltypes: HashMap<String, VType> = colloc
        .iter()
        .filter(|(_, (_, _, _, array))| !array)
        .map(|(name, (_, _, vt, _))| (name.clone(), *vt))
        .collect();
    let pneed = typing::param_needs(&a, &b, &coltypes);
    let plike = typing::like_params(&a, &b);

    let pcol = pat::param_cols(&a, &b, &coltype);
    let pcast = pat::param_casts(&a, &b);
    // The array columns are what let `array_params` tell `tags && $1` (an array param) from
    // `valid_period && $2::daterange` (a range, and a scalar slot) -- the operator spellings overlap.
    let arraycols: std::collections::HashSet<String> = colloc
        .iter()
        .filter(|(_, (_, _, _, arr))| *arr)
        .map(|(n, _)| n.clone())
        .collect();
    let parray = pat::array_params(&a, &b, &arraycols);
    let pnums: BTreeSet<u32> = ph_a.iter().chain(&ph_b).map(|p| p.n).collect();

    // Row cuts (`LIMIT`/`OFFSET`/`FETCH`), read off the parse. A count that is a bare `$N` and
    // nothing else -- not also compared with a column, as keyset pagination's `WHERE id > $2 ...
    // OFFSET $2` is, and not both a limit and an offset -- is bound so that it cuts nothing: a
    // `LIMIT` large and an `OFFSET` to 0. Any other cut keeps an arbitrary choice among tied rows
    // unless its `ORDER BY` is a total order, and then only cardinality is compared.
    let cuts: Vec<limits::Cut> = limits::cuts(&a, &schema)
        .into_iter()
        .chain(limits::cuts(&b, &schema))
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
    // The other arbitrary choices among tied rows: a `DISTINCT ON` or an order-sensitive window
    // function whose order leaves ties the result can see. One that leaves only the cardinality
    // determined is compared like a cut; one that leaves nothing is not compared at all -- and
    // neither is a cut under a level that can tell its tied rows apart, which leaves the
    // cardinality open too ([`limits::Cut::counted`]).
    let choice = limits::choices(&a, &schema).max(limits::choices(&b, &schema));
    if choice == limits::Choice::Unbounded || cuts.iter().any(|c| !c.counted && open(c)) {
        return Verdict::NondetSkip;
    }
    // Nondeterministic row selection/content: a cut over rows the order leaves tied, a `DISTINCT
    // ON` that keeps an arbitrary row per key, or a string-flattening aggregate.
    let nondet =
        cut_nondet || choice == limits::Choice::Cardinality || pat::has_nondet_agg(&a, &b);

    let is_query_a = is_query(&a);
    let is_query_b = is_query(&b);
    // A query on one side and a mutation on the other have no shared observable to compare. The
    // choice below is a disjunction, so a mixed pair is compared by *table state* -- an observable
    // only one of the two sides has. That makes the verdict uninformative whichever way it lands:
    // the query side never writes, so the states differ exactly when the mutation side is
    // non-vacuous (a refutation that only restates that a SELECT is not an UPDATE), and they agree
    // exactly when it is vacuous (a `no-counterexample` that tested nothing, the same empty
    // reassurance the `is_query` observable bug used to hand out). Neither belongs in the numbers,
    // so refuse the pair and say why.
    if is_query_a != is_query_b {
        return Verdict::NotComparable(format!(
            "mixed-kind: {} vs {}",
            if is_query_a { "query" } else { "mutation" },
            if is_query_b { "query" } else { "mutation" },
        ));
    }
    // `RETURNING` adds a second observable, so a pair carrying it on one side only is the
    // mixed-kind problem one level down: side A's meaning is (bag, table) and side B's is (table),
    // and comparing them compares an observable only one side has. The two are also genuinely
    // different statements -- Postgres hands the caller rows in one case and nothing in the other --
    // so neither verdict would be about the rewrite. Real DML rewrites do come in this shape;
    // refuse them and say so rather than compare the halves that happen to line up.
    let ret_a = pat::has_returning(&a);
    let ret_b = pat::has_returning(&b);
    if ret_a != ret_b {
        return Verdict::NotComparable(format!(
            "one-sided RETURNING: {} vs {}",
            if ret_a { "returning" } else { "none" },
            if ret_b { "returning" } else { "none" },
        ));
    }
    // Nor is a list that reads a system column its own statement sets: the two runs differ in
    // those whatever the pair is. See [`pat::returns_row_version`].
    if let Some(why) = pat::returns_row_version(&a).or_else(|| pat::returns_row_version(&b)) {
        return Verdict::NotComparable(why);
    }
    if let Some(why) = unfaithful(&finals, &forms, &schema, is_query_a && is_query_b) {
        return Verdict::NotComparable(why);
    }

    // If *either* side can leave objects behind, both sides get the thorough catalog sweep: the two
    // sides and every trial share one database, so B must be cleaned up after A just as much.
    let mutates =
        !is_query_a || !is_query_b || pat::may_create_objects(&a) || pat::may_create_objects(&b);

    // One database for the whole pair: building one per side per trial cost more than the queries.
    let con = match open_db() {
        Ok(c) => c,
        Err(e) => return Verdict::Error(err_msg(&e)),
    };

    let mut full_rng = StdRng::seed_from_u64(cfg.seed);
    let mut small_rng = StdRng::seed_from_u64(cfg.seed ^ SMALL_STREAM);
    let mut pattern_rng = StdRng::seed_from_u64(cfg.seed ^ PATTERN_STREAM);
    let small_trials = cfg.trials / 4;
    let mut last_err: Option<String> = None;
    // Trials in which *both* sides ran. A pair where some trials error and the rest agree was really
    // tested; reporting it as ERROR (which the sticky `last_err` alone would do) hides that.
    let mut ok_trials = 0usize;

    // The pattern of a `LIKE` matched against a column (#520). `c LIKE $1` links `$1` to `c` as
    // `c = $1` does, so every draw for it is of a value the column holds or of one of its type, and
    // none has a wildcard in it: `LIKE` is `=` on every trial, and `c LIKE $1` is never told from
    // `c = $1`. So a last `trials / 4` trials, after every other and from a stream of their own,
    // draw as a full-size trial does, and such a parameter about half the time as a pattern with a
    // wildcard (`like_pattern`). Every earlier trial draws exactly what it drew.
    //
    // Read off the pair and not off `pneed`, which holds one need a slot and so loses the pattern
    // to a `c = $N` read before it. A cast to text is no cast of a pattern. These trials count
    // toward nothing: one that raises is not reported and one that agrees is not one of the trials
    // that ran, so a pair can only gain a counterexample. Not for a pair whose parameters do not
    // line up, which has no verdict to gain.
    let pattern_params: std::collections::HashSet<u32> = if misaligned.is_none() {
        pnums
            .iter()
            .copied()
            .filter(|n| {
                let cast = pcast
                    .get(n)
                    .map(|t| if parray.contains(n) { array_element_type(t) } else { t.clone() })
                    .and_then(|t| cast_target(&t));
                plike.contains(n)
                    && !neutral.contains_key(n)
                    && cast.is_none_or(|ct| ct == CastTarget::V(VType::Varchar))
                    && matches!(pcol.get(n).and_then(|c| colloc.get(c)), Some((_, _, VType::Varchar, _)))
            })
            .collect()
    } else {
        std::collections::HashSet::new()
    };
    let pattern_trials = if pattern_params.is_empty() { 0 } else { cfg.trials / 4 };

    for i in 0..cfg.total_trials() + pattern_trials {
        let pattern = i >= cfg.total_trials();
        // Not begun where no trial before them ran both sides: the verdict is then the error those
        // raised, which is no verdict to turn into a counterexample.
        if pattern && ok_trials == 0 {
            break;
        }
        // Every fifth trial is a small one, until there have been `small_trials` of them; see `Config`.
        let small = !pattern && i % 5 == 4 && i / 5 < small_trials;
        let rng: &mut StdRng = if pattern {
            &mut pattern_rng
        } else if small {
            &mut small_rng
        } else {
            &mut full_rng
        };
        let mut rowdata: RowData = RowData::new();
        for t in &finals {
            let table = &schema[t];
            let size = if small {
                small_size(rng, cfg.nrows)
            } else {
                cfg.nrows
            };
            let mut rows: Vec<Vec<Val>> = Vec::with_capacity(size);
            for _ in 0..size {
                let row: Vec<Val> = table.cols.iter().map(|c| randval_col(c, rng)).collect();
                // DuckDB enforces every other constraint on insert; `NULLS NOT DISTINCT` it does not.
                if table.admits(&rows, &row) {
                    rows.push(row);
                }
            }
            rowdata.insert(t.clone(), rows);
        }

        let mut binds: HashMap<u32, Val> = HashMap::new();
        // Row-count params this trial binds so that they do cut; see below.
        let mut cutting: std::collections::HashSet<u32> = std::collections::HashSet::new();
        for &n in &pnums {
            let loc = pcol.get(&n).and_then(|c| colloc.get(c));
            // The values the linked column actually holds, as *scalars*. An array column holds lists,
            // and one level of flattening is what makes both of its shapes work off one draw: a
            // scalar param (`ARRAY[$1]::text[] <@ tags`) needs a single element, and an array param
            // (`tags && $1`) needs elements to build a list from. Either way what has to come out of
            // `pick` is an element, so `present` is the element pool and `is_array` decides the
            // wrapping, exactly as it already does for a scalar column.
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
            // An explicit `::type` cast pins the type this position requires, so a value drawn from a
            // differently-typed column would not survive it. Otherwise nothing changes.
            //
            // A *text* cast is the exception: every value in the generation domain renders as valid
            // text, so it constrains nothing and must not displace direct column evidence — under
            // `WHERE int_col = $1::text` the value still has to be an integer.
            //
            // For an array param the cast names the *array* type (`uuid[]`); the elements are what
            // have to satisfy it.
            let is_array = parray.contains(&n);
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
                .filter(|ct| loc.is_none() || *ct != CastTarget::V(VType::Varchar));
            let col_survives_cast = match (cast, loc) {
                // `vt` is the element domain when the column is an array, and `cast` was reduced to
                // its element type just above when the param is one, so both sides of this
                // comparison are element types in every combination.
                (Some(CastTarget::V(v)), Some((_, _, vt, _))) => v == *vt,
                // interval/json/time demand a specific string shape that no column's generation
                // domain produces — 'c' is a VARCHAR but not an interval.
                (Some(_), _) => false,
                (None, _) => true,
            };
            // One scalar draw: a value the column actually holds when the cast permits it, else one
            // the cast will accept. Array elements reuse this so they stay equally well typed.
            let pick = |rng: &mut StdRng| -> Val {
                // A jointly-constrained slot is the one case where the need outranks the evidence
                // below rather than backing it up. Both sources here agree on a canonical integer --
                // `pcast` from the `$N::int4`, and `loc` from the `c = $N` the rewrite left on that
                // same side -- and agreeing is exactly the problem: the text comparison on the
                // *other* side then reduces to the identical test. This arm stays as narrow as that
                // argument: no other `Need` preempts anything, so every other slot keeps the
                // strictly-additive last-resort position it has today.
                if pneed.get(&n) == Some(&typing::Need::NumericString) {
                    return randval_need(typing::Need::NumericString, rng);
                }
                // On a pattern trial, about half the time, a pattern with a wildcard for the
                // parameter that is one: a value of the column never has one.
                if pattern && pattern_params.contains(&n) && rng.random_bool(0.5) {
                    return like_pattern(&present, rng);
                }
                if col_survives_cast && !present.is_empty() && rng.random_bool(0.75) {
                    present.choose(rng).unwrap().clone() // bias to a value that exists in the column
                } else if let Some(ct) = cast {
                    randval_cast(ct, rng)
                } else if let Some((_, _, vt, _)) = loc {
                    randval(*vt, false, rng)
                } else if let Some(need) = pneed.get(&n) {
                    // Strictly additive: this arm is only ever reached where the value would have been
                    // an integer drawn from nothing.
                    randval_need(*need, rng)
                } else {
                    randval(VType::Integer, false, rng)
                }
            };
            let v = if let Some(v) = neutral.get(&n) {
                // A pure row-count param is bound so that it cuts nothing, which lets the whole bag
                // be compared -- and hides the one difference a cut makes, when the other side has
                // no cut at all. So half the small trials bind it so that it does cut, and compare
                // only cardinality there, unless the cut's order is total.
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
                // 1-3 elements: enough to match real rows often, few enough that the predicate stays
                // selective and can still discriminate the two sides.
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

        let sub_a = pat::substitute_at(&a, &ph_a, &binds);
        let sub_b = pat::substitute_at(&b, &ph_b, &binds);

        let (ra, sa) = match run_side(
            &con, &sub_a, is_query_a, ret_a, mutates, &forms, &schema, &rowdata,
        ) {
            Ok(v) => v,
            Err(e) => {
                if !pattern {
                    last_err = Some(err_msg(&e));
                }
                continue;
            }
        };
        let (rb, sb) = match run_side(
            &con, &sub_b, is_query_b, ret_b, mutates, &forms, &schema, &rowdata,
        ) {
            Ok(v) => v,
            Err(e) => {
                if !pattern {
                    last_err = Some(err_msg(&e));
                }
                continue;
            }
        };

        if !pattern {
            ok_trials += 1;
        }

        // No claim is available for a misaligned pair whichever way this trial comes out, so one trial
        // that ran both sides has settled everything still open — and comparing the remaining trials
        // under a binding we are about to disown would only cost time.
        if misaligned.is_some() {
            break;
        }

        let cuts_here =
            |c: &limits::Cut| !c.total && c.params.iter().any(|(n, _)| cutting.contains(n));
        let trial_nondet = nondet || cuts.iter().any(cuts_here);
        // A count bound to cut, in a cut whose tied rows a level above can tell apart: nothing to
        // compare on this trial.
        let trial_blind = cuts.iter().any(|c| !c.counted && cuts_here(c));
        if ra != rb {
            if trial_blind || (trial_nondet && sa == sb) {
                continue; // blind, or equal cardinality + nondeterministic clause -> not sound
            }
            // Report the rows the database accepted, not the rows we generated: a row violating
            // UNIQUE or NOT NULL never entered the table the trial ran against. Falling back to the
            // generated set on a replay error keeps a witness we can still read.
            let shown = accepted_rows(&con, &forms, &schema, &rowdata).unwrap_or(rowdata);
            return Verdict::NotEquivalent(describe(&binds, &shown));
        }
    }

    if let Some(detail) = misaligned {
        return match (ok_trials, last_err) {
            // Nothing ever ran: untestable for a reason the numbering did not create, and that reason
            // is the one a reader can act on.
            (0, Some(e)) => Verdict::Error(e),
            _ => Verdict::ParamMisaligned(detail),
        };
    }

    match (ok_trials, last_err) {
        (0, Some(e)) => Verdict::Error(e), // nothing ever ran -> genuinely untestable
        (_, Some(e)) => Verdict::NoCounterexamplePartial {
            ok: ok_trials,
            last_err: e,
        },
        (_, None) => Verdict::NoCounterexample,
    }
}

/// Why the instances generated for this pair cannot stand for the DDL, if they cannot: then no
/// verdict is given, in either direction.
///
/// * A table whose constraints could not all be read ([`crate::fuzz::schema::Table::unreadable`]): the rows
///   generated for it may be rows the schema forbids.
/// * A table that takes part in inheritance ([`crate::fuzz::schema::Table::inheritance`]). DuckDB has
///   none: a scan of a parent would miss its children's rows, and an `ALTER TABLE` of a parent,
///   which Postgres applies to its children too, would leave a child as first declared.
/// * A table spelled two ways in a mutation pair, `s.t` beside `t`. Each spelling is a table of its
///   own here, loaded from the same rows, and a mutation through one leaves the other as it was;
///   both are one table only if they resolve to it, which the DDL does not say. (`public.t` and `t`
///   are one table, and `rewrite::strip_public` has already made them one spelling.)
#[cfg(feature = "duckdb")]
fn unfaithful(finals: &[String], forms: &Forms, schema: &Schema, queries: bool) -> Option<String> {
    for t in finals {
        if let Some(why) = &schema[t].unreadable {
            return Some(format!("table {t}: {why}"));
        }
        if let Some(how) = &schema[t].inheritance {
            return Some(format!("table {t} {how}, and DuckDB has no table inheritance"));
        }
    }
    if !queries {
        for (t, spellings) in forms {
            if spellings.len() > 1 {
                let names: Vec<String> = spellings.iter().map(|p| p.join(".")).collect();
                return Some(format!(
                    "table {t} is spelled {} in a mutation pair",
                    names.join(" and ")
                ));
            }
        }
    }
    None
}

#[cfg(test)]
mod rounds {
    use std::time::{Duration, Instant};

    use super::{Config, FURTHER_STATEMENT, ROUNDS};

    /// The fixed schedule is under no limit of a round's: nothing about it changed.
    #[test]
    fn the_fixed_schedule_runs_under_no_rounds_limits() {
        let cfg = Config::default();
        assert!(cfg.further.is_none());
        assert!(!cfg.over());
        assert_eq!(cfg.statement_limit(), None);
    }

    /// Round `r` is fixed by the pair's own settings and `r`: the size and the trials of its
    /// turn, and a seed no other round has, nor the fixed schedule.
    #[test]
    fn a_round_is_fixed_by_its_number() {
        let cfg = Config::default();
        let mut seeds = vec![cfg.seed];
        for r in 1..=3 * ROUNDS.len() {
            let round = cfg.round(r, None);
            let (rows, trials) = ROUNDS[(r - 1) % ROUNDS.len()];
            assert_eq!((round.nrows, round.trials), (rows, trials), "round {r}");
            assert!(!seeds.contains(&round.seed), "round {r} repeats a seed");
            seeds.push(round.seed);
            // The same again, whenever it is asked for and whatever time it is given.
            let again = cfg.round(r, Some(Instant::now()));
            assert_eq!((again.nrows, again.trials, again.seed), (round.nrows, round.trials, round.seed));
            assert_eq!(round.further.map(|f| (f.until, f.statement)), Some((None, FURTHER_STATEMENT)));
        }
        // Another seed of the pair's gives other rounds.
        let other = Config { seed: 7, ..cfg };
        assert_ne!(other.round(1, None).seed, cfg.round(1, None).seed);
        assert!(!seeds.contains(&other.round(1, None).seed));
    }

    /// `--rows` and `--trials` scale a round as they scale the fixed schedule.
    #[test]
    fn a_round_scales_with_the_pairs_rows_and_trials() {
        let double = Config { trials: 240, nrows: 10, ..Config::default() };
        for r in 1..=ROUNDS.len() {
            let (rows, trials) = ROUNDS[r - 1];
            let round = double.round(r, None);
            assert_eq!((round.nrows, round.trials), (2 * rows, 2 * trials), "round {r}");
        }
        // And never down to no trial at all.
        let few = Config { trials: 1, nrows: 1, ..Config::default() };
        assert!((1..=ROUNDS.len()).all(|r| few.round(r, None).trials >= 4 && few.round(r, None).nrows >= 1));
    }

    /// A round past its time is over, and one with time left gives a statement no more than
    /// half of it, and no more than a round's own limit.
    #[test]
    fn a_round_is_over_at_its_time() {
        let cfg = Config::default();
        assert!(cfg.round(1, Some(Instant::now())).over());
        let ahead = cfg.round(1, Some(Instant::now() + Duration::from_secs(3600)));
        assert!(!ahead.over());
        assert_eq!(ahead.statement_limit(), Some(FURTHER_STATEMENT));
        let near = cfg.round(1, Some(Instant::now() + Duration::from_millis(400)));
        let limit = near.statement_limit().expect("a round has a limit");
        assert!(limit <= Duration::from_millis(200) && limit >= Duration::from_millis(10), "{limit:?}");
        assert_eq!(cfg.round(1, None).statement_limit(), Some(FURTHER_STATEMENT));
    }
}

#[cfg(all(test, feature = "duckdb"))]
mod tests {
    use super::{test_pair, Config, Verdict};

    const CFG: Config = Config {
        trials: 4,
        nrows: 5,
        seed: 0,
        further: None,
    };

    /// A query on one side and a mutation on the other are compared by table state, an observable
    /// the query side does not have -- so the comparison would answer a question about neither
    /// statement. It has to be refused before the observable is chosen.
    #[test]
    fn a_query_paired_with_a_mutation_is_not_comparable() {
        let v = test_pair(
            "SELECT * FROM t WHERE a = 1",
            "DELETE FROM t WHERE a = 1",
            "CREATE TABLE t (a int)",
            CFG,
        );
        match &v {
            Verdict::NotComparable(d) => assert_eq!(d, "mixed-kind: query vs mutation"),
            other => panic!("{other:?}"),
        }
        // Both orders, because the guard is a disagreement and not a property of the second side.
        let v = test_pair(
            "DELETE FROM t WHERE a = 1",
            "SELECT * FROM t WHERE a = 1",
            "CREATE TABLE t (a int)",
            CFG,
        );
        match &v {
            Verdict::NotComparable(d) => assert_eq!(d, "mixed-kind: mutation vs query"),
            other => panic!("{other:?}"),
        }
    }

    /// The guard must not reach an ordinary pair: two mutations share the table-state observable
    /// and two queries share the result-set one.
    #[test]
    fn same_kind_pairs_are_still_compared() {
        for (a, b) in [
            ("DELETE FROM t WHERE a = 1", "DELETE FROM t WHERE 1 = a"),
            ("SELECT * FROM t WHERE a = 1", "SELECT * FROM t WHERE 1 = a"),
        ] {
            let v = test_pair(a, b, "CREATE TABLE t (a int)", CFG);
            assert!(matches!(v, Verdict::NoCounterexample), "{a} / {b}: {v:?}");
        }
    }

    /// The observable the tester used to be blind to. Both sides leave the table byte-identical --
    /// `SET a = a` writes each row's own value back -- so a table-state comparison reports
    /// `no-counterexample` on a pair that is plainly not equivalent: one hands the caller every row
    /// and the other hands back nothing. Observing the returned bag is what turns it into the
    /// refutation it always was.
    #[test]
    fn a_pair_differing_only_in_the_returned_bag_is_refuted() {
        let v = test_pair(
            "UPDATE t SET a = a WHERE true RETURNING a",
            "UPDATE t SET a = a WHERE false RETURNING a",
            "CREATE TABLE t (a int)",
            CFG,
        );
        assert!(matches!(v, Verdict::NotEquivalent(_)), "{v:?}");
    }

    /// ...and the bag must not manufacture a difference where there is none. Both sides delete the
    /// same rows and return the same projection of them; `RETURNING` fixes no row order, so the bag
    /// is compared sorted.
    #[test]
    fn an_identical_returning_pair_is_still_no_counterexample() {
        for (a, b) in [
            (
                "DELETE FROM t WHERE a = 1 RETURNING a",
                "DELETE FROM t WHERE 1 = a RETURNING a",
            ),
            (
                "INSERT INTO t VALUES (1), (2) RETURNING a",
                "INSERT INTO t VALUES (2), (1) RETURNING a",
            ),
            (
                "UPDATE t SET a = a + 1 WHERE a > 0 RETURNING *",
                "UPDATE t SET a = 1 + a WHERE 0 < a RETURNING *",
            ),
        ] {
            let v = test_pair(a, b, "CREATE TABLE t (a int)", CFG);
            assert!(matches!(v, Verdict::NoCounterexample), "{a} / {b}: {v:?}");
        }
    }

    /// One side returning a bag and the other returning none is the mixed-kind problem one level
    /// down: an observable only one side has.
    #[test]
    fn a_one_sided_returning_pair_is_not_comparable() {
        let v = test_pair(
            "DELETE FROM t WHERE a = 1 RETURNING a",
            "DELETE FROM t WHERE 1 = a",
            "CREATE TABLE t (a int)",
            CFG,
        );
        match &v {
            Verdict::NotComparable(d) => assert_eq!(d, "one-sided RETURNING: returning vs none"),
            other => panic!("{other:?}"),
        }
        // Both orders: the guard is a disagreement, not a property of the second side.
        let v = test_pair(
            "DELETE FROM t WHERE a = 1",
            "DELETE FROM t WHERE 1 = a RETURNING a",
            "CREATE TABLE t (a int)",
            CFG,
        );
        match &v {
            Verdict::NotComparable(d) => assert_eq!(d, "one-sided RETURNING: none vs returning"),
            other => panic!("{other:?}"),
        }
    }

    /// Nor is a pair whose `RETURNING` reads a system column its own statement sets, whatever the
    /// two sides are: here, one statement against itself.
    #[test]
    fn a_returning_list_that_reads_a_stamped_column_is_not_comparable() {
        for (sql, want) in [
            ("INSERT INTO t VALUES (1) RETURNING a, ctid", "INSERT ... RETURNING that reads ctid"),
            ("UPDATE t SET a = 1 RETURNING a, xmin", "UPDATE ... RETURNING that reads xmin"),
            ("DELETE FROM t RETURNING a, xmax", "DELETE ... RETURNING that reads xmax"),
        ] {
            match test_pair(sql, sql, "CREATE TABLE t (a int)", CFG) {
                Verdict::NotComparable(d) => assert!(d.starts_with(want), "{sql}: {d}"),
                other => panic!("{sql}: {other:?}"),
            }
        }
    }

    /// The word `returning` is not always the clause: it can be a quoted column name or sit inside a
    /// string literal. Deciding from the text rather than the AST would refuse both of these pairs
    /// as one-sided, and would make the tester fetch rows from a statement that returns none.
    /// (Unquoted it is not available as a column name -- DuckDB's parser rejects
    /// `WHERE returning = 1` outright -- so the quoted spelling is the only shape that reaches us.)
    #[test]
    fn the_word_returning_in_a_name_or_a_literal_is_not_the_clause() {
        let v = test_pair(
            "DELETE FROM t WHERE \"returning\" = 1",
            "DELETE FROM t WHERE 1 = \"returning\"",
            "CREATE TABLE t (\"returning\" int, note text)",
            CFG,
        );
        assert!(matches!(v, Verdict::NoCounterexample), "{v:?}");
        let v = test_pair(
            "DELETE FROM t WHERE note = \'returning\'",
            "DELETE FROM t WHERE \'returning\' = note",
            "CREATE TABLE t (\"returning\" int, note text)",
            CFG,
        );
        assert!(matches!(v, Verdict::NoCounterexample), "{v:?}");
    }
}
