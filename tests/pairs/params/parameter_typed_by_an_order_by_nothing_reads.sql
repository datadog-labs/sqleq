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
-- origin: issue #582: Postgres types an untyped $1 at its first use, read or not: the ORDER BY
--   of the derived table, which takes no row slice and is dropped, makes $1 a numeric, and the
--   plan typed it as an integer
-- witness: t = {(1, 2, 0)}, $1 = 2.5: A returns 2 and B returns no row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, n numeric);
SELECT q.a FROM (SELECT a FROM t ORDER BY n < $1) AS q WHERE q.a < $1;
SELECT q.a FROM (SELECT a FROM t ORDER BY n < $1) AS q WHERE q.a <= $1 - 1;
