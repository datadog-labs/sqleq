-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: the table two slices are read as is held to none of the rows a slice returns, so a
--   database found over it is a candidate and no counterexample (docs/CVC5.md)
-- witness: t = {(2, 2, 'y')}, $1 = 1: A returns nothing, B returns 2
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT s.id FROM (SELECT id, a FROM t WHERE a > 1 ORDER BY a LIMIT $1) AS s WHERE s.a > 2;
SELECT s.id FROM (SELECT id, a FROM t WHERE a > 1 ORDER BY a LIMIT $1) AS s;
