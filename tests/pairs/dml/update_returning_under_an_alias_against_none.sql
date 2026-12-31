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
--   queries"); an UPDATE returns from the rows it matched, as it leaves them, under whatever name
--   the statement gives the target
-- argument: both set a to the c the row had and return (a, b) of the row left, which is (c, b) of
--   it
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
UPDATE t AS x SET a = x.c WHERE x.id = $1 RETURNING x.a, x.b;
UPDATE t SET a = c WHERE id = $1 RETURNING c, b;
