-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two RETURNING lists that differ are each read as the query they are, over the rows the
--   statement returns from (docs/SOUNDNESS.md, "Two `RETURNING` lists that differ are two
--   queries"). an UPDATE returns from the rows it matched, as it leaves them: a FROM that only
--   filters returns each row it matched once, however many rows of it match
-- argument: both write a = 1 into the rows of t that some row of u with n = $1 points at, each
--   once; a is then 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
CREATE TABLE u (id bigint PRIMARY KEY, t_id bigint, n integer);
UPDATE t SET a = 1 FROM u WHERE u.t_id = t.id AND u.n = $1 RETURNING t.a, t.id;
UPDATE t SET a = 1 WHERE EXISTS (SELECT 1 FROM u WHERE u.t_id = t.id AND u.n = $1) RETURNING 1, id;
