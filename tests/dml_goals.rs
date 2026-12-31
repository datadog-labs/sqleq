// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! A pair that asks more than one question lists each as a plan of its own, beside the plan of
//! them all, and a reader of the list reads it in full or refuses it.

use serde_json::{json, Value};
use sqleq::ir::{self, Input, TranslateError};

const DDL: &str = "CREATE TABLE t (id INT PRIMARY KEY, a INT, b INT NOT NULL);";

fn plan(pair: &str) -> Value {
    sqleq::lower_sql(&format!("{DDL}\n{pair}")).unwrap_or_else(|e| panic!("{pair} does not lower: {e}"))
}

/// The two `UPDATE … RETURNING` of the tests below: the same table left, since the second only
/// skips rows that already hold the value, and so not the same rows returned.
const GUARDED: &str = "UPDATE t SET a = 1 WHERE b = 2 RETURNING a;
                       UPDATE t SET a = 1 WHERE b = 2 AND a IS DISTINCT FROM 1 RETURNING a;";

#[test]
fn an_update_returning_pair_lists_its_two_goals() {
    let plan = plan(GUARDED);
    let goals = ir::goals(&plan).expect("the list is read").expect("the plan lists its goals");
    assert_eq!(goals.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["rows", "returning"]);
    for goal in &goals {
        // A plan of its own: two queries over the tables of the pair's plan, read as any plan is.
        Input::parse(&goal.plan).unwrap_or_else(|e| panic!("goal {} is not a plan: {e}", goal.name));
        assert_eq!(goal.plan["schemas"], plan["schemas"], "goal {}", goal.name);
        assert!(goal.plan.get("goals").is_none(), "goal {} lists goals of its own", goal.name);
    }
    // The plan's own queries still state the whole pair, for a reader that knows no list.
    Input::parse(&plan).expect("the plan of the pair is a plan");
    assert_eq!(plan["queries"].as_array().map(Vec::len), Some(2));
}

/// The first goal is the question the same pair asks without its `RETURNING`: the table each
/// statement leaves. So its plan is that pair's plan.
#[test]
fn the_rows_goal_is_the_plan_of_the_pair_without_returning() {
    let with = plan(GUARDED);
    let without = plan(
        "UPDATE t SET a = 1 WHERE b = 2;
         UPDATE t SET a = 1 WHERE b = 2 AND a IS DISTINCT FROM 1;",
    );
    let goals = ir::goals(&with).unwrap().unwrap();
    assert_eq!(goals[0].plan["queries"], without["queries"]);
    // And the second is not: it is the rows each statement matched, which differ.
    assert_ne!(goals[1].plan["queries"], without["queries"]);
    assert_ne!(goals[1].plan["queries"][0], goals[1].plan["queries"][1]);
}

/// An `UPDATE … FROM` whose `SET` reads its `FROM` list is read over a join, which is the statement
/// only where no row of the target matches twice. The plan says so in a goal for each side read
/// that way, after its claims and under a role of its own.
#[test]
fn an_update_reading_its_from_list_lists_what_its_plans_assume() {
    let joined = |pair: &str| plan(&format!("CREATE TABLE u (k INT PRIMARY KEY, x INT);\n{pair}"));
    let plan = joined(
        "UPDATE t SET a = u.x FROM u WHERE u.k = t.b;
         UPDATE t SET a = u.x + 0 FROM u WHERE t.b = u.k;",
    );
    let goals = ir::goals(&plan).expect("the list is read").expect("the plan lists its goals");
    assert_eq!(goals.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["rows", "determinacy-a", "determinacy-b"]);
    assert_eq!(
        goals.iter().map(|g| g.role).collect::<Vec<_>>(),
        [ir::Role::Claim, ir::Role::Assumption, ir::Role::Assumption]
    );
    assert_eq!(plan["goals"][1]["role"], "assumption");
    for goal in &goals {
        Input::parse(&goal.plan).unwrap_or_else(|e| panic!("goal {} is not a plan: {e}", goal.name));
        assert_eq!(goal.plan["schemas"], plan["schemas"], "goal {}", goal.name);
        assert!(goal.plan.get("goals").is_none(), "goal {} lists goals of its own", goal.name);
        // No goal is a tautology of the frontend's making: the claim compares two spellings, and
        // an assumption a join with a semi-join.
        assert_ne!(goal.plan["queries"][0], goal.plan["queries"][1], "goal {}", goal.name);
    }
    // Each assumption is about one side: the two sides join on the same condition written two
    // ways, so their assumptions are two plans.
    assert_ne!(goals[1].plan["queries"], goals[2].plan["queries"]);
    Input::parse(&plan).expect("the plan of the pair is a plan");

    // A side whose `FROM` only filters assumes nothing, and the pair names the side that does.
    let one = joined(
        "UPDATE t SET a = 5 FROM u WHERE u.k = t.b AND u.x = 5;
         UPDATE t SET a = u.x FROM u WHERE u.k = t.b AND u.x = 5;",
    );
    let goals = ir::goals(&one).unwrap().unwrap();
    assert_eq!(goals.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["rows", "determinacy-b"]);
    // Two such sides are a pair of one goal, as they were.
    let none = joined(
        "UPDATE t SET a = 5 FROM u WHERE u.k = t.b;
         UPDATE t SET a = 5 FROM u WHERE t.b = u.k;",
    );
    assert!(ir::goals(&none).unwrap().is_none());
}

