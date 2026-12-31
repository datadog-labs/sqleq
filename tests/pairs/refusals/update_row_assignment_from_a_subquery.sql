-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: SET (a, b) = (SELECT ..) takes the columns of a subquery, which is not a row the
--   statement writes out: it is not split into assignments, and the pair is refused
--   (docs/SOUNDNESS.md, "A row assignment is the assignments of its fields")
-- argument: the subquery returns the one row (1, 'x'), so each side stores 1 in a and 'x' in b of
--   the row with id = $1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
UPDATE t SET (a, b) = (SELECT 1, 'x') WHERE id = $1;
UPDATE t SET a = 1, b = 'x' WHERE id = $1;
