// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! A value keeps its SQL type: integer and decimal division are different functions, `2` and
//! `2.0` (and `2.0` and `2.00`, or two opaque values) are different values though `=` calls them
//! equal, constants are compared exactly, `TRUE` is not `1`, and strings are not ordered by bytes. Each pair marked
//! "not equivalent" was proved before.

mod support;

use serde_json::Value;
use sqleq::solver::ir::TranslateError;
use sqleq::solver::prove::Verdict;
use support::*;

/// `t(id INTEGER, a <ty>)`.
fn t_with(ty: &str) -> Vec<Value> {
    vec![table("t", &["INTEGER", ty], &[true, true], &[])]
}

fn select_where(target: Vec<Value>, cond: Value) -> Value {
    project(filter(scan(0), cond), target)
}

fn a(ty: &str) -> Value {
    col(1, ty)
}

#[test]
fn integer_and_decimal_division_are_different_functions() {
    // t = {(1, 2), (2, 3)}: 3 / 2.0 = 1.5 > 1, but 3 / 2 = 1.
    let over = |divisor: Value, ty: &str| {
        let cond = pred(">", vec![call("/", ty, vec![a("INTEGER"), divisor]), lit("1", "INTEGER")]);
        distinct(select_where(vec![col(0, "INTEGER")], cond), &["INTEGER"])
    };
    let v = pair(t_with("INTEGER"), over(lit("2.0", "REAL"), "REAL"), over(lit("2", "INTEGER"), "INTEGER"));
    assert!(!proved(&v), "{v:?}");
}

#[test]
fn avg_is_not_integer_division() {
    // t = {(1, 1), (2, 2)}: avg is 1.5, sum / count is 1.
    let avg = group(project(scan(0), vec![a("INTEGER")]), vec![], vec![agg("AVG", "INTEGER", vec![col(0, "INTEGER")])]);
    let sum_count = project(
        group(
            project(scan(0), vec![a("INTEGER"), a("INTEGER")]),
            vec![],
            vec![agg("SUM", "INTEGER", vec![col(0, "INTEGER")]), agg("COUNT", "INTEGER", vec![col(1, "INTEGER")])],
        ),
        vec![call("/", "INTEGER", vec![col(0, "INTEGER"), col(1, "INTEGER")])],
    );
    let v = pair(t_with("INTEGER"), distinct(avg, &["INTEGER"]), distinct(sum_count, &["INTEGER"]));
    assert!(!proved(&v), "{v:?}");
}

#[test]
fn an_equality_with_a_decimal_does_not_make_an_integer_one() {
    // t = {(1, 2)}: `a = 2.0` holds, but `a` is still the integer 2.
    let eq_two = || pred("=", vec![a("INTEGER"), lit("2.0", "REAL")]);
    let v = pair(
        t_with("INTEGER"),
        select_where(vec![call("/", "INTEGER", vec![a("INTEGER"), lit("3", "INTEGER")])], eq_two()),
        select_where(vec![call("/", "REAL", vec![lit("2.0", "REAL"), lit("3", "INTEGER")])], eq_two()),
    );
    assert!(!proved(&v), "{v:?}");
    // The same through a cast, whose output type matches: '2' against '2.0'.
    for text in [|x: Value| cast("VARCHAR", x), |x: Value| call("QCAST0", "VARCHAR", vec![x])] {
        let v = pair(t_with("INTEGER"), select_where(vec![text(a("INTEGER"))], eq_two()), select_where(vec![text(lit("2.0", "REAL"))], eq_two()));
        assert!(!proved(&v), "{v:?}");
    }
}

#[test]
fn an_equality_between_decimals_does_not_make_them_one_value() {
    // `numeric` keeps its scale: on a = 2.00, `a = 2.0` holds, and `CAST(a AS TEXT)` is '2.00'.
    let eq_two = || pred("=", vec![a("REAL"), lit("2.0", "REAL")]);
    let v = pair(
        t_with("REAL"),
        select_where(vec![cast("VARCHAR", a("REAL"))], eq_two()),
        select_where(vec![cast("VARCHAR", lit("2.0", "REAL"))], eq_two()),
    );
    assert!(!proved(&v), "{v:?}");
    // Nor two columns: a = 2.0, b = 2.00.
    let schemas = vec![table("t", &["INTEGER", "REAL", "REAL"], &[true, true, true], &[])];
    let a_eq_b = || pred("=", vec![col(1, "REAL"), col(2, "REAL")]);
    let v = pair(
        schemas,
        select_where(vec![cast("VARCHAR", col(1, "REAL"))], a_eq_b()),
        select_where(vec![cast("VARCHAR", col(2, "REAL"))], a_eq_b()),
    );
    assert!(!proved(&v), "{v:?}");
}

