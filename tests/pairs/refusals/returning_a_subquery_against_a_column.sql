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
-- catalog: inferred-seeded
-- origin: two RETURNING lists that differ are each read as the query they are, over the rows the
--   statement returns from (docs/SOUNDNESS.md, "Two `RETURNING` lists that differ are two
--   queries"); refused: a subquery in the list reads the tables as they were before the statement,
--   beside a row that is the one after it
-- witness: t = {(1, 10, 11, 'x'), (2, 20, 20, 'y')}, $1 = 2: both store 21; A returns 20, the
--   largest a before the statement, and B returns 21
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
UPDATE t SET a = a + 1 WHERE id = $1 RETURNING (SELECT max(a) FROM t);
UPDATE t SET a = a + 1 WHERE id = $1 RETURNING a;
