// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Finding each backend binary, and noticing when one was built from older sources.
//!
//! Every `discover_*` returns an absolute path: each case runs in its own working directory, where
//! a relative `--frontend target/debug/...` names nothing. An override or variable that names a
//! missing or non-executable file is an error, never a silent fallback to another binary.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::check::util::{abspath, is_exe, newest, which};

/// This repository's root, where the crate's manifest is: when this binary was built in a checkout
/// of it, which a file the published crate leaves out marks. A build of the published crate (`cargo
/// install sqleq`) has no repository; the directory its manifest was in is cargo's, and nothing here
/// looks there.
pub fn repo() -> Option<&'static Path> {
    static REPO: OnceLock<Option<PathBuf>> = OnceLock::new();
    REPO.get_or_init(|| {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = here.canonicalize().unwrap_or_else(|_| crate::check::util::normalize(here));
        root.join("lean").join("lakefile.toml").is_file().then_some(root)
    })
    .as_deref()
}

fn target_builds(name: &str) -> Vec<PathBuf> {
    let Some(r) = repo() else { return Vec::new() };
    ["release", "debug"].iter().map(|p| r.join("target").join(p).join(name)).collect()
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// An explicit choice -- a flag, then a variable -- that must name an executable.
fn explicit(name: &str, flag: Option<&str>, var: &str) -> Result<Option<String>, String> {
    let env = std::env::var(var).ok().filter(|v| !v.is_empty());
    match flag.map(str::to_string).filter(|v| !v.is_empty()).or(env) {
        Some(c) if is_exe(Path::new(&c)) => Ok(Some(path_str(&abspath(Path::new(&c))))),
        Some(c) => Err(format!("error: {name} not found or not executable at: {c}")),
        None => Ok(None),
    }
}

/// `--bin-dir`: this binary out of one directory, or an error -- never a fallback to another one,
/// since a run pointed at a directory means every binary in it and no other.
fn in_bin_dir(bin_dir: Option<&str>, name: &str) -> Result<Option<String>, String> {
    let Some(d) = bin_dir else { return Ok(None) };
    let p = Path::new(d).join(name);
    if is_exe(&p) {
        Ok(Some(path_str(&abspath(&p))))
    } else {
        Err(format!("error: no executable {name} in --bin-dir {d}"))
    }
}

/// The flag, then `--bin-dir`, then the variable: the choices a person made, in that order.
fn chosen(name: &str, flag: Option<&str>, bin_dir: Option<&str>, var: &str) -> Result<Option<String>, String> {
    if let Some(p) = explicit(name, flag, "")? {
        return Ok(Some(p));
    }
    if let Some(p) = in_bin_dir(bin_dir, name)? {
        return Ok(Some(p));
    }
    explicit(name, None, var)
}

/// sqleq-frontend: explicit override -> `--bin-dir` -> `$SQLEQ_FRONTEND` -> PATH -> this repo's own
/// build (the newest of release and debug).
pub fn discover_frontend(flag: Option<&str>, bin_dir: Option<&str>) -> Result<String, String> {
    if let Some(p) = chosen("sqleq-frontend", flag, bin_dir, "SQLEQ_FRONTEND")? {
        return Ok(p);
    }
    if let Some(p) = which("sqleq-frontend") {
        return Ok(path_str(&abspath(&p)));
    }
    if let Some(p) = newest(&target_builds("sqleq-frontend")) {
        return Ok(path_str(&p));
    }
    Err("error: could not find 'sqleq-frontend'. Build it with `cargo build --release`, put it on PATH, \
         or pass --frontend/$SQLEQ_FRONTEND."
        .to_string())
}

/// qed-prover: explicit override -> `$QED_PROVER` -> PATH -> the newest Nix-wrapped prover (it
/// carries z3 + cvc5 on its own PATH), useful when not inside the dev shell.
pub fn discover_prover(flag: Option<&str>) -> Result<String, String> {
    if let Some(p) = explicit("qed-prover", flag, "QED_PROVER")? {
        return Ok(p);
    }
    if let Some(p) = which("qed-prover") {
        return Ok(path_str(&abspath(&p)));
    }
    let store: Vec<PathBuf> = std::fs::read_dir("/nix/store")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("-qed-prover"))
        .map(|e| e.path().join("bin").join("qed-prover"))
        .collect();
    if let Some(p) = newest(&store) {
        return Ok(path_str(&p));
    }
    Err("error: could not find 'qed-prover'. Enter the QED Nix shell, or pass --prover/$QED_PROVER.".to_string())
}