#[test]
fn an_equality_between_opaque_values_does_not_make_them_one_value() {
    // VARBINARY stands for types whose `=` is not identity: `double precision` (`0 = -0`, and
    // `CAST(-0 AS TEXT)` is '-0'), and arrays, which compare elements with the element type's `=`
    // (`'{2.0}' = '{2.00}'`). So `a = b` must not let one stand for the other inside a cast.
    let schemas = vec![table("t", &["INTEGER", "VARBINARY", "VARBINARY"], &[true, true, true], &[])];
    let a_eq_b = || pred("=", vec![col(1, "VARBINARY"), col(2, "VARBINARY")]);
    for text in [|x: Value| cast("VARCHAR", x), |x: Value| call("QCAST0", "VARCHAR", vec![x])] {
        let v = pair(
            schemas.clone(),
            select_where(vec![text(col(1, "VARBINARY"))], a_eq_b()),
            select_where(vec![text(col(2, "VARBINARY"))], a_eq_b()),
        );
        assert!(!proved(&v), "{v:?}");
    }
    // The comparison itself still commutes.
    let ids = |x: u32, y: u32| select_where(vec![col(0, "INTEGER")], pred("=", vec![col(x, "VARBINARY"), col(y, "VARBINARY")]));
    assert!(proved(&pair(schemas, ids(1, 2), ids(2, 1))));
}

#[test]
fn numeric_equality_still_compares_values() {
    // `a = 2.0` and `a = 2.00` are one filter, and so are `a = 2` and `a = 2.0` on a decimal.
    let ids = |rhs: Value| select_where(vec![col(0, "INTEGER")], pred("=", vec![a("REAL"), rhs]));
    assert!(proved(&pair(t_with("REAL"), ids(lit("2.0", "REAL")), ids(lit("2.00", "REAL")))));
    assert!(proved(&pair(t_with("REAL"), ids(lit("2", "INTEGER")), ids(lit("2.0", "REAL")))));
    assert!(!proved(&pair(t_with("REAL"), ids(lit("2.0", "REAL")), ids(lit("2.5", "REAL")))));
    // And an equality commutes.
    let schemas = vec![table("t", &["INTEGER", "REAL", "REAL"], &[true, true, true], &[])];
    let eq = |x: u32, y: u32| select_where(vec![col(0, "INTEGER")], pred("=", vec![col(x, "REAL"), col(y, "REAL")]));
    assert!(proved(&pair(schemas, eq(1, 2), eq(2, 1))));
}

