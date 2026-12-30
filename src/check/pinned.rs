// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Pinned mode: each axis's answer, reduced to the one word [`crate::check::suite::words`] lets a case
//! pin. A prover asked about a pair the frontend refused has nothing to say about it, and says
//! `no-plan` -- the refusal itself is the frontend axis's answer.

use std::collections::HashMap;
use std::path::Path;

use crate::check::case::{Case, ERROR, PANIC, PROVABLE, PROVABLE_UNORDERED, REFUSED, TIMEOUT, UNPROVABLE};
use crate::check::suite::{self, Header, Judgement};

fn qed_word(status: &str) -> &'static str {
    match status {
        PROVABLE | PROVABLE_UNORDERED => "proved",
        UNPROVABLE => "no-proof",
        PANIC => "panic",
        TIMEOUT => "timeout",
        ERROR => "error",
        _ => "error",
    }
}

/// axis -> (word, note) for every axis in `axes` that this run asked about the case.
///
/// A word that claims the pair equivalent ends in `-unordered` on a case whose two final orderings
/// the frontend does not show the same ([`Case::unordered`]): the frontend's own two here, the QED
/// prover's from its status, and each other prover's where its answer was bucketed. sqleq-fuzz
/// says its own.
pub fn observe(case: &Case, axes: &[&str]) -> HashMap<String, (String, String)> {
    let mut out = HashMap::new();
    let mut put = |axis: &str, word: &str, note: &str| {
        out.insert(axis.to_string(), (word.to_string(), note.to_string()));
    };
    if axes.contains(&"frontend") {
        if case.lowered {
            // `emit` claims nothing of the pair; `emit-reflexive` claims its two plans are one.
            // Under the gather rule both say which pair the plan is of: `emit-gather` claims
            // nothing either, and is no `emit`, which a reader takes for a plan of the pair with
            // `$N` bound alike.
            let word = match (case.trivial == Some(true), case.gathered()) {
                (true, _) => case.claim("emit-reflexive"),
                (false, true) => case.claim("emit"),
                (false, false) => "emit".to_string(),
            };
            put("frontend", &word, "");
        } else if case.status == REFUSED && case.reflexive {
            // Refused, but the two sides normalize to one query: settled all the same, and the
            // refusal's reason kept as the note.
            put("frontend", &case.claim("reflexive"), &case.message);
        } else if case.status == REFUSED {
            put("frontend", &format!("refuse:{}", case.refuse_kind), &case.message);
        } else if case.status == TIMEOUT {
            put("frontend", "timeout", &case.message);
        } else {
            put("frontend", "missing", &case.message);
        }
    }
    let no_plan = !case.lowered;
    if axes.contains(&"qed") {
        if no_plan {
            put("qed", "no-plan", "");
        } else if let Some(why) = &case.qed_unasked {
            put("qed", "no-plan", why);
        } else {
            let mut word = qed_word(&case.status).to_string();
            if word == "proved" {
                if case.trivial == Some(true) {
                    word = "proved-literal".to_string();
                }
                // The status says which of the two the proof is, as the case did when it was read.
                if case.status == PROVABLE_UNORDERED {
                    word += crate::check::case::UNORDERED;
                }
            }
            put("qed", &word, &case.message);
        }
    }
    if axes.contains(&"sqleq-solver") {
        if no_plan {
            put("sqleq-solver", "no-plan", "");
        } else {
            put("sqleq-solver", case.s_bucket.as_deref().unwrap_or(crate::check::axes::solver::MISSING), &case.s_note);
        }
    }
    for (axis, bounded) in [("cvc5", false), ("cvc5-bounded", true)] {
        if axes.contains(&axis) {
            if no_plan {
                put(axis, "no-plan", "");
            } else {
                let note = if bounded { &case.b_note } else { &case.c_note };
                put(axis, case.cvc5_bucket(bounded).unwrap_or(crate::check::axes::cvc5::MISSING), note);
            }
        }
    }
    if axes.contains(&"fuzz") {
        put("fuzz", case.f_verdict.as_deref().unwrap_or("missing"), &case.f_note);
    }
    if axes.contains(&"lean") {
        put("lean", case.l_verdict.as_deref().unwrap_or("missing"), &case.l_reason);
    }
    out
}

pub struct Pinned {
    pub case: usize,
    pub header: Header,
    pub lint: Vec<String>,
    pub judgements: Vec<Judgement>,
}

impl Pinned {
    pub fn passed(&self) -> bool {
        self.lint.is_empty() && self.judgements.iter().all(Judgement::passed)
    }
}

pub fn judge_cases(cases: &[Case], axes: &[&str]) -> Vec<Pinned> {
    cases
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let text = std::fs::read_to_string(&x.path).unwrap_or_default();
            let h = suite::parse_header(&text);
            let errs = suite::lint(&h);
            let judgements = if errs.is_empty() { suite::judge(&h, &observe(x, axes)) } else { Vec::new() };
            Pinned { case: i, header: h, lint: errs, judgements }
        })
        .collect()
}