/// sqleq-fuzz: explicit override -> `--bin-dir` -> `$SQLEQ_FUZZ` -> PATH -> this repo's own build.
pub fn discover_fuzz(flag: Option<&str>, bin_dir: Option<&str>) -> Result<String, String> {
    if let Some(p) = chosen("sqleq-fuzz", flag, bin_dir, "SQLEQ_FUZZ")? {
        return Ok(p);
    }
    if let Some(p) = which("sqleq-fuzz").or_else(|| newest(&target_builds("sqleq-fuzz"))) {
        return Ok(path_str(&abspath(&p)));
    }
    Err("error: could not find 'sqleq-fuzz'. Build it with `cargo build --release --features fuzz`, put it \
         on PATH, or pass --fuzz-bin/$SQLEQ_FUZZ."
        .to_string())
}

/// sqleq-lean: explicit override -> `--bin-dir` -> `$SQLEQ_LEAN` -> this repo's release, then debug,
/// build. The first that exists wins, resolved through symlinks.
pub fn discover_lean(flag: Option<&str>, bin_dir: Option<&str>) -> Result<String, String> {
    if flag.is_none_or(str::is_empty) {
        if let Some(p) = in_bin_dir(bin_dir, "sqleq-lean")? {
            return Ok(p);
        }
    }
    let env = std::env::var("SQLEQ_LEAN").ok();
    let builds = target_builds("sqleq-lean");
    let cands = [flag.map(str::to_string), env, Some(path_str(&builds[0])), Some(path_str(&builds[1]))];
    for c in cands.into_iter().flatten().filter(|c| !c.is_empty()) {
        let p = Path::new(&c);
        if is_exe(p) {
            return Ok(path_str(&p.canonicalize().unwrap_or_else(|_| abspath(p))));
        }
    }
    Err("error: --lean needs the sqleq-lean binary: `cargo build --release --features lean` (it also needs \
         a Lean toolchain on PATH), or pass --lean-bin / set $SQLEQ_LEAN."
        .to_string())
}

/// How to run the SQLSolver axis's driver: the command up to its positional arguments, where to
/// run it, and with what environment laid over ours. Both implementations take the same
/// `<jobs> <results> --timeout-ms=N` and write the same rows, so everything after the command is
/// shared.
#[derive(Clone, Debug)]
pub struct SsDriver {
    /// `sqleq-solver` or `jvm`.
    pub imp: String,
    pub cmd: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    /// What the header line names.
    pub location: String,
}

/// sqleq-solver: explicit override -> `$SQLEQ_SOLVER_BIN` -> PATH -> this repo's own build. No
/// JDK, no fork tree and no library path: the build compiles Z3 from source and links it in
/// statically.
pub fn discover_sqleq_solver(flag: Option<&str>, bin_dir: Option<&str>) -> Result<SsDriver, String> {
    let found = match chosen("sqleq-solver", flag, bin_dir, "SQLEQ_SOLVER_BIN")? {
        Some(p) => p,
        None => match which("sqleq-solver").or_else(|| newest(&target_builds("sqleq-solver"))) {
            Some(p) => path_str(&abspath(&p)),
            None => {
                return Err("error: could not find 'sqleq-solver'. Build it with `cargo build --release \
                            --features solver` (its first build compiles Z3, which needs cmake 3.26 \
                            or newer and a C++20 compiler whose standard library has <format>, such \
                            as GCC 13 or newer), \
                            put it on PATH, or pass --sqleq-solver-bin/$SQLEQ_SOLVER_BIN."
                    .to_string())
            }
        },
    };
    Ok(SsDriver {
        imp: "sqleq-solver".into(),
        cmd: vec![found.clone()],
        cwd: repo().map_or_else(std::env::temp_dir, Path::to_path_buf),
        env: Vec::new(),
        location: found,
    })
}

/// How to run the cvc5 axis's driver, `sqleq-cvc5`: the binary, and the arguments every run of it
/// gets -- the semantics and any further cvc5 option -- which the header line names with it.
#[derive(Clone, Debug)]
pub struct Cvc5Driver {
    pub bin: String,
    pub semantics: String,
    /// `--cvc5-opt NAME=VALUE`, each passed on as `--opt=NAME=VALUE`.
    pub options: Vec<String>,
    /// `--cvc5-mem-gib`: the address space each sqleq-cvc5 process is capped at, if any.
    pub mem_bytes: Option<u64>,
    /// The cvc5-bounded axis's driver: the most rows a table holds (`--bound`).
    pub bound: Option<u32>,
}