#[test]
fn a_numeric_times_zero_is_not_zero() {
    // `numeric` has NaN and ±Infinity, and `NaN * 0` is NaN (issue #234). On t = {(1, 'NaN')},
    // `a * 0 = 0` drops the row and `a IS NOT NULL` keeps it.
    let ids = |cond: Value| select_where(vec![col(0, "INTEGER")], cond);
    let times = |x: Value, y: Value| call("*", "REAL", vec![x, y]);
    let zero = || lit("0", "INTEGER");
    let not_null = |ty: &str| pred("IS NOT NULL", vec![a(ty)]);
    let v = pair(t_with("REAL"), ids(pred("=", vec![times(a("REAL"), zero()), zero()])), ids(not_null("REAL")));
    assert!(!proved(&v), "{v:?}");
    // The zero need not be written in the product: `n = 0` puts it there. t = {(1, 0, 'NaN')}.
    let schemas = || vec![table("t", &["INTEGER", "INTEGER", "REAL"], &[true, true, true], &[])];
    let n_is_zero = || pred("=", vec![col(1, "INTEGER"), zero()]);
    let lhs = pred("AND", vec![n_is_zero(), pred("=", vec![times(col(2, "REAL"), col(1, "INTEGER")), zero()])]);
    let rhs = pred("AND", vec![n_is_zero(), pred("IS NOT NULL", vec![col(2, "REAL")])]);
    let v = pair(schemas(), ids(lhs), ids(rhs));
    assert!(!proved(&v), "{v:?}");
    // Nor one a guard selects: `a * CASE WHEN p THEN 1 ELSE 0 END` is NaN where p is false.
    let schemas = || vec![table("t", &["INTEGER", "BOOLEAN", "REAL"], &[true, false, true], &[])];
    let one_or_zero = call("CASE", "INTEGER", vec![col(1, "BOOLEAN"), lit("1", "INTEGER"), zero()]);
    let lhs = pred("=", vec![times(col(2, "REAL"), one_or_zero), zero()]);
    let rhs = pred("AND", vec![pred("NOT", vec![col(1, "BOOLEAN")]), pred("IS NOT NULL", vec![col(2, "REAL")])]);
    let v = pair(schemas(), ids(lhs), ids(rhs));
    assert!(!proved(&v), "{v:?}");
    // An integer has neither, so its product with zero is zero.
    let int_times = call("*", "INTEGER", vec![a("INTEGER"), zero()]);
    let v = pair(t_with("INTEGER"), ids(pred("=", vec![int_times, zero()])), ids(not_null("INTEGER")));
    assert!(proved(&v), "{v:?}");
    // And one product is still itself, whatever its type, in either order of its operands: a
    // product commutes at NaN too.
    let product = |x: Value, y: Value| ids(pred(">", vec![times(x, y), zero()]));
    let two = || lit("2", "INTEGER");
    assert!(proved(&pair(t_with("REAL"), product(a("REAL"), two()), product(a("REAL"), two()))));
    assert!(proved(&pair(t_with("REAL"), product(a("REAL"), two()), product(two(), a("REAL")))));
    let schemas = vec![table("t", &["INTEGER", "REAL", "REAL"], &[true, true, true], &[])];
    assert!(proved(&pair(schemas, product(col(1, "REAL"), col(2, "REAL")), product(col(2, "REAL"), col(1, "REAL")))));
}

#[test]
fn an_integer_and_a_decimal_constant_are_different_values() {
    // t = {(1, 2)}: '1.0' against '1'.
    let text_of = |x: Value| distinct(project(scan(0), vec![cast("VARCHAR", x)]), &["VARCHAR"]);
    let v = pair(t_with("INTEGER"), text_of(lit("1.0", "REAL")), text_of(lit("1", "INTEGER")));
    assert!(!proved(&v), "{v:?}");
    // And '1.0' against '1.00'.
    let v = pair(t_with("INTEGER"), text_of(lit("1.0", "REAL")), text_of(lit("1.00", "REAL")));
    assert!(!proved(&v), "{v:?}");
    // The same decimal spelled two ways is one value.
    assert!(proved(&pair(t_with("INTEGER"), text_of(lit("1.50", "REAL")), text_of(lit("01.50", "REAL")))));
}

#[test]
fn a_literal_that_is_not_its_types_value_is_refused() {
    // `2e0`, `1e-5` and `9223372036854775808` are not `bigint` literals (Postgres reads them as
    // numeric), so typed INTEGER they denote no INTEGER constant; read through a float they were
    // 2, 0 and i64::MAX.
    for text in ["2e0", "1e-5", "9223372036854775808"] {
        let v = pair(
            t_with("INTEGER"),
            project(scan(0), vec![call("/", "INTEGER", vec![a("INTEGER"), lit(text, "INTEGER")])]),
            project(scan(0), vec![call("/", "INTEGER", vec![a("INTEGER"), lit("2", "INTEGER")])]),
        );
        assert_eq!(v, Verdict::Refused(TranslateError::Literal("INTEGER".into())), "{text}");
    }
}

#[test]
fn constants_are_compared_exactly() {
    // 2^53 + 1 is not 2^53, and numeric 0.10000000000000001 is greater than 0.1, though each pair
    // is one double.
    let ids = |cond: Value| select_where(vec![col(0, "INTEGER")], cond);
    let all = project(scan(0), vec![col(0, "INTEGER")]);
    let eq = pred("=", vec![lit("9007199254740993", "INTEGER"), lit("9007199254740992", "INTEGER")]);
    assert!(!proved(&pair(t_with("INTEGER"), ids(eq), all)));
    let gt = pred(">", vec![lit("0.10000000000000001", "REAL"), lit("0.1", "REAL")]);
    assert!(!proved(&pair(t_with("REAL"), ids(gt), ids(lit("FALSE", "BOOLEAN")))));
}

