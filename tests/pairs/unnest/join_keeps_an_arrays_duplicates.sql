-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: the rows of an array are a bag: an element written twice is two rows (src/unnest.rs)
-- witness: t = {(1, 1, 'x')}, $1 = {1, 1}: A returns 1 twice, B once
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT t.id FROM t JOIN unnest($1::integer[]) AS u (x) ON u.x = t.a;
SELECT t.id FROM t WHERE t.a IN (SELECT x FROM unnest($1::integer[]) AS u (x));