impl Cvc5Driver {
    /// The command up to the driver's positional arguments.
    pub fn cmd(&self) -> Vec<String> {
        let mut cmd = vec![self.bin.clone(), format!("--semantics={}", self.semantics)];
        cmd.extend(self.bound.map(|n| format!("--bound={n}")));
        cmd.extend(self.options.iter().map(|o| format!("--opt={o}")));
        cmd
    }

    /// Whether the driver encodes under set semantics, whose answers claim and refute nothing.
    pub fn sets(&self) -> bool {
        self.semantics == "sets"
    }

    /// What the header line and the report call this configuration: `sqleq-cvc5 (bags)`, with the
    /// bound and the options when there are any.
    pub fn describe(&self) -> String {
        self.describe_with(self.bound.map(|n| format!("at most {} a table", rows(n))))
    }

    /// [`Self::describe`] before a run under `--expect pinned`, which asks a pair at the bound its
    /// `cvc5-bound:` line names, and at the driver's only where the pair names none.
    pub fn describe_pinned(&self) -> String {
        self.describe_with(self.bound.map(|n| format!("a pin's cvc5-bound, else at most {} a table", rows(n))))
    }

    /// [`Self::describe`] for a run that asked its cases at the bounds `bounds` counts. One bound
    /// reads as `describe` does; several are each named with how many cases were asked at it,
    /// `sqleq-cvc5 (bags, at most 1 row a table for 2 cases, 3 rows for 695)`.
    pub fn describe_at(&self, bounds: &std::collections::BTreeMap<u32, usize>) -> String {
        if bounds.len() <= 1 {
            let bound = bounds.keys().next().copied().or(self.bound);
            return Cvc5Driver { bound, ..self.clone() }.describe();
        }
        let each: Vec<String> = bounds
            .iter()
            .enumerate()
            .map(|(i, (n, k))| match i {
                0 => format!("at most {} a table for {k} case{}", rows(*n), if *k == 1 { "" } else { "s" }),
                _ => format!("{} for {k}", rows(*n)),
            })
            .collect();
        self.describe_with(Some(each.join(", ")))
    }

    fn describe_with(&self, bound: Option<String>) -> String {
        let mut what = vec![self.semantics.clone()];
        what.extend(bound);
        what.extend((!self.options.is_empty()).then(|| self.options.join(" ")));
        format!("sqleq-cvc5 ({})", what.join(", "))
    }
}

fn rows(n: u32) -> String {
    format!("{n} row{}", if n == 1 { "" } else { "s" })
}

/// Whether a run that did not name cvc5 has a sqleq-cvc5 to ask: where [`discover_cvc5`] would find
/// one, or `None` where it would not. `--portfolio` asks cvc5 when it is there, and the cvc5 axes
/// build from a checkout only, so a build without them is no error. A choice that names a missing
/// file is one all the same (`--cvc5-bin`, `$SQLEQ_CVC5_BIN`); a `--bin-dir` that holds no
/// sqleq-cvc5 is a directory without one, and nothing outside it is asked in its place.
pub fn find_cvc5(flag: Option<&str>, bin_dir: Option<&str>) -> Result<Option<String>, String> {
    if let Some(p) = explicit("sqleq-cvc5", flag, "")? {
        return Ok(Some(p));
    }
    if let Some(d) = bin_dir {
        let p = Path::new(d).join("sqleq-cvc5");
        return Ok(is_exe(&p).then(|| path_str(&abspath(&p))));
    }
    if let Some(p) = explicit("sqleq-cvc5", None, "SQLEQ_CVC5_BIN")? {
        return Ok(Some(p));
    }
    Ok(which("sqleq-cvc5").or_else(|| newest(&target_builds("sqleq-cvc5"))).map(|p| path_str(&abspath(&p))))
}

/// sqleq-cvc5: explicit override -> `--bin-dir` -> `$SQLEQ_CVC5_BIN` -> PATH -> this repo's own
/// build. The binary carries the cvc5 library it was built against in its rpath (see
/// `build.rs`), so no library path is set here. Each `--cvc5-opt` must be `NAME=VALUE`.
pub fn discover_cvc5(flag: Option<&str>, bin_dir: Option<&str>, semantics: &str, options: &[String]) -> Result<Cvc5Driver, String> {
    let bin = match chosen("sqleq-cvc5", flag, bin_dir, "SQLEQ_CVC5_BIN")? {
        Some(p) => p,
        None => match which("sqleq-cvc5").or_else(|| newest(&target_builds("sqleq-cvc5"))) {
            Some(p) => path_str(&abspath(&p)),
            None => {
                return Err("error: could not find 'sqleq-cvc5'. Build it with `CVC5_LIB_DIR=<cvc5>/lib cargo build \
                            --release --features cvc5` (it links the cvc5 library that directory holds, see \
                            docs/CVC5.md), put it on PATH, or pass --cvc5-bin/$SQLEQ_CVC5_BIN."
                    .to_string())
            }
        },
    };
    if let Some(bad) = options.iter().find(|o| !o.contains('=') || o.starts_with('=')) {
        return Err(format!("error: --cvc5-opt takes NAME=VALUE, not `{bad}`"));
    }
    Ok(Cvc5Driver { bin, semantics: semantics.to_string(), options: options.to_vec(), mem_bytes: None, bound: None })
}

