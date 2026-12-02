// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! A bounded search for a database on which the two sides of a pair differ: the idea of SQLution
//! (Ding et al., "Bound to be Complete: Efficient Verification for SQL Equivalence via
//! U-Expressions"), over this crate's own terms. A prototype: nothing in the proof ladder calls it,
//! and what it finds is a candidate until something executes it.
//!
//! Fix a bound `b`. Each table gets `b` symbolic rows, each either active or not, and is the
//! function `T : Val^w -> Int` that is positive exactly on its active rows, which are pairwise
//! different. So the bound is on a table's *distinct* rows; how often each occurs stays symbolic
//! (up to [`Config::max_multiplicity`]). Every `Σ_x e` of the two translated terms is then finite:
//! `x` need only range over a set of tuples that covers every `x` with `e(x) ≠ 0`, its *domain*,
//! read off `e`:
//!
//! * a table atom `T(x)` gives the table's rows;
//! * `[x.i = v]`, with `v` free of `x` and of the variables not yet chosen, gives column `i`;
//! * a product takes what its factors give, column by column (rows first);
//! * a sum of terms needs a domain from each summand and takes their union;
//! * a squash passes its body's through, and an inner `Σ_y` gives the union over `y`'s own domain;
//! * a negation gives none.
//!
//! Columns the domain leaves open are closed with the body's direct `[x.i = v]` factors whose `v`
//! reads only columns already known (an aggregate's value, which depends on the group's key). Two
//! domain tuples may coincide in a model, so each instance is counted only where it differs from
//! the earlier ones. What is left is quantifier-free: integer arithmetic over the multiplicities,
//! and uninterpreted functions over one sort of values. The query is `∃ out. A(out) ≠ B(out)`.
//!
//! Values are abstract, as in [`crate::solver::smt`], with what a model needs added: INTEGER and
//! BOOLEAN cells are integers through the rank `ord:Integer` and its inverse, so sums, counts and
//! integer arithmetic are exact, and no instance holds an integer past 64 bits (a bound's second
//! search holds every integer a cell or a comparison reads to them);
//! text and the temporal types are ordered by their ranks; NULL is one constant. A value of any
//! other type (REAL, a binary string, an interval) is told apart from other values and nothing
//! more, and an order or a number read off it marks the instance. A sum or product in a value position is SQL's choice among values (`null·Null +
//! ¬null·v`, a `CASE`) or integer arithmetic, which the terms write alike, and is read as the
//! evaluator reads it: units drop out, one operand left is the result, several are added or
//! multiplied. A function the IR names (a cast, an operator on non-integers, a division) stays
//! uninterpreted: the model then says what the function returned, not that it does, and the
//! instance is marked [`Instance::inexact`]. A function of constants alone (a parameter carrier) is
//! a free symbol whose value the instance reports.
//!
//! An instance with no such mark can be replayed by [`Instance::replay`], which evaluates both
//! translated terms on it with [`crate::solver::eval`]. Foreign keys are not in the IR, so an
//! instance may break one.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use z3::ast::{Ast, Bool, Dynamic, Int};
use z3::{FuncDecl, Model, SatResult, Sort, Symbol};

use crate::solver::eval::{Db, Env};
use crate::solver::ir::{Input, Schema, Type};
use crate::solver::normalize::is_zero_one;
use crate::solver::smt::{value_class, ValueClass};
use crate::solver::translate::{translate_input, Query, NUMERIC_EQ_KEY, OUT_VAR_ID};
use crate::solver::uterm::{Order, PredKind, UConst, UTerm, UVar};
use crate::solver::{opaque, setsolver};

/// The mark of a pair whose slices or opaque aggregates were replaced by shared tables before
/// translation ([`opaque::abstract_opaque`]): a model then fixes those tables' contents freely.
pub const ABSTRACTED: &str = "a slice or opaque aggregate replaced by a table";
const UNINTERPRETED: &str = "an uninterpreted function of a row";
const CLOSED_FUNCTION: &str = "an uninterpreted function of constants";
const SAME_NUMBER: &str = "numbers that are equal and differ in type or scale";
const OPAQUE_ORDER: &str = "an order nothing is assumed of";
const NOT_A_NUMBER: &str = "a value of no integer type read as a number";
const TEXT_ORDER: &str = "a text order the generated strings do not follow";

/// How often one row may occur in the search each bound starts with.
const FEW_COPIES: i64 = 3;

/// Most tuples a single domain may hold before the search gives up.
const MAX_DOMAIN: usize = 4_096;

#[derive(Debug, Clone)]
pub struct Config {
    /// Distinct rows per table, at most. Bounds `1..=bound` are tried in turn.
    pub bound: usize,
    /// How often one row may occur, at most. Each bound is searched with a few copies first, for
    /// an instance that is small, and then with this many (`HAVING COUNT(*) > 10` needs eleven).
    pub max_multiplicity: i64,
    /// Z3's time limit for each bound, in milliseconds.
    pub timeout_ms: u32,
    /// Instances of sum bodies one bound may expand to before the search gives up.
    pub max_instances: usize,
    /// Whether a parameter may be NULL, as the terms let it be. A caller whose instances go to
    /// something that binds no parameter to NULL searches without.
    pub null_parameters: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { bound: 2, max_multiplicity: 64, timeout_ms: 10_000, max_instances: 50_000, null_parameters: true }
    }
}

/// A database on which the two terms give `out` different multiplicities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    /// Per table the pair reads, its distinct rows and how often each occurs. A table with no row
    /// is listed empty. A string `?n` is a placeholder: a value of a type with no interpretation
    /// here (REAL, a binary string, an interval), which stands for any value of that type that is
    /// none of the instance's other values. Here and in `out` and `symbols`, one placeholder is one
    /// value.
    pub tables: BTreeMap<String, Vec<(Vec<UConst>, i64)>>,
    /// The output row the two sides disagree on.
    pub out: Vec<UConst>,
    /// Its multiplicity on each side, as the model has it.
    pub counts: [i64; 2],
    /// The value of each function of constants alone (a parameter carrier, a cast of a literal).
    pub symbols: Vec<(UTerm, UConst)>,
    /// Why this is a candidate and not a counterexample of the terms; empty when it is one.
    pub inexact: BTreeSet<String>,
    /// The integers the model gave the columns the terms compute (an aggregate's value, a pinned
    /// column): with the rows' own values, everything a bound variable holds on this database, which
    /// is the universe [`Instance::replay`] gives the evaluator.
    pub computed: Vec<UConst>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Model(Box<Instance>),
    /// No database within the bounds tells the two terms apart.
    NoModel,
    /// The search did not finish: the reason.
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub outcome: Outcome,
    /// The bound the outcome was reached at: the model's, the last one searched, or the first one
    /// that did not finish.
    pub bound: usize,
}

/// Searches bounds `1..=cfg.bound` for an instance. The pair is translated as it stands, and with
/// [`opaque::abstract_opaque`] only when that fails (the instance then carries [`ABSTRACTED`]).
pub fn refute(input: &Input, cfg: &Config) -> Report {
    match translate_input(input) {
        Ok(queries) => refute_queries(&queries, &input.schemas, cfg),
        Err(first) => {
            let abstracted = opaque::abstract_opaque(input, opaque::MAX_DEPTH);
            let Some((queries, schemas)) = abstracted.and_then(|i| translate_input(&i).ok().map(|q| (q, i.schemas)))
            else {
                return Report { outcome: Outcome::Unknown(format!("not translated: {first}")), bound: 0 };
            };
            let mut report = refute_queries(&queries, &schemas, cfg);
            if let Outcome::Model(m) = &mut report.outcome {
                m.inexact.insert(ABSTRACTED.to_string());
            }
            report
        }
    }
}