/// Two `RETURNING` lists that differ are a goal of their own: each list as the query it is over
/// the rows its statement returns from. The first goal is the one the pair has without them.
#[test]
fn two_returning_lists_that_differ_are_the_second_goal() {
    let with = plan(
        "UPDATE t SET a = b WHERE id = 1 RETURNING a;
         UPDATE t SET a = b WHERE id = 1 RETURNING b;",
    );
    let without = plan("UPDATE t SET a = b WHERE id = 1; UPDATE t SET a = b WHERE id = 1;");
    let goals = ir::goals(&with).expect("the list is read").expect("the plan lists its goals");
    assert_eq!(goals.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["rows", "returning"]);
    assert_eq!(goals[0].plan["queries"], without["queries"]);
    for goal in &goals {
        Input::parse(&goal.plan).unwrap_or_else(|e| panic!("goal {} is not a plan: {e}", goal.name));
        assert_eq!(goal.plan["schemas"], with["schemas"], "goal {}", goal.name);
    }
    // Each list is one column wide, whatever the table's width.
    for query in goals[1].plan["queries"].as_array().expect("two queries") {
        assert_eq!(query["project"]["target"].as_array().map(Vec::len), Some(1), "{query}");
    }
    // The row an `UPDATE` leaves holds what is stored: an integer column does not hold `2.5`.
    let stored = plan(
        "UPDATE t SET a = 2.5 WHERE id = 1 RETURNING a;
         UPDATE t SET a = 2.5 WHERE id = 1 RETURNING 2.5;",
    );
    let returning = &ir::goals(&stored).unwrap().unwrap()[1].plan["queries"];
    assert_ne!(returning[0], returning[1]);
    // A `DELETE` has the second goal only where its lists differ: one list is dropped.
    let differing = plan("DELETE FROM t WHERE b = 2 RETURNING a; DELETE FROM t WHERE b = 2 RETURNING a + 0;");
    let goals = ir::goals(&differing).unwrap().unwrap();
    assert_eq!(goals.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["rows", "returning"]);
    assert_eq!(goals[0].plan["queries"], plan("DELETE FROM t WHERE b = 2; DELETE FROM t WHERE b = 2;")["queries"]);
    let shared = plan("DELETE FROM t WHERE b = 2 RETURNING a; DELETE FROM t WHERE 2 = b RETURNING t.a;");
    assert!(shared.get("goals").is_none());
}

/// In the plan's own queries the two goals sit in one union, each block under its tag and holding
/// the other block's columns as `NULL`. The padding is the same constants on both sides, so the
/// union states the two goals and nothing more.
#[test]
fn the_union_of_two_lists_that_differ_pads_each_block_with_nulls() {
    let plan = plan("DELETE FROM t WHERE b = 2 RETURNING a; DELETE FROM t WHERE b = 2 RETURNING a + 0;");
    let constant = |e: &Value| match e["operand"].as_array() {
        Some(none) if none.is_empty() => e["operator"].as_str().map(str::to_string),
        _ => None,
    };
    for query in plan["queries"].as_array().expect("two queries") {
        let blocks = query["union"].as_array().expect("a union of the two goals");
        assert_eq!(blocks.len(), 2, "{query}");
        let targets = |k: usize| blocks[k]["project"]["target"].as_array().expect("a block is a projection");
        let (rows, returned) = (targets(0), targets(1));
        // The tag, the table's three columns, the list's one.
        assert_eq!((rows.len(), returned.len()), (5, 5), "{query}");
        assert_eq!(constant(&rows[0]).as_deref(), Some("0"));
        assert_eq!(constant(&returned[0]).as_deref(), Some("1"));
        assert_eq!(constant(&rows[4]).as_deref(), Some("NULL"));
        for padding in &returned[1..4] {
            assert_eq!(constant(padding).as_deref(), Some("NULL"));
        }
        assert!(rows[1..4].iter().all(|column| column.get("column").is_some()), "{query}");
    }
}