/// The JVM driver (`tools/sqlsolver/IrDriver.java`) over the de-Calcited fork: the original
/// SQLSolver, kept as a cross-check of sqleq-solver.
pub fn discover_sqlsolver_jvm(tree_flag: Option<&str>) -> Result<SsDriver, String> {
    let (cp, tree) = discover_sqlsolver(tree_flag)?;
    let lib = path_str(&tree.join("lib"));
    Ok(SsDriver {
        imp: "jvm".into(),
        cmd: vec!["java".into(), format!("-Djava.library.path={lib}"), "-cp".into(), cp, "IrDriver".into()],
        cwd: tree.clone(),
        env: vec![("LD_LIBRARY_PATH".into(), lib)],
        location: path_str(&tree),
    })
}

/// Resolve the fork as (classpath, working directory).
///
/// Override -> `$SQLEQ_SQLSOLVER`, and one of the two must say where: a default that resolves on
/// one machine only fails as "no classes there" rather than as "you did not say where". There is
/// no jar to run: the fork is compiled with javac into `build/classes-javac` and driven against
/// `$SQLEQ_SQLSOLVER_DEPS`, the pristine fat jar exploded with `org/apache/calcite` removed, which
/// is also what keeps the Calcite removal honest -- a surviving reference could not resolve.
///
/// The working directory is not incidental. `sqlsolver.properties` and `sqlsolver_data/` are read
/// relative to the tree root, and the Z3 bindings are loaded from `lib/`, which needs both
/// `-Djava.library.path` and `LD_LIBRARY_PATH`: one for the JVM's own lookup and one for the
/// dependent `.so` the first one pulls in.
pub fn discover_sqlsolver(tree_flag: Option<&str>) -> Result<(String, PathBuf), String> {
    let root = tree_flag
        .map(str::to_string)
        .or_else(|| std::env::var("SQLEQ_SQLSOLVER").ok())
        .filter(|r| !r.is_empty())
        .ok_or("error: --sqlsolver-jvm needs the fork's location: pass --sqlsolver-tree DIR or set $SQLEQ_SQLSOLVER.")?;
    let tree = PathBuf::from(root);
    let classes = tree.join("build").join("classes-javac");
    if !classes.is_dir() {
        return Err(format!(
            "error: no SQLSolver fork classes at {}.\n       Build the fork, or point --sqlsolver-tree / \
             $SQLEQ_SQLSOLVER at a tree that has them.",
            classes.display()
        ));
    }
    let deps = std::env::var("SQLEQ_SQLSOLVER_DEPS").ok().filter(|d| !d.is_empty()).ok_or(
        "error: set $SQLEQ_SQLSOLVER_DEPS to the exploded fat jar; the fork's classpath is not derivable from the tree.",
    )?;
    if !Path::new(&deps).is_dir() {
        return Err(format!("error: no dependency directory at {deps}; set $SQLEQ_SQLSOLVER_DEPS to the exploded jar."));
    }
    if which("javac").is_none() || which("java").is_none() {
        return Err("error: --sqlsolver-jvm needs a JDK on PATH (javac and java).".to_string());
    }
    let cp = format!("{deps}:{}", classes.display());
    let driver = compile_driver(&cp)?;
    Ok((format!("{cp}:{}", driver.display()), tree))
}