#[test]
fn true_is_not_the_integer_one() {
    let select = |x: Value| project(scan(0), vec![x]);
    let v = pair(t_with("INTEGER"), select(lit("TRUE", "BOOLEAN")), select(lit("1", "INTEGER")));
    assert!(!proved(&v), "{v:?}");
    let v = pair(
        t_with("INTEGER"),
        distinct(select(lit("TRUE", "BOOLEAN")), &["BOOLEAN"]),
        distinct(select(lit("1", "INTEGER")), &["INTEGER"]),
    );
    assert!(!proved(&v), "{v:?}");
    // Nor as an argument: `to_json(TRUE)` is 'true' and `to_json(1)` is '1'.
    let to_json = |x: Value| select(call("TO_JSON", "VARBINARY", vec![x]));
    let v = pair(t_with("INTEGER"), to_json(lit("TRUE", "BOOLEAN")), to_json(lit("1", "INTEGER")));
    assert!(!proved(&v), "{v:?}");
}

#[test]
fn strings_are_not_ordered_by_bytes() {
    // Under en_US.utf8, 'B' < 'a' is false; only the C collation orders by bytes.
    let ids = |cond: Value| select_where(vec![col(0, "INTEGER")], cond);
    let s = || a("VARCHAR");
    let is_b = || pred("=", vec![s(), lit("B", "VARCHAR")]);
    let v = pair(t_with("VARCHAR"), ids(pred("AND", vec![is_b(), pred("<", vec![s(), lit("a", "VARCHAR")])])), ids(is_b()));
    assert!(!proved(&v), "{v:?}");
    let v = pair(t_with("VARCHAR"), ids(pred("<", vec![lit("a", "VARCHAR"), lit("B", "VARCHAR")])), ids(lit("FALSE", "BOOLEAN")));
    assert!(!proved(&v), "{v:?}");
    // The same order comparison on both sides still matches.
    let lt = || pred("<", vec![s(), lit("a", "VARCHAR")]);
    assert!(proved(&pair(t_with("VARCHAR"), ids(pred("AND", vec![is_b(), lt()])), ids(pred("AND", vec![lt(), is_b()])))));
}

/// `SELECT id FROM t WHERE <op>(a, <rest>) IS NULL` against `SELECT id FROM t WHERE a IS NULL`,
/// over `t(id INTEGER, a <ty>)`: whether `op` over an `a` of that type is NULL exactly when `a` is.
fn null_exactly_when_its_argument_is(op: &str, ty: &str, rest: Vec<Value>) -> bool {
    let mut operand = vec![a(ty)];
    operand.extend(rest);
    let ids = |x: Value| select_where(vec![col(0, "INTEGER")], pred("IS NULL", vec![x]));
    proved(&pair(t_with(ty), ids(call(op, "VARBINARY", operand)), ids(a(ty))))
}

#[test]
fn a_function_is_null_only_on_null_over_the_types_it_is_such_a_function_for() {
    // #321. `upper` of a range is its upper bound, NULL for `[1,)` and for an empty range, and a
    // range is a VARBINARY like every other opaque value. Of a string it is never NULL.
    for op in ["UPPER", "LOWER"] {
        assert!(null_exactly_when_its_argument_is(op, "VARCHAR", vec![]), "{op} of a string");
        assert!(!null_exactly_when_its_argument_is(op, "VARBINARY", vec![]), "{op} of an opaque value");
    }
    // `to_char` of an infinite timestamp is NULL, and of any timestamp with an empty format.
    let format = || vec![lit("YYYY", "VARCHAR")];
    for ty in ["INTEGER", "REAL"] {
        assert!(null_exactly_when_its_argument_is("TO_CHAR", ty, format()), "TO_CHAR of a {ty}");
    }
    for ty in ["TIMESTAMP", "DATE", "INTERVAL", "VARBINARY"] {
        assert!(!null_exactly_when_its_argument_is("TO_CHAR", ty, format()), "TO_CHAR of a {ty}");
    }
    // `substring(s, 'x')` is the pattern form, NULL where nothing matches. The frontend lowers the
    // positional form under this name, and refuses a position that is not an integer.
    let positions = vec![lit("1", "INTEGER"), lit("2", "INTEGER")];
    assert!(null_exactly_when_its_argument_is("SUBSTRING", "VARCHAR", positions));
    assert!(!null_exactly_when_its_argument_is("SUBSTRING", "VARCHAR", vec![lit("x", "VARCHAR")]));
    // The rest of the list is such a function over every type Postgres has it for.
    assert!(null_exactly_when_its_argument_is("ABS", "INTEGER", vec![]));
    assert!(null_exactly_when_its_argument_is("CARDINALITY", "VARBINARY", vec![]));
}