/// [`refute`] over two translated sides.
pub fn refute_queries(queries: &[Query; 2], schemas: &[Schema], cfg: &Config) -> Report {
    let mut unknown: Option<(String, usize)> = None;
    let last = cfg.bound.max(1);
    // Each bound is searched twice. First with few copies of a row and the integers left to the
    // solver, which then keeps them small: the instance is one to read, and a replay materializes
    // every copy. Then with every copy the configuration allows and the integers held to 64 bits,
    // where a count past ten or a comparison with the largest integer has its instance.
    let narrow = Reach { copies: FEW_COPIES.min(cfg.max_multiplicity), sixty_four_bits: false };
    let wide = Reach { copies: cfg.max_multiplicity, sixty_four_bits: true };
    for bound in 1..=last {
        for reach in [narrow, wide] {
            match search(queries, schemas, bound, reach, cfg) {
                Ok(Step::Model(m)) => return Report { outcome: Outcome::Model(m), bound },
                Ok(Step::NoModel | Step::Unread(_)) if !reach.sixty_four_bits => continue,
                Ok(Step::NoModel) => {}
                Ok(Step::Unread(why)) => {
                    unknown.get_or_insert((format!("model not read: {why}"), bound));
                }
                Ok(Step::Unknown(why)) => {
                    unknown.get_or_insert((why, bound));
                }
                // Nothing a larger bound changes: the terms have a shape the expansion does not
                // cover.
                Err(why) => return Report { outcome: Outcome::Unknown(why), bound },
            }
            break;
        }
    }
    match unknown {
        Some((why, bound)) => Report { outcome: Outcome::Unknown(why), bound },
        None => Report { outcome: Outcome::NoModel, bound: last },
    }
}

/// What one search of a bound allows.
#[derive(Clone, Copy)]
struct Reach {
    /// How often one row may occur.
    copies: i64,
    /// Whether every integer a cell or a comparison reads is held to 64 bits.
    sixty_four_bits: bool,
}

/// What one search came to.
enum Step {
    Model(Box<Instance>),
    NoModel,
    /// A model that holds what an instance cannot (an integer past 64 bits): the reason.
    Unread(String),
    Unknown(String),
}

/// One search of one bound: `Err` when the terms cannot be expanded at all.
fn search(queries: &[Query; 2], schemas: &[Schema], bound: usize, reach: Reach, cfg: &Config) -> Result<Step, String> {
    let [a, b] = queries;
    if a.arity != b.arity {
        return Err(format!("the two sides return {} and {} columns", a.arity, b.arity));
    }
    let mut enc = Enc::new(schemas, cfg, bound, reach);
    let mut out = Vec::with_capacity(a.arity);
    for i in 0..a.arity {
        let ty = match (a.types.get(i).copied().flatten(), b.types.get(i).copied().flatten()) {
            (Some(x), Some(y)) if x != y => return Err(format!("column {i} is {x:?} on one side and {y:?} on the other")),
            (x, y) => x.or(y),
        };
        let cell = Cell { v: Dynamic::fresh_const("o", &enc.val), ty };
        enc.typed(&cell);
        out.push(cell);
    }
    let mut counts = Vec::with_capacity(2);
    for q in queries {
        enc.widths = q.widths.clone();
        enc.env.clear();
        enc.env.insert(OUT_VAR_ID, out.clone());
        counts.push(enc.count(&q.term)?);
    }
    let Some(solver) = setsolver::solver(cfg.timeout_ms) else {
        return Ok(Step::Unknown("Z3 refused the time limit".into()));
    };
    for fact in enc.finish() {
        solver.assert(&fact);
    }
    solver.assert(counts[0].eq(&counts[1]).not());
    match solver.check() {
        SatResult::Unsat => Ok(Step::NoModel),
        SatResult::Unknown => Ok(Step::Unknown(solver.get_reason_unknown().unwrap_or_else(|| "unknown".into()))),
        SatResult::Sat => {
            let Some(model) = solver.get_model() else { return Ok(Step::Unknown("no model returned".into())) };
            match enc.decode(&model, &out, &counts) {
                Ok(instance) => Ok(Step::Model(Box::new(instance))),
                Err(why) => Ok(Step::Unread(why)),
            }
        }
    }
}

/// A value and the IR type it is known to have, if any.
#[derive(Clone)]
struct Cell {
    v: Dynamic,
    ty: Option<Type>,
}

struct Row {
    cells: Vec<Cell>,
    active: Bool,
    mult: Int,
}

/// Some columns of one candidate tuple, the conditions under which it is one, and the table row
/// it is when it is exactly that.
#[derive(Clone)]
struct Partial {
    cols: BTreeMap<usize, Cell>,
    guard: Vec<Bool>,
    row: Option<(String, usize)>,
}

struct Cand {
    cells: Vec<Cell>,
    guard: Vec<Bool>,
    row: Option<(String, usize)>,
}

/// What a sum does at each of its instances: given the conditions under which the instance counts
/// and the part of the sum's body that is live there (one summand of it), with the sum's variables
/// bound in the encoder's environment.
type Visit<'v> = &'v mut dyn FnMut(&mut Enc<'_>, &[Bool], &UTerm) -> Result<(), String>;

/// The rows of one table a model holds, each with how often it occurs.
type Present = Vec<(Vec<Cell>, i64)>;

const NO_DOMAIN: &str = "a sum over a variable with no finite domain";

struct Enc<'a> {
    cfg: &'a Config,
    bound: usize,
    reach: Reach,
    val: Sort,
    schemas: HashMap<&'a str, &'a Schema>,
    funcs: HashMap<String, FuncDecl>,
    consts: Vec<(UConst, Dynamic)>,
    const_index: HashMap<UConst, usize>,
    rows: BTreeMap<String, Vec<Row>>,
    env: HashMap<u32, Vec<Cell>>,
    widths: HashMap<u32, usize>,
    facts: Vec<Bool>,
    ranked: HashSet<(Order, Dynamic)>,
    intvals: HashSet<Int>,
    applied: HashSet<(String, Vec<Dynamic>)>,
    symbols: Vec<(UTerm, Cell)>,
    /// Every value a domain pinned a column to.
    computed: Vec<Cell>,
    inexact: BTreeSet<String>,
    instances: usize,
}

fn all(parts: &[Bool]) -> Bool {
    match parts {
        [] => Bool::from_bool(true),
        [one] => one.clone(),
        many => Bool::and(many),
    }
}

fn any(parts: &[Bool]) -> Bool {
    match parts {
        [] => Bool::from_bool(false),
        [one] => one.clone(),
        many => Bool::or(many),
    }
}

fn base_of(v: &UVar) -> u32 {
    match v {
        UVar::Base(id) => *id,
        UVar::Proj { base, .. } => base_of(base),
    }
}

/// Whether `t` reads one of `ids` free (an inner sum that binds an id hides it).
fn mentions(t: &UTerm, ids: &[u32]) -> bool {
    match t {
        UTerm::Const(_) => false,
        UTerm::Var(v) | UTerm::Table { var: v, .. } => ids.contains(&base_of(v)),
        UTerm::Pred { args, .. } | UTerm::Func { args, .. } => args.iter().any(|a| mentions(a, ids)),
        UTerm::Add(ts) | UTerm::Mul(ts) => ts.iter().any(|c| mentions(c, ids)),
        UTerm::Squash(c) | UTerm::Neg(c) => mentions(c, ids),
        UTerm::Sum { vars, body } => {
            let rest: Vec<u32> = ids.iter().copied().filter(|id| !vars.iter().any(|v| base_of(v) == *id)).collect();
            !rest.is_empty() && mentions(body, &rest)
        }
    }
}

/// The columns of `id` that `t` reads free, into `cols`; `false` when it reads the whole tuple.
fn reads(t: &UTerm, id: u32, cols: &mut BTreeSet<usize>) -> bool {
    match t {
        UTerm::Const(_) => true,
        UTerm::Var(UVar::Proj { index, base }) if **base == UVar::Base(id) => {
            cols.insert(*index as usize);
            true
        }
        UTerm::Var(v) | UTerm::Table { var: v, .. } => base_of(v) != id,
        UTerm::Pred { args, .. } | UTerm::Func { args, .. } => args.iter().all(|a| reads(a, id, cols)),
        UTerm::Add(ts) | UTerm::Mul(ts) => ts.iter().all(|c| reads(c, id, cols)),
        UTerm::Squash(c) | UTerm::Neg(c) => reads(c, id, cols),
        UTerm::Sum { vars, body } => vars.iter().any(|v| base_of(v) == id) || reads(body, id, cols),
    }
}