/// Rebuild the bridge driver when its sources are newer than its class, so a stale translator can
/// never be paired with fresh jobs.
///
/// Staleness is keyed on the newest of `IrDriver.java` and `IrToRel.java` rather than on the entry
/// point alone: `IrToRel` is the file that imports one Calcite or the other, so it is the one that
/// actually differs between the pristine tree and the de-Calcited fork -- which is also why the
/// output directory is `out-fork/` and is not shared with `out/`.
fn compile_driver(cp: &str) -> Result<PathBuf, String> {
    let Some(repo) = repo() else {
        return Err("error: --sqlsolver-jvm compiles the bridge in tools/sqlsolver/, so it runs only from a \
                    checkout of the sqleq repository"
            .to_string());
    };
    let dir = repo.join("tools").join("sqlsolver");
    let srcs: Vec<PathBuf> = ["IrDriver", "IrToRel"].iter().map(|n| dir.join(format!("{n}.java"))).collect();
    let missing: Vec<String> = srcs.iter().filter(|f| !f.is_file()).map(|f| path_str(f)).collect();
    if !missing.is_empty() {
        return Err(format!("error: the bridge sources are missing: {}", missing.join(", ")));
    }
    let out = dir.join("out-fork");
    let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let newest_src = srcs.iter().filter_map(|s| mtime(s)).max();
    if let (Some(cls), Some(src)) = (mtime(&out.join("IrDriver.class")), newest_src) {
        if cls >= src {
            return Ok(out);
        }
    }
    std::fs::create_dir_all(&out).map_err(|e| format!("error: {}: {e}", out.display()))?;
    let mut argv: Vec<String> =
        ["javac", "--release", "17", "-proc:none", "-cp", cp, "-d"].iter().map(|s| s.to_string()).collect();
    argv.push(path_str(&out));
    argv.extend(srcs.iter().map(|s| path_str(s)));
    let r = crate::check::proc::run(&argv, None, &[], None);
    if r.rc != 0 {
        return Err(format!("error: cannot compile the bridge driver:\n{}", r.err.trim()));
    }
    Ok(out)
}

/// The files each binary is built from, for [`stale_build`]: the manifest and lockfile, and the
/// modules it reads. The frontend is the crate root's own files; each other binary is its `main`
/// and its component's directory, plus the IR reader for the two that read plans, and the build
/// script for the two that link a native library through it.
fn sources(binary_name: &str) -> Option<Vec<PathBuf>> {
    let r = repo()?;
    let src = r.join("src");
    let mut out = vec![r.join("Cargo.lock"), r.join("Cargo.toml")];
    let (component, reads_ir, build_script) = match binary_name {
        "sqleq-frontend" => {
            // Not the IR reader: the frontend writes IR, it does not read it.
            let rd = std::fs::read_dir(&src).ok()?;
            out.extend(
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x == "rs") && !p.ends_with("ir.rs")),
            );
            return Some(out);
        }
        "sqleq-fuzz" => ("fuzz", false, true),
        "sqleq-solver" => ("solver", true, false),
        "sqleq-lean" => ("lean", false, false),
        "sqleq-cvc5" => ("cvc5", true, true),
        _ => return None,
    };
    out.push(src.join("bin").join(format!("{binary_name}.rs")));
    rs_files(&src.join(component), &mut out);
    if reads_ir {
        out.push(src.join("ir.rs"));
    }
    if build_script {
        out.push(r.join("build.rs"));
    }
    Some(out)
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Why a binary built in this repo's `target/` is older than what it was built from, or `None`.
///
/// A pin blessed against a stale build records what an older tree said, and the next fresh build
/// reports it as a regression nobody made. Only binaries under this repo's `target/` are judged; one
/// from anywhere else has no sources here to compare with.
pub fn stale_build(binary: &str) -> Option<String> {
    let path = Path::new(binary).canonicalize().ok()?;
    let repo = repo()?;
    let target = repo.join("target").canonicalize().ok()?;
    path.strip_prefix(&target).ok()?;
    let srcs = sources(&path.file_name()?.to_string_lossy())?;
    let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let newest = srcs.iter().filter(|f| f.is_file()).max_by_key(|f| mtime(f))?;
    if mtime(newest)? > mtime(&path)? {
        let rel = newest.strip_prefix(repo).unwrap_or(newest);
        return Some(format!("{binary} is older than {}", rel.display()));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bounded_driver_names_every_bound_a_run_asked_at() {
        let d = Cvc5Driver { bin: "x".into(), semantics: "bags".into(), options: Vec::new(), mem_bytes: None, bound: Some(3) };
        assert_eq!(d.describe(), "sqleq-cvc5 (bags, at most 3 rows a table)");
        assert_eq!(d.describe_pinned(), "sqleq-cvc5 (bags, a pin's cvc5-bound, else at most 3 rows a table)");
        assert_eq!(d.describe_at(&[(1, 1)].into()), "sqleq-cvc5 (bags, at most 1 row a table)");
        assert_eq!(d.describe_at(&[(1, 2), (3, 695)].into()), "sqleq-cvc5 (bags, at most 1 row a table for 2 cases, 3 rows for 695)");
    }
}
