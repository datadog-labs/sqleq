-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two RETURNING lists that differ are each read as the query they are, over the rows the
--   statement returns from (docs/SOUNDNESS.md, "Two `RETURNING` lists that differ are two
--   queries"); an UPDATE returns from the rows it matched, as it leaves them: a column assigned a
--   parameter of the column's type holds the parameter
-- argument: a is an integer column and $2 an integer on both sides (A's by the assignment, B's by
--   the cast, which Postgres reads before the SET), so the a stored is $2
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
UPDATE t SET a = $2 WHERE id = $1 RETURNING a;
UPDATE t SET a = $2 WHERE id = $1 RETURNING $2::integer;
