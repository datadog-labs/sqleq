-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: unsupported
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: an UPDATE ... FROM whose SET reads its FROM list is read over its join, under the
--   assumption that no row of the target matches twice (docs/SOUNDNESS.md, "An `UPDATE … FROM`
--   whose `SET` reads the `FROM` list"). The join against the subquery form of the same update.
--   Lowered and not proved: sqleq-solver does not compare a left join with a CASE over another
--   scan, and sqleq-cvc5 does not read a scalar subquery it cannot show returns one row
-- argument: u.k is a key, so a row of t matches at most one row of u and both statements are
--   determinate; the subquery returns the x of that one row, for the rows the EXISTS keeps
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE u (k bigint PRIMARY KEY, x integer, n integer, s text);
UPDATE t SET a = u.x FROM u WHERE u.k = t.c;
UPDATE t SET a = (SELECT u.x FROM u WHERE u.k = t.c) WHERE EXISTS (SELECT 1 FROM u WHERE u.k = t.c);
