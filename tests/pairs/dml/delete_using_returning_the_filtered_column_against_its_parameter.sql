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
--   queries"). a DELETE returns from the rows it deletes, as they were, each once, however many
--   rows of the USING relation match it
-- argument: a deleted row has a = $1, and the list reads the target alone
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
CREATE TABLE u (id bigint PRIMARY KEY, t_id bigint, n integer);
DELETE FROM t USING u WHERE u.t_id = t.id AND t.a = $1 RETURNING t.a, t.id;
DELETE FROM t USING u WHERE u.t_id = t.id AND t.a = $1 RETURNING $1::integer, t.id;
