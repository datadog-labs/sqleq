-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: a binding whose target is called as an earlier binding is refused, not lowered
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"): the target is the table, and
--   every other mention of the name is the binding
-- witness: u = {(1, 9), (2, 8)}: A returns 1 and leaves (2, 8), its subquery reading the
--   binding; B returns 1 and 2
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH u AS (SELECT 1 AS k), w AS (UPDATE u SET x = 0 WHERE k IN (SELECT k FROM u) RETURNING k) SELECT k FROM w;
WITH w AS (UPDATE u SET x = 0 WHERE k IN (SELECT k FROM u) RETURNING k) SELECT k FROM w;