/// A term that is a multiplicity wherever it stands: an integer by construction, never a value of
/// another type.
fn numeric(t: &UTerm) -> bool {
    match t {
        UTerm::Const(UConst::Int(_)) | UTerm::Pred { .. } | UTerm::Squash(_) | UTerm::Neg(_) | UTerm::Table { .. } | UTerm::Sum { .. } => true,
        UTerm::Add(ts) | UTerm::Mul(ts) => ts.iter().all(|c| numeric(c)),
        UTerm::Const(_) | UTerm::Var(_) | UTerm::Func { .. } => false,
    }
}

/// A parameter carrier (`QP<n>`) or its NULL flag: a function of constants that stands for a value
/// the caller supplies, so any value is one it can have.
fn is_parameter(name: &str) -> bool {
    let name = name.strip_prefix("isnull:").unwrap_or(name);
    name.strip_prefix("QP").is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// A term with no variable: constants, and functions of such terms.
fn closed(t: &UTerm) -> bool {
    match t {
        UTerm::Const(_) => true,
        UTerm::Func { args, .. } => args.iter().all(closed),
        _ => false,
    }
}

/// The type a function's name says it returns (`name(ARGS)->RET`), when it says one. A function's
/// null flag (`isnull:name(ARGS)->RET`) is named after the function and is a number: the terms
/// compare it with 1.
fn returns(name: &str) -> Option<Type> {
    if name.starts_with("isnull:") {
        return Some(Type::Integer);
    }
    name.rsplit_once("->").and_then(|(_, ret)| Type::parse(ret).ok())
}

fn const_type(c: &UConst) -> Option<Type> {
    match c {
        UConst::Int(_) => Some(Type::Integer),
        UConst::Decimal(_) => Some(Type::Real),
        UConst::Str(_) => Some(Type::Varchar),
        UConst::Null => None,
    }
}

/// The interpreted order a type's cells are decoded by.
fn decoding_order(ty: Type) -> Option<Order> {
    match ty {
        Type::Integer | Type::Boolean => Some(Order::Integer),
        Type::Varchar => Some(Order::Text),
        Type::Date => Some(Order::Date),
        Type::Time => Some(Order::Time),
        Type::Timestamp => Some(Order::Timestamp),
        _ => None,
    }
}

fn common_columns(ps: &[Partial]) -> BTreeSet<usize> {
    let mut it = ps.iter();
    let Some(first) = it.next() else { return BTreeSet::new() };
    let mut common: BTreeSet<usize> = first.cols.keys().copied().collect();
    for p in it {
        common.retain(|c| p.cols.contains_key(c));
    }
    common
}

impl<'a> Enc<'a> {
    fn new(schemas: &'a [Schema], cfg: &'a Config, bound: usize, reach: Reach) -> Self {
        Enc {
            cfg,
            bound,
            reach,
            val: Sort::uninterpreted(Symbol::String("Val".into())),
            schemas: schemas.iter().map(|s| (s.name.as_str(), s)).collect(),
            funcs: HashMap::new(),
            consts: Vec::new(),
            const_index: HashMap::new(),
            rows: BTreeMap::new(),
            env: HashMap::new(),
            widths: HashMap::new(),
            facts: Vec::new(),
            ranked: HashSet::new(),
            intvals: HashSet::new(),
            applied: HashSet::new(),
            symbols: Vec::new(),
            computed: Vec::new(),
            inexact: BTreeSet::new(),
            instances: 0,
        }
    }

    fn apply(&mut self, name: String, domain: &[&Sort], range: &Sort, args: &[&dyn Ast]) -> Dynamic {
        self.funcs.entry(name.clone()).or_insert_with(|| FuncDecl::new(name, domain, range)).apply(args)
    }

    fn apply_vals(&mut self, name: String, args: &[Dynamic], range: &Sort) -> Dynamic {
        let domain: Vec<Sort> = vec![self.val.clone(); args.len()];
        let refs: Vec<&Sort> = domain.iter().collect();
        let asts: Vec<&dyn Ast> = args.iter().map(|v| v as &dyn Ast).collect();
        self.apply(name, &refs, range, &asts)
    }

    fn constant(&mut self, c: &UConst) -> Dynamic {
        if let Some(i) = self.const_index.get(c) {
            return self.consts[*i].1.clone();
        }
        let k = Dynamic::fresh_const("k", &self.val);
        self.const_index.insert(c.clone(), self.consts.len());
        self.consts.push((c.clone(), k.clone()));
        if let UConst::Int(n) = c {
            let n = Int::from_i64(*n);
            let rank = self.rank_of(Order::Integer, &k);
            self.facts.push(rank.eq(&n));
            let back = self.apply("ord-inverse:Integer".to_string(), &[&Sort::int()], &self.val.clone(), &[&n]);
            self.facts.push(back.eq(&k));
        }
        k
    }

    fn null(&mut self) -> Dynamic {
        self.constant(&UConst::Null)
    }

    fn rank_of(&mut self, order: Order, v: &Dynamic) -> Int {
        let val = self.val.clone();
        self.apply(format!("ord:{order:?}"), &[&val], &Sort::int(), &[v]).as_int().expect("an integer-valued function")
    }

    /// `v`'s rank in `order`, which determines `v` unless `v` is NULL. Where the search holds
    /// integers to 64 bits, an integer is one: no SQL integer type is wider, and an instance holds
    /// nothing wider.
    fn rank(&mut self, order: Order, v: &Dynamic) -> Int {
        let rank = self.rank_of(order, v);
        if self.ranked.insert((order, v.clone())) {
            let null = self.null();
            let back = self.apply(format!("ord-inverse:{order:?}"), &[&Sort::int()], &self.val.clone(), &[&rank]);
            self.facts.push(v.eq(&null).not().implies(back.eq(v)));
            if order == Order::Integer && self.reach.sixty_four_bits {
                self.facts.push(rank.ge(Int::from_i64(i64::MIN)));
                self.facts.push(rank.le(Int::from_i64(i64::MAX)));
            }
        }
        rank
    }

    /// The value that is the integer `n`.
    fn intval(&mut self, n: &Int) -> Dynamic {
        if let Some(k) = n.as_i64() {
            return self.constant(&UConst::Int(k));
        }
        let v = self.apply("ord-inverse:Integer".to_string(), &[&Sort::int()], &self.val.clone(), &[n]);
        if self.intvals.insert(n.clone()) {
            let rank = self.rank_of(Order::Integer, &v);
            self.facts.push(rank.eq(n));
            let null = self.null();
            self.facts.push(v.eq(&null).not());
        }
        v
    }

    /// The integer a value is, exact for an INTEGER or BOOLEAN one. A value of no known type is
    /// NULL or a function's result: the first is read as a number only under a guard that fails,
    /// and the second is marked where the function is applied.
    fn as_int(&mut self, cell: &Cell) -> Int {
        if !matches!(cell.ty, None | Some(Type::Integer | Type::Boolean)) {
            self.inexact.insert(NOT_A_NUMBER.to_string());
        }
        self.rank(Order::Integer, &cell.v)
    }

    /// Makes a cell of an ordered type decodable: its rank determines it.
    fn typed(&mut self, cell: &Cell) {
        if let Some(order) = cell.ty.and_then(decoding_order) {
            self.rank(order, &cell.v);
        }
    }

    /// The symbolic rows of `name`, made on first use with everything its schema says of them.
    fn ensure_rows(&mut self, name: &str) -> Result<(), String> {
        if self.rows.contains_key(name) {
            return Ok(());
        }
        let schema = *self.schemas.get(name).ok_or_else(|| format!("no schema for table {name}"))?;
        let width = schema.types.len();
        let (zero, one, null) = (self.constant(&UConst::Int(0)), self.constant(&UConst::Int(1)), self.null());
        let mut rows: Vec<Row> = Vec::with_capacity(self.bound);
        for _ in 0..self.bound {
            let cells: Vec<Cell> =
                schema.types.iter().map(|ty| Cell { v: Dynamic::fresh_const("r", &self.val), ty: Some(*ty) }).collect();
            let args: Vec<Dynamic> = cells.iter().map(|c| c.v.clone()).collect();
            let mult = self.apply_vals(format!("T:{name}/{width}"), &args, &Sort::int()).as_int().expect("an integer");
            let active = Bool::fresh_const("a");
            self.facts.push(active.iff(mult.ge(Int::from_i64(1))));
            self.facts.push(mult.ge(Int::from_i64(0)));
            self.facts.push(mult.le(Int::from_i64(self.reach.copies.max(1))));
            if let Some(prev) = rows.last() {
                // Active rows first: one model per set of rows, not one per arrangement.
                self.facts.push(active.implies(&prev.active));
            }
            let mut holds: Vec<Bool> = Vec::new();
            for (c, cell) in cells.iter().enumerate() {
                if schema.nullable.get(c) == Some(&false) {
                    holds.push(cell.v.eq(&null).not());
                }
                if cell.ty == Some(Type::Boolean) {
                    holds.push(Bool::or(&[cell.v.eq(&zero), cell.v.eq(&one), cell.v.eq(&null)]));
                }
                self.typed(cell);
            }
            for earlier in &rows {
                let same: Vec<Bool> = cells.iter().zip(&earlier.cells).map(|(x, y)| x.v.eq(&y.v)).collect();
                holds.push(earlier.active.implies(all(&same).not()));
                for key in schema.enforced_keys() {
                    let differ: Vec<Bool> =
                        key.iter().filter(|c| **c < width).map(|c| cells[*c].v.eq(&earlier.cells[*c].v).not()).collect();
                    holds.push(earlier.active.implies(any(&differ)));
                }
            }
            if schema.enforced_keys().next().is_some() {
                holds.push(mult.eq(Int::from_i64(1)));
            }
            self.facts.push(active.implies(all(&holds)));
            rows.push(Row { cells, active, mult });
        }
        self.rows.insert(name.to_string(), rows);
        Ok(())
    }

    /// `T(cells)`: a row's own multiplicity, or for any other tuple one that is positive only where
    /// the tuple is an active row.
    fn table(&mut self, name: &str, cells: &[Cell]) -> Result<Int, String> {
        self.ensure_rows(name)?;
        let rows = &self.rows[name];
        let width = self.schemas[name].types.len();
        if cells.len() != width {
            return Err(format!("table {name} has {width} columns, applied to {}", cells.len()));
        }
        if let Some(row) = rows.iter().find(|r| r.cells.iter().zip(cells).all(|(x, y)| x.v == y.v)) {
            return Ok(row.mult.clone());
        }
        let args: Vec<Dynamic> = cells.iter().map(|c| c.v.clone()).collect();
        let count = self.apply_vals(format!("T:{name}/{width}"), &args, &Sort::int()).as_int().expect("an integer");
        if self.applied.insert((name.to_string(), args.clone())) {
            let is_row: Vec<Bool> = self.rows[name]
                .iter()
                .map(|r| {
                    let mut same: Vec<Bool> = r.cells.iter().zip(&args).map(|(x, y)| x.v.eq(y)).collect();
                    same.push(r.active.clone());
                    all(&same)
                })
                .collect();
            self.facts.push(count.ge(Int::from_i64(0)));
            self.facts.push(count.ge(Int::from_i64(1)).implies(any(&is_row)));
        }
        Ok(count)
    }

    fn tuple(&self, v: &UVar) -> Result<Vec<Cell>, String> {
        match v {
            UVar::Base(id) => self.env.get(id).cloned().ok_or_else(|| format!("unbound Base({id})")),
            UVar::Proj { .. } => Err("a table over a column".into()),
        }
    }

    /// A multiplicity position.
    fn count(&mut self, t: &UTerm) -> Result<Int, String> {
        let (zero, one) = (Int::from_i64(0), Int::from_i64(1));
        Ok(match t {
            UTerm::Const(UConst::Int(n)) => Int::from_i64(*n),
            UTerm::Table { name, var } => {
                let cells = self.tuple(var)?;
                self.table(name, &cells)?
            }
            UTerm::Pred { kind, args } => self.pred(*kind, args)?.ite(&one, &zero),
            UTerm::Squash(c) => self.set(c)?.ite(&one, &zero),
            UTerm::Neg(c) => self.set(c)?.ite(&zero, &one),
            UTerm::Add(ts) => {
                let parts: Vec<Int> = ts.iter().map(|c| self.count(c)).collect::<Result<_, _>>()?;
                if parts.is_empty() { zero } else { Int::add(&parts) }
            }
            UTerm::Mul(ts) => {
                // The 0/1 factors guard the rest, which keeps the arithmetic linear wherever the
                // term's own is, and reads a guarded value only under its guard.
                let (guards, rest): (Vec<&Rc<UTerm>>, Vec<&Rc<UTerm>>) = ts.iter().partition(|f| is_zero_one(f));
                let guards: Vec<Bool> = guards.into_iter().map(|g| self.set(g)).collect::<Result<_, _>>()?;
                let parts: Vec<Int> = rest.into_iter().map(|c| self.count(c)).collect::<Result<_, _>>()?;
                let product = match parts.as_slice() {
                    [] => one,
                    [single] => single.clone(),
                    many => Int::mul(many),
                };
                if guards.is_empty() { product } else { all(&guards).ite(&product, &zero) }
            }
            UTerm::Sum { vars, body } => {
                let mut terms: Vec<Int> = Vec::new();
                self.sum(vars, body, &mut |enc, guard, live| {
                    let n = enc.count(live)?;
                    terms.push(all(guard).ite(&n, &Int::from_i64(0)));
                    Ok(())
                })?;
                if terms.is_empty() { zero } else { Int::add(&terms) }
            }
            UTerm::Const(_) | UTerm::Var(_) | UTerm::Func { .. } => {
                let cell = self.value(t)?;
                self.as_int(&cell)
            }
        })
    }

    /// A set position: only whether the multiplicity is non-zero matters.
    fn set(&mut self, t: &UTerm) -> Result<Bool, String> {
        Ok(match t {
            UTerm::Const(UConst::Int(n)) => Bool::from_bool(*n != 0),
            UTerm::Table { name, var } => {
                let cells = self.tuple(var)?;
                self.table(name, &cells)?.ge(Int::from_i64(1))
            }
            UTerm::Pred { kind, args } => self.pred(*kind, args)?,
            UTerm::Squash(c) => self.set(c)?,
            UTerm::Neg(c) => self.set(c)?.not(),
            UTerm::Add(ts) => {
                let parts: Vec<Bool> = ts.iter().map(|c| self.set(c)).collect::<Result<_, _>>()?;
                any(&parts)
            }
            UTerm::Mul(ts) => {
                let parts: Vec<Bool> = ts.iter().map(|c| self.set(c)).collect::<Result<_, _>>()?;
                all(&parts)
            }
            UTerm::Sum { vars, body } => {
                let mut terms: Vec<Bool> = Vec::new();
                self.sum(vars, body, &mut |enc, guard, live| {
                    let mut parts = guard.to_vec();
                    parts.push(enc.set(live)?);
                    terms.push(all(&parts));
                    Ok(())
                })?;
                any(&terms)
            }
            UTerm::Const(_) | UTerm::Var(_) | UTerm::Func { .. } => {
                let cell = self.value(t)?;
                self.as_int(&cell).eq(Int::from_i64(0)).not()
            }
        })
    }

    /// A value position (a `Pred`/`Func` argument).
    fn value(&mut self, t: &UTerm) -> Result<Cell, String> {
        Ok(match t {
            UTerm::Add(ts) | UTerm::Mul(ts) if !numeric(t) => self.mixed(ts, matches!(t, UTerm::Mul(_)))?,
            UTerm::Const(c) => Cell { v: self.constant(c), ty: const_type(c) },
            UTerm::Var(UVar::Proj { index, base }) => {
                let row = self.tuple(base)?;
                row.get(*index as usize).cloned().ok_or_else(|| format!("column {index} out of range"))?
            }
            UTerm::Var(UVar::Base(id)) => return Err(format!("whole-tuple var Base({id}) in value position")),
            UTerm::Func { name, args } => self.func(t, name, args)?,
            // Integer arithmetic, a multiplicity used as a value, or an aggregate's or scalar
            // subquery's sum: the integer's own value.
            UTerm::Add(_) | UTerm::Mul(_) | UTerm::Pred { .. } | UTerm::Squash(_) | UTerm::Neg(_) | UTerm::Table { .. } | UTerm::Sum { .. } => {
                let n = self.count(t)?;
                Cell { v: self.intval(&n), ty: Some(Type::Integer) }
            }
        })
    }

    fn func(&mut self, t: &UTerm, name: &str, args: &[UTerm]) -> Result<Cell, String> {
        if let (true, [arg]) = (name == NUMERIC_EQ_KEY, args) {
            // SQL's numeric `=` key: a number's value alone, which an integer already is.
            if let UTerm::Const(c) = arg {
                if let Some(k) = c.numeric_canonical() {
                    return Ok(Cell { v: self.constant(&k), ty: const_type(&k) });
                }
            }
            let inner = self.value(arg)?;
            if inner.ty == Some(Type::Integer) {
                return Ok(inner);
            }
        }
        let cells: Vec<Cell> = args.iter().map(|a| self.value(a)).collect::<Result<_, _>>()?;
        let vals: Vec<Dynamic> = cells.into_iter().map(|c| c.v).collect();
        let range = self.val.clone();
        let cell = Cell { v: self.apply_vals(format!("f:{name}/{}", vals.len()), &vals, &range), ty: returns(name) };
        if closed(t) {
            if !self.symbols.iter().any(|(s, _)| s == t) {
                self.typed(&cell);
                self.symbols.push((t.clone(), cell.clone()));
                if is_parameter(name) {
                    if !name.starts_with("isnull:") {
                        // What the parameter is where it is not NULL: whether it is NULL is its
                        // flag's to say, and a NULL here would be a NULL parameter the flag denies.
                        let null = self.null();
                        self.facts.push(cell.v.eq(&null).not());
                    } else if !self.cfg.null_parameters {
                        let one = self.constant(&UConst::Int(1));
                        self.facts.push(cell.v.eq(&one).not());
                    }
                }
            }
            if !is_parameter(name) {
                // A cast of a literal, say: it has one value, and the model chose it.
                self.inexact.insert(CLOSED_FUNCTION.to_string());
            }
        } else {
            self.inexact.insert(UNINTERPRETED.to_string());
        }
        Ok(cell)
    }

    /// A sum or product in a value position with an operand that is a value and not a multiplicity:
    /// SQL's selections (`null·Null + ¬null·v`, a `CASE`) and integer arithmetic, which the terms
    /// write alike. Read as the evaluator reads them: an operand that is the operation's unit drops
    /// out (and a zero factor annihilates a product); one operand left is the result, whatever its
    /// type; several left are integers, added or multiplied.
    fn mixed(&mut self, ts: &[Rc<UTerm>], product: bool) -> Result<Cell, String> {
        let (numbers, values): (Vec<&Rc<UTerm>>, Vec<&Rc<UTerm>>) = ts.iter().partition(|c| numeric(c));
        let zero = self.constant(&UConst::Int(0));
        if let (true, [value]) = (product && numbers.iter().all(|g| is_zero_one(g)), values.as_slice()) {
            // Guards on one value: the value where they hold.
            let guards: Vec<Bool> = numbers.iter().map(|g| self.set(g)).collect::<Result<_, _>>()?;
            let cell = self.value(value)?;
            return Ok(Cell { v: all(&guards).ite(&cell.v, &zero), ty: cell.ty });
        }
        let unit = self.constant(&UConst::Int(product as i64));
        let unit_number = Int::from_i64(product as i64);
        // The multiplicities as one number, then each value: (is the unit, as a value, as a number).
        let mut operands: Vec<(Bool, Dynamic, Option<Int>)> = Vec::with_capacity(values.len() + 1);
        if !numbers.is_empty() {
            let parts: Vec<Rc<UTerm>> = numbers.into_iter().cloned().collect();
            let n = self.count(&if product { UTerm::Mul(parts) } else { UTerm::Add(parts) })?;
            operands.push((n.eq(&unit_number), self.intval(&n), Some(n)));
        }
        let mut ty = None;
        for value in values {
            let cell = self.value(value)?;
            let number = matches!(cell.ty, Some(Type::Integer | Type::Boolean)).then(|| self.rank(Order::Integer, &cell.v));
            ty = ty.or(cell.ty);
            operands.push((cell.v.eq(&unit), cell.v, number));
        }
        // One operand left: the first that is not the unit (the unit itself when none is).
        let mut out = unit;
        for (is_unit, value, _) in operands.iter().rev() {
            out = is_unit.ite(&out, value);
        }
        // Several left: arithmetic over the operands that are integers.
        let integers: Vec<(&Bool, &Int)> = operands.iter().filter_map(|(u, _, n)| n.as_ref().map(|n| (u, n))).collect();
        if integers.len() >= 2 {
            let mut several: Vec<Bool> = Vec::new();
            for (i, (first, _)) in integers.iter().enumerate() {
                for (second, _) in &integers[i + 1..] {
                    several.push(Bool::and(&[first.not(), second.not()]));
                }
            }
            let parts: Vec<Int> = integers.iter().map(|(_, n)| (*n).clone()).collect();
            let total = if product { Int::mul(&parts) } else { Int::add(&parts) };
            let total = self.intval(&total);
            out = any(&several).ite(&total, &out);
        }
        if product {
            let annihilated: Vec<Bool> = operands.iter().map(|(_, value, _)| value.eq(&zero)).collect();
            out = any(&annihilated).ite(&zero, &out);
        }
        Ok(Cell { v: out, ty })
    }

    fn pred(&mut self, kind: PredKind, args: &[UTerm]) -> Result<Bool, String> {
        let [a, b] = args else { return Err("a predicate of other than two operands".into()) };
        let (ca, cb) = (self.value(a)?, self.value(b)?);
        match (kind, kind.order()) {
            (PredKind::Eq, _) => Ok(ca.v.eq(&cb.v)),
            (PredKind::Ne, _) => Ok(ca.v.eq(&cb.v).not()),
            (_, Some(order)) if order != Order::Opaque => {
                let (ra, rb) = (self.rank(order, &ca.v), self.rank(order, &cb.v));
                let null = self.null();
                let holds = match kind {
                    PredKind::Lt(_) => ra.lt(&rb),
                    PredKind::Le(_) => ra.le(&rb),
                    PredKind::Gt(_) => ra.gt(&rb),
                    _ => ra.ge(&rb),
                };
                Ok(Bool::and(&[ca.v.eq(&null).not(), cb.v.eq(&null).not(), holds]))
            }
            _ => {
                self.inexact.insert(OPAQUE_ORDER.to_string());
                let lt = |enc: &mut Self, x: &Dynamic, y: &Dynamic| -> Bool {
                    enc.apply_vals("lt".to_string(), &[x.clone(), y.clone()], &Sort::bool()).as_bool().expect("a relation")
                };
                Ok(match kind {
                    PredKind::Lt(_) => lt(self, &ca.v, &cb.v),
                    PredKind::Le(_) => lt(self, &cb.v, &ca.v).not(),
                    PredKind::Gt(_) => lt(self, &cb.v, &ca.v),
                    _ => lt(self, &ca.v, &cb.v).not(),
                })
            }
        }
    }

    /// Visits every instance of `Σ_vars body`: one summand of the body with `vars` bound to one
    /// choice of domain tuples, under the conditions that make that choice one the sum counts.
    fn sum(&mut self, vars: &[UVar], body: &UTerm, visit: Visit<'_>) -> Result<(), String> {
        // Σ_x Σ_y f = Σ_{x,y} f, unless the inner sum binds one of the outer's variables again.
        let mut ids: Vec<u32> = Vec::with_capacity(vars.len());
        let mut inner = body;
        let mut level = vars;
        loop {
            for v in level {
                let UVar::Base(id) = v else { return Err("a sum over a column".into()) };
                ids.push(*id);
            }
            match inner {
                UTerm::Sum { vars, body } if !vars.iter().any(|v| ids.contains(&base_of(v))) => {
                    level = vars;
                    inner = body;
                }
                _ => break,
            }
        }
        // Σ_v (a + b) = Σ_v a + Σ_v b: each summand has its own domains.
        let summands: Vec<&UTerm> = match inner {
            UTerm::Add(ts) if !ids.is_empty() => ts.iter().map(|c| &**c).collect(),
            other => vec![other],
        };
        let saved: Vec<(u32, Option<Vec<Cell>>)> = ids.iter().map(|id| (*id, self.env.remove(id))).collect();
        let mut result = Ok(());
        for s in summands {
            result = self.instances(&ids, s, &[], &mut Vec::new(), &mut *visit);
            if result.is_err() {
                break;
            }
        }
        self.restore(saved);
        result
    }

    fn restore(&mut self, saved: Vec<(u32, Option<Vec<Cell>>)>) {
        for (id, old) in saved {
            match old {
                Some(cells) => self.env.insert(id, cells),
                None => self.env.remove(&id),
            };
        }
    }

    /// Binds `ids` one at a time, each to every tuple of its domain in `body`, and visits `body`
    /// once all are bound. `pending` are enclosing variables that have no value yet (a domain being
    /// computed through this sum).
    fn instances(&mut self, ids: &[u32], body: &UTerm, pending: &[u32], guard: &mut Vec<Bool>, visit: Visit<'_>) -> Result<(), String> {
        if ids.is_empty() {
            self.instances += 1;
            if self.instances > self.cfg.max_instances {
                return Err("the expansion is too large".into());
            }
            return visit(self, guard, body);
        }
        for (k, id) in ids.iter().enumerate() {
            let rest: Vec<u32> = ids.iter().enumerate().filter(|(j, _)| *j != k).map(|(_, v)| *v).collect();
            let mut waiting = rest.clone();
            waiting.extend_from_slice(pending);
            let Some(cands) = self.candidates(*id, body, &waiting)? else { continue };
            let mut seen: Vec<Cand> = Vec::new();
            let mut result = Ok(());
            for cand in cands {
                let before = guard.len();
                guard.extend(cand.guard.iter().cloned());
                for earlier in &seen {
                    match (&earlier.row, &cand.row) {
                        // Two active rows of one table differ already.
                        (Some((t, i)), Some((u, j))) if t == u && i != j => {}
                        // One row reached twice (through two summands, say): the same tuple.
                        (Some(x), Some(y)) if x == y => guard.push(all(&earlier.guard).not()),
                        _ => {
                            let mut same: Vec<Bool> =
                                earlier.cells.iter().zip(&cand.cells).map(|(x, y)| x.v.eq(&y.v)).collect();
                            same.extend(earlier.guard.iter().cloned());
                            guard.push(all(&same).not());
                        }
                    }
                }
                self.env.insert(*id, cand.cells.clone());
                result = self.instances(&rest, body, pending, guard, &mut *visit);
                guard.truncate(before);
                seen.push(cand);
                if result.is_err() {
                    break;
                }
            }
            self.env.remove(id);
            return result;
        }
        Err(NO_DOMAIN.into())
    }

    /// The tuples `id` need range over in `Σ_id body`, or `None` when `body` gives no finite set.
    fn candidates(&mut self, id: u32, body: &UTerm, waiting: &[u32]) -> Result<Option<Vec<Cand>>, String> {
        let width = *self.widths.get(&id).ok_or_else(|| format!("no width for Base({id})"))?;
        if width == 0 {
            return Ok(Some(vec![Cand { cells: Vec::new(), guard: Vec::new(), row: None }]));
        }
        let Some(partials) = self.dom(id, body, width, waiting)? else { return Ok(None) };
        let mut out = Vec::with_capacity(partials.len());
        for p in partials {
            match self.complete(id, body, p, width, waiting)? {
                Some(c) => out.push(c),
                None => return Ok(None),
            }
        }
        Ok(Some(out))
    }

    /// The domain rules of the module doc: tuples (some of their columns) that cover every value
    /// of `id` at which `t` is not zero.
    fn dom(&mut self, id: u32, t: &UTerm, width: usize, waiting: &[u32]) -> Result<Option<Vec<Partial>>, String> {
        Ok(match t {
            UTerm::Const(UConst::Int(0)) => Some(Vec::new()),
            UTerm::Table { name, var: UVar::Base(v) } if *v == id => {
                self.ensure_rows(name)?;
                Some(
                    self.rows[name]
                        .iter()
                        .enumerate()
                        .map(|(i, r)| Partial {
                            cols: r.cells.iter().cloned().enumerate().collect(),
                            guard: vec![r.active.clone()],
                            row: Some((name.clone(), i)),
                        })
                        .collect(),
                )
            }
            UTerm::Pred { kind: PredKind::Eq, args } => {
                let [a, b] = args.as_slice() else { return Ok(None) };
                let mut unready = waiting.to_vec();
                unready.push(id);
                for (side, other) in [(a, b), (b, a)] {
                    if let UTerm::Var(UVar::Proj { index, base }) = side {
                        if **base == UVar::Base(id) && !mentions(other, &unready) {
                            let cell = self.value(other)?;
                            self.computed.push(cell.clone());
                            let cols = BTreeMap::from([(*index as usize, cell)]);
                            return Ok(Some(vec![Partial { cols, guard: Vec::new(), row: None }]));
                        }
                    }
                }
                None
            }
            UTerm::Squash(c) => self.dom(id, c, width, waiting)?,
            UTerm::Mul(fs) => {
                let is_atom = |f: &&UTerm| matches!(f, UTerm::Table { var: UVar::Base(v), .. } if *v == id);
                let factors = || fs.iter().map(|f| &**f);
                let ordered: Vec<&UTerm> = factors().filter(is_atom).chain(factors().filter(|f| !is_atom(f))).collect();
                let mut acc = vec![Partial { cols: BTreeMap::new(), guard: Vec::new(), row: None }];
                let mut have: BTreeSet<usize> = BTreeSet::new();
                for f in ordered {
                    if have.len() >= width {
                        break;
                    }
                    let Some(d) = self.dom(id, f, width, waiting)? else { continue };
                    if d.is_empty() {
                        return Ok(Some(Vec::new()));
                    }
                    let new: Vec<usize> = common_columns(&d).into_iter().filter(|c| !have.contains(c)).collect();
                    if new.is_empty() {
                        continue;
                    }
                    if acc.len().saturating_mul(d.len()) > MAX_DOMAIN {
                        return Err("a domain is too large".into());
                    }
                    let mut next = Vec::with_capacity(acc.len() * d.len());
                    for p in &acc {
                        for q in &d {
                            let mut cols = p.cols.clone();
                            for c in &new {
                                cols.insert(*c, q.cols[c].clone());
                            }
                            let mut guard = p.guard.clone();
                            guard.extend(q.guard.iter().cloned());
                            let row = if p.cols.is_empty() && new.len() == q.cols.len() { q.row.clone() } else { None };
                            next.push(Partial { cols, guard, row });
                        }
                    }
                    acc = next;
                    have.extend(new);
                }
                if have.is_empty() { None } else { Some(acc) }
            }
            UTerm::Add(ts) => {
                let mut union: Vec<Partial> = Vec::new();
                for s in ts {
                    let Some(d) = self.dom(id, s, width, waiting)? else { return Ok(None) };
                    for p in d {
                        // A table's rows, once however many summands read the table.
                        if p.row.is_none() || !union.iter().any(|q| q.row == p.row && q.guard == p.guard) {
                            union.push(p);
                        }
                    }
                }
                project(union)
            }
            UTerm::Sum { vars, body } => {
                let mut ids = Vec::with_capacity(vars.len());
                for v in vars {
                    match v {
                        UVar::Base(v) if *v != id => ids.push(*v),
                        _ => return Ok(None),
                    }
                }
                let mut inner_waiting = waiting.to_vec();
                inner_waiting.push(id);
                let saved: Vec<(u32, Option<Vec<Cell>>)> = ids.iter().map(|v| (*v, self.env.remove(v))).collect();
                let mut found: Option<Vec<Partial>> = Some(Vec::new());
                let result = self.instances(&ids, body, &inner_waiting, &mut Vec::new(), &mut |enc, guard, live| {
                    let Some(all_found) = found.as_mut() else { return Ok(()) };
                    match enc.dom(id, live, width, waiting)? {
                        Some(d) => all_found.extend(d.into_iter().map(|mut p| {
                            let mut whole = guard.to_vec();
                            whole.append(&mut p.guard);
                            p.guard = whole;
                            p
                        })),
                        None => found = None,
                    }
                    Ok(())
                });
                self.restore(saved);
                match result {
                    Ok(()) => found.and_then(project),
                    // An inner variable with no domain of its own: no domain through this sum.
                    Err(why) if why == NO_DOMAIN => None,
                    Err(why) => return Err(why),
                }
            }
            _ => None,
        })
    }

    /// Closes the columns a domain tuple leaves open with the body's direct `[id.i = v]` factors
    /// whose `v` reads only columns already known; `None` when some column stays open.
    fn complete(&mut self, id: u32, body: &UTerm, mut p: Partial, width: usize, waiting: &[u32]) -> Result<Option<Cand>, String> {
        if p.cols.len() < width {
            let factors: Vec<&UTerm> = match body {
                UTerm::Mul(fs) => fs.iter().map(|f| &**f).collect(),
                other => vec![other],
            };
            let placeholder = Cell { v: self.null(), ty: None };
            loop {
                let mut progress = false;
                for f in &factors {
                    let UTerm::Pred { kind: PredKind::Eq, args } = f else { continue };
                    let [a, b] = args.as_slice() else { continue };
                    for (side, other) in [(a, b), (b, a)] {
                        let UTerm::Var(UVar::Proj { index, base }) = side else { continue };
                        let index = *index as usize;
                        if **base != UVar::Base(id) || index >= width || p.cols.contains_key(&index) || mentions(other, waiting) {
                            continue;
                        }
                        let mut read = BTreeSet::new();
                        if !reads(other, id, &mut read) || !read.iter().all(|c| p.cols.contains_key(c)) {
                            continue;
                        }
                        let cells: Vec<Cell> =
                            (0..width).map(|c| p.cols.get(&c).cloned().unwrap_or_else(|| placeholder.clone())).collect();
                        let old = self.env.insert(id, cells);
                        let cell = self.value(other);
                        self.restore(vec![(id, old)]);
                        let cell = cell?;
                        self.computed.push(cell.clone());
                        p.cols.insert(index, cell);
                        p.row = None;
                        progress = true;
                    }
                }
                if p.cols.len() >= width {
                    break;
                }
                if !progress {
                    return Ok(None);
                }
            }
        }
        let cells: Option<Vec<Cell>> = (0..width).map(|c| p.cols.remove(&c)).collect();
        Ok(cells.map(|cells| Cand { cells, guard: p.guard, row: p.row }))
    }

    /// Everything asserted beside the question itself: what was recorded while encoding, that
    /// string constants are ordered as their bytes are, and that constants of different value
    /// classes are different values.
    fn finish(&mut self) -> Vec<Bool> {
        let mut strings: Vec<(String, Dynamic)> = self
            .consts
            .iter()
            .filter_map(|(c, k)| match c {
                UConst::Str(s) => Some((s.clone(), k.clone())),
                _ => None,
            })
            .collect();
        strings.sort_by(|x, y| x.0.cmp(&y.0));
        let ranks: Vec<Int> = strings.iter().map(|(_, k)| self.rank(Order::Text, k)).collect();
        for pair in ranks.windows(2) {
            self.facts.push(pair[0].lt(&pair[1]));
        }
        let class_of = FuncDecl::new("value-class", &[&self.val], &Sort::int());
        let mut index: HashMap<ValueClass, (i64, Dynamic)> = HashMap::new();
        for (c, k) in &self.consts {
            let Some(class) = value_class(c) else { continue };
            let next = index.len() as i64;
            let (i, first) = index.entry(class).or_insert_with(|| (next, k.clone())).clone();
            if let Some(class_of_k) = class_of.apply(&[k]).as_int() {
                self.facts.push(class_of_k.eq(Int::from_i64(i)));
            }
            if first != *k {
                // `1` and `1.0`: one value under SQL's `=`, which is what a pair's results are
                // compared by, and two constants to the terms and to the evaluator.
                self.facts.push(first.eq(k));
                self.inexact.insert(SAME_NUMBER.to_string());
            }
        }
        std::mem::take(&mut self.facts)
    }

    /// Reads the model back as a database.
    fn decode(&mut self, model: &Model, out: &[Cell], counts: &[Int]) -> Result<Instance, String> {
        let truth = |b: &Bool| model.eval(b, true).and_then(|v| v.as_bool()) == Some(true);
        let number = |n: &Int| model.eval(n, true).and_then(|v| v.as_i64()).ok_or_else(|| "a number the model leaves open or past 64 bits".to_string());
        let null = self.null();
        let tables: Vec<(String, Present)> = self
            .rows
            .iter()
            .map(|(name, rows)| {
                let present: Result<Present, String> = rows
                    .iter()
                    .filter(|r| truth(&r.active))
                    .map(|r| Ok((r.cells.clone(), number(&r.mult)?)))
                    .collect();
                Ok((name.clone(), present?))
            })
            .collect::<Result<_, String>>()?;
        let symbols = self.symbols.clone();

        // Text: a constant keeps its spelling; every other string is named after its rank, between
        // the constants it lies between.
        let mut constant_ranks: Vec<(i64, String)> = Vec::new();
        for (c, k) in self.consts.clone() {
            if let UConst::Str(s) = c {
                constant_ranks.push((number(&self.rank_of(Order::Text, &k))?, s));
            }
        }
        constant_ranks.sort();
        let mut other_ranks: BTreeSet<i64> = BTreeSet::new();
        let every_cell = tables.iter().flat_map(|(_, rows)| rows.iter().flat_map(|(cells, _)| cells)).chain(out).chain(symbols.iter().map(|(_, c)| c));
        for cell in every_cell {
            if cell.ty == Some(Type::Varchar) && !truth(&cell.v.eq(&null)) {
                let rank = number(&self.rank_of(Order::Text, &cell.v))?;
                if !constant_ranks.iter().any(|(r, _)| *r == rank) {
                    other_ranks.insert(rank);
                }
            }
        }
        let mut names: BTreeMap<i64, String> = constant_ranks.iter().cloned().collect();
        let mut previous: Option<(Option<String>, usize)> = None;
        for rank in &other_ranks {
            let below = constant_ranks.iter().rev().find(|(r, _)| r < rank).map(|(_, s)| s.clone());
            let above = constant_ranks.iter().find(|(r, _)| r > rank).map(|(_, s)| s.clone());
            let ordinal = match &previous {
                Some((b, n)) if *b == below => n + 1,
                _ => 0,
            };
            let name = match &below {
                Some(s) => format!("{s}~{ordinal:03}"),
                None => format!("!{ordinal:03}"),
            };
            if above.is_some_and(|a| name >= a) {
                self.inexact.insert(TEXT_ORDER.to_string());
            }
            names.insert(*rank, name);
            previous = Some((below, ordinal));
        }

        // A value of a type with no interpretation here is what it equals in the model: a constant,
        // a cell of an interpreted type (`anchors`), or else a placeholder of its own.
        let mut placeholders: Vec<Dynamic> = Vec::new();
        let mut read = |enc: &mut Self, cell: &Cell, anchors: &[(Dynamic, UConst)]| -> Result<UConst, String> {
            if truth(&cell.v.eq(&null)) {
                return Ok(UConst::Null);
            }
            match cell.ty.and_then(decoding_order) {
                Some(Order::Text) => {
                    let rank = number(&enc.rank_of(Order::Text, &cell.v))?;
                    names.get(&rank).cloned().map(UConst::Str).ok_or_else(|| "a string with no name".to_string())
                }
                Some(order) => Ok(UConst::Int(number(&enc.rank_of(order, &cell.v))?)),
                None => {
                    if let Some((c, _)) = enc.consts.iter().find(|(_, k)| truth(&cell.v.eq(k))) {
                        return Ok(c.clone());
                    }
                    if let Some((_, value)) = anchors.iter().find(|(v, _)| truth(&cell.v.eq(v))) {
                        return Ok(value.clone());
                    }
                    let known = placeholders.iter().position(|v| truth(&cell.v.eq(v)));
                    let index = known.unwrap_or_else(|| {
                        placeholders.push(cell.v.clone());
                        placeholders.len() - 1
                    });
                    Ok(UConst::Str(format!("?{index}")))
                }
            }
        };
        let mut anchors: Vec<(Dynamic, UConst)> = Vec::new();
        let cells = tables.iter().flat_map(|(_, rows)| rows.iter().flat_map(|(cells, _)| cells)).chain(out).chain(symbols.iter().map(|(_, c)| c));
        for cell in cells.filter(|c| c.ty.and_then(decoding_order).is_some()) {
            let value = read(self, cell, &[])?;
            if value != UConst::Null {
                anchors.push((cell.v.clone(), value));
            }
        }
        let mut instance = Instance {
            tables: BTreeMap::new(),
            out: Vec::with_capacity(out.len()),
            counts: [number(&counts[0])?, number(&counts[1])?],
            symbols: Vec::with_capacity(symbols.len()),
            inexact: BTreeSet::new(),
            computed: Vec::new(),
        };
        for (name, rows) in &tables {
            let mut decoded = Vec::with_capacity(rows.len());
            for (cells, n) in rows {
                let row: Vec<UConst> = cells.iter().map(|c| read(self, c, &anchors)).collect::<Result<_, _>>()?;
                decoded.push((row, *n));
            }
            instance.tables.insert(name.clone(), decoded);
        }
        for cell in out {
            instance.out.push(read(self, cell, &anchors)?);
        }
        for (term, cell) in &symbols {
            instance.symbols.push((term.clone(), read(self, cell, &anchors)?));
        }
        instance.inexact = self.inexact.clone();
        for cell in &self.computed {
            let Some(order) = cell.ty.and_then(decoding_order).filter(|o| *o != Order::Text) else { continue };
            if truth(&cell.v.eq(&null)) {
                continue;
            }
            let rank = FuncDecl::new(format!("ord:{order:?}"), &[&self.val], &Sort::int()).apply(&[&cell.v]).as_int();
            if let Some(n) = rank.and_then(|r| number(&r).ok()) {
                if !instance.computed.contains(&UConst::Int(n)) {
                    instance.computed.push(UConst::Int(n));
                }
            }
        }
        Ok(instance)
    }
}

/// The partials cut down to the columns all of them give; `None` when they share none.
fn project(mut ps: Vec<Partial>) -> Option<Vec<Partial>> {
    if ps.is_empty() {
        return Some(ps);
    }
    let common = common_columns(&ps);
    if common.is_empty() {
        return None;
    }
    for p in &mut ps {
        if p.cols.len() != common.len() {
            p.cols.retain(|c, _| common.contains(c));
            p.row = None;
        }
    }
    Some(ps)
}

/// Adds the constants `t` holds to `into`.
fn constants(t: &UTerm, into: &mut Vec<UConst>) {
    match t {
        UTerm::Const(c) => {
            if !into.contains(c) {
                into.push(c.clone());
            }
        }
        UTerm::Var(_) | UTerm::Table { .. } => {}
        UTerm::Pred { args, .. } | UTerm::Func { args, .. } => args.iter().for_each(|a| constants(a, into)),
        UTerm::Add(ts) | UTerm::Mul(ts) => ts.iter().for_each(|c| constants(c, into)),
        UTerm::Squash(c) | UTerm::Neg(c) => constants(c, into),
        UTerm::Sum { body, .. } => constants(body, into),
    }
}

/// `t` with each of `symbols` replaced by its value.
fn substitute(t: &UTerm, symbols: &[(UTerm, UConst)]) -> UTerm {
    if symbols.is_empty() {
        return t.clone();
    }
    if let Some((_, v)) = symbols.iter().find(|(s, _)| s == t) {
        return UTerm::Const(v.clone());
    }
    let sub = |c: &Rc<UTerm>| Rc::new(substitute(c, symbols));
    match t {
        UTerm::Const(_) | UTerm::Var(_) | UTerm::Table { .. } => t.clone(),
        UTerm::Pred { kind, args } => UTerm::Pred { kind: *kind, args: args.iter().map(|a| substitute(a, symbols)).collect() },
        UTerm::Func { name, args } => UTerm::Func { name: name.clone(), args: args.iter().map(|a| substitute(a, symbols)).collect() },
        UTerm::Add(ts) => UTerm::Add(ts.iter().map(sub).collect()),
        UTerm::Mul(ts) => UTerm::Mul(ts.iter().map(sub).collect()),
        UTerm::Squash(c) => UTerm::Squash(sub(c)),
        UTerm::Neg(c) => UTerm::Neg(sub(c)),
        UTerm::Sum { vars, body } => UTerm::Sum { vars: vars.clone(), body: sub(body) },
    }
}

impl Instance {
    /// The multiplicity each term gives [`Instance::out`] on this database, by
    /// [`crate::solver::eval`]: an independent reading of the terms, which agrees with
    /// [`Instance::counts`] when the instance is exact. An inexact instance is not replayed: the
    /// evaluator would give its uninterpreted functions an interpretation of its own. `Err` also
    /// when the evaluator gives up: it enumerates the tuples of a grouped subquery over every value
    /// the instance and the term hold, which a wide one exhausts its budget on.
    pub fn replay(&self, queries: &[Query; 2]) -> Result<[i64; 2], String> {
        if let Some(why) = self.inexact.iter().next() {
            return Err(format!("not replayed: {why}"));
        }
        let mut tables: HashMap<String, Vec<Vec<UConst>>> = HashMap::new();
        for (name, rows) in &self.tables {
            let all_rows = tables.entry(name.clone()).or_default();
            for (row, n) in rows {
                for _ in 0..*n {
                    all_rows.push(row.clone());
                }
            }
        }
        let mut universe: Vec<UConst> = vec![UConst::Int(0), UConst::Int(1), UConst::Null];
        let stored = self.tables.values().flatten().flat_map(|(row, _)| row);
        for v in stored.chain(&self.out).chain(&self.computed).chain(self.symbols.iter().map(|(_, v)| v)) {
            if !universe.contains(v) {
                universe.push(v.clone());
            }
        }
        let mut counts = [0i64; 2];
        for (count, q) in counts.iter_mut().zip(queries) {
            let term = substitute(&q.term, &self.symbols);
            // A bound variable also holds what the term itself spells: a row of a VALUES list.
            let mut universe = universe.clone();
            constants(&term, &mut universe);
            let db = Db::new(tables.clone(), universe, q.widths.clone());
            let mut env: Env = HashMap::from([(OUT_VAR_ID, self.out.clone())]);
            *count = db.count(&term, &mut env)?;
        }
        Ok(counts)
    }
}
