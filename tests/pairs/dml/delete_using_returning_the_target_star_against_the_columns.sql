-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two RETURNING lists that differ are each read as the query they are, over the rows the
--   statement returns from (docs/SOUNDNESS.md, "Two `RETURNING` lists that differ are two
--   queries"), under a USING that only filters: t.* is the target's declared columns
-- argument: both delete the rows of t that some u row with n = $1 refers to, once each, and return
--   them column for column
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
CREATE TABLE u (id bigint PRIMARY KEY, t_id bigint, n integer);
DELETE FROM t USING u WHERE u.t_id = t.id AND u.n = $1 RETURNING t.*;
DELETE FROM t USING u WHERE u.t_id = t.id AND u.n = $1 RETURNING t.id, t.a, t.c, t.b;