#[test]
fn a_pair_of_one_goal_lists_none() {
    for pair in [
        "UPDATE t SET a = 1 WHERE b = 2; UPDATE t SET a = 1 WHERE 2 = b;",
        "DELETE FROM t WHERE b = 2; DELETE FROM t WHERE 2 = b;",
        "SELECT a FROM t WHERE b = 2; SELECT a FROM t WHERE 2 = b;",
    ] {
        let plan = plan(pair);
        assert!(plan.get("goals").is_none(), "{pair}");
        assert_eq!(ir::goals(&plan), Ok(None), "{pair}");
    }
}

/// A list that is not read in full is refused, whatever the plan's own queries say: a reader that
/// skipped a goal it did not understand would call the pair proved on the others.
#[test]
fn a_goal_list_is_read_in_full_or_refused() {
    let whole = plan(GUARDED);
    let goal = |name: &str| ir::goals(&whole).unwrap().unwrap().into_iter().find(|g| g.name == name).unwrap().plan;
    let with = |goals: Value| {
        let mut plan = whole.clone();
        plan["goals"] = goals;
        plan
    };
    let refused = |goals: Value| match ir::goals(&with(goals.clone())) {
        Err(TranslateError::Goals(why)) => why,
        other => panic!("{goals} is read as {other:?}"),
    };
    assert!(refused(json!([])).contains("one goal or more"));
    assert!(refused(json!({"rows": goal("rows")})).contains("one goal or more"));
    assert!(refused(json!([{"role": "claim", "plan": goal("rows")}])).contains("without a name"));
    assert!(refused(json!([{"name": "rows", "plan": goal("rows")}])).contains("no role"));
    assert!(refused(json!([{"name": "rows", "role": "claim"}])).contains("no plan"));
    assert!(refused(json!([{"name": "rows", "role": "claim", "plan": "rows"}])).contains("no plan"));
    // A role this build does not know: what its two queries are to the pair is not known either.
    let hinted = refused(json!([
        {"name": "rows", "role": "claim", "plan": goal("rows")},
        {"name": "ordering", "role": "hint", "plan": goal("returning")},
    ]));
    assert!(hinted.contains("ordering") && hinted.contains("hint"), "{hinted}");
    // An assumption is read, and says it is one.
    let assumed = ir::goals(&with(json!([
        {"name": "rows", "role": "claim", "plan": goal("rows")},
        {"name": "determinacy-a", "role": "assumption", "plan": goal("returning")},
    ])))
    .unwrap()
    .unwrap();
    assert_eq!(assumed.iter().map(|g| (g.name.as_str(), g.role)).collect::<Vec<_>>(), [
        ("rows", ir::Role::Claim),
        ("determinacy-a", ir::Role::Assumption)
    ]);
    // A goal lowered under another dialect than the plan that lists it.
    let mut mysql = goal("rows");
    mysql["dialect"] = json!("mysql");
    assert!(refused(json!([{"name": "rows", "role": "claim", "plan": mysql}])).contains("another dialect"));
    // And one under a dialect this build has no reading of is refused as any such plan is.
    let mut spark = goal("rows");
    spark["dialect"] = json!("spark");
    assert_eq!(
        ir::goals(&with(json!([{"name": "rows", "role": "claim", "plan": spark}]))),
        Err(TranslateError::UnknownDialect("spark".into()))
    );
    // A goal lowered under another binding than the plan that lists it, either way round, and
    // one under a binding this build has no reading of.
    let mut gathered = goal("rows");
    gathered["binding"] = json!("gather");
    assert!(refused(json!([{"name": "rows", "role": "claim", "plan": gathered.clone()}])).contains("another binding"));
    let mut bound = with(json!([{"name": "rows", "role": "claim", "plan": goal("rows")}]));
    bound["binding"] = json!("gather");
    assert!(matches!(ir::goals(&bound), Err(TranslateError::Goals(why)) if why.contains("another binding")));
    bound["goals"][0]["plan"] = gathered;
    assert_eq!(ir::goals(&bound).unwrap().unwrap().len(), 1);
    let mut solved = goal("rows");
    solved["binding"] = json!("solved");
    assert_eq!(
        ir::goals(&with(json!([{"name": "rows", "role": "claim", "plan": solved}]))),
        Err(TranslateError::UnknownBinding("solved".into()))
    );
    // The frontend's own list is read.
    assert_eq!(ir::goals(&whole).unwrap().unwrap().len(), 2);
}