/// Rewrite the `expect` lines of every lint-clean case; the names of the files changed. `bound` is
/// the run's `--cvc5-bound`, for a case whose header names none ([`Case::cvc5_bound`]).
pub fn bless(pinned: &[Pinned], cases: &[Case], bound: Option<u32>) -> Result<Vec<String>, String> {
    let mut changed = Vec::new();
    for p in pinned {
        if !p.lint.is_empty() {
            continue;
        }
        let x = &cases[p.case];
        let path = Path::new(&x.path);
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let new = suite::bless_text(&text, &p.header, &p.judgements, x.cvc5_bound.or(bound));
        if suite::write_if_changed(path, &new).map_err(|e| format!("{}: {e}", path.display()))? {
            changed.push(x.name.clone());
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Order, Unordered};

    const AXES: [&str; 6] = ["frontend", "qed", "sqleq-solver", "cvc5", "cvc5-bounded", "fuzz"];

    fn word(case: &Case, axis: &str) -> String {
        observe(case, &AXES).remove(axis).map(|(word, _)| word).unwrap_or_default()
    }

    /// A lowered case every prover proved.
    fn proved(order: Option<Order>, trivial: bool) -> Case {
        let mut c = Case::new("x", "x.sql");
        c.lowered = true;
        c.trivial = Some(trivial);
        c.order = order;
        // As `case::read_result` leaves the status, and each axis's `attach` its bucket.
        c.status = if c.unordered() { PROVABLE_UNORDERED.into() } else { PROVABLE.into() };
        let literal = if trivial { "proved-literal" } else { "proved" };
        c.s_bucket = Some(c.claim(literal));
        c.c_bucket = Some(c.claim(literal));
        c.b_bucket = Some(c.claim("proved-literal"));
        c
    }

    #[test]
    fn every_claim_on_an_unordered_case_says_so() {
        let unordered = Some(Order::Unordered(Unordered::Differs));
        let c = proved(unordered, false);
        assert_eq!(word(&c, "frontend"), "emit", "`emit` claims nothing of the pair");
        assert_eq!(word(&c, "qed"), "proved-unordered");
        assert_eq!(word(&c, "sqleq-solver"), "proved-unordered");
        assert_eq!(word(&c, "cvc5"), "proved-unordered");
        // Two plans that are one, of two queries that order their rows in two ways.
        let c = proved(unordered, true);
        assert_eq!(word(&c, "frontend"), "emit-reflexive-unordered");
        assert_eq!(word(&c, "qed"), "proved-literal-unordered");
        assert_eq!(word(&c, "sqleq-solver"), "proved-literal-unordered");
        assert_eq!(word(&c, "cvc5-bounded"), "proved-literal-unordered");
        // Refused, and one query but for the two orderings.
        let mut c = Case::new("x", "x.sql");
        (c.status, c.reflexive, c.order) = (REFUSED.into(), true, unordered);
        assert_eq!(word(&c, "frontend"), "reflexive-unordered");
        assert_eq!(word(&c, "qed"), "no-plan");
        // Every word is one the suite lets a case pin.
        for (trivial, axes) in [(false, &AXES[1..4]), (true, &AXES[..5])] {
            let c = proved(unordered, trivial);
            for axis in axes {
                assert!(suite::words(axis).contains(&word(&c, axis).as_str()), "{axis}: {}", word(&c, axis));
            }
        }
    }

    #[test]
    fn a_case_whose_order_is_shown_the_same_or_has_none_is_worded_as_before() {
        for order in [Some(Order::Same), None] {
            let c = proved(order, false);
            assert_eq!(word(&c, "frontend"), "emit");
            assert_eq!(word(&c, "qed"), "proved");
            assert_eq!(word(&c, "sqleq-solver"), "proved");
            let c = proved(order, true);
            assert_eq!(word(&c, "frontend"), "emit-reflexive");
            assert_eq!(word(&c, "qed"), "proved-literal");
            let mut c = Case::new("x", "x.sql");
            (c.status, c.reflexive, c.order) = (REFUSED.into(), true, order);
            assert_eq!(word(&c, "frontend"), "reflexive");
        }
    }

    #[test]
    fn what_is_no_claim_is_unchanged_on_an_unordered_case() {
        let mut c = proved(Some(Order::Unordered(Unordered::OneSide)), false);
        c.status = UNPROVABLE.into();
        c.s_bucket = Some("no-proof".into());
        c.f_verdict = Some("counterexample".into());
        assert_eq!(word(&c, "qed"), "no-proof");
        assert_eq!(word(&c, "sqleq-solver"), "no-proof");
        assert_eq!(word(&c, "fuzz"), "counterexample");
    }
}
