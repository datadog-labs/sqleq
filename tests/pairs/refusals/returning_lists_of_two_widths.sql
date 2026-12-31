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
--   queries"); refused: rows of two widths are never the same rows, and the plan has no place for
--   them side by side
-- witness: t = {(1, 10, 11, 'x')}, $1 = 1: A returns a row of two columns and B a row of one
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
DELETE FROM t WHERE id = $1 RETURNING a, c;
DELETE FROM t WHERE id = $1 RETURNING a;
