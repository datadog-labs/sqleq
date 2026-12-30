-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: unsupported
-- expect cvc5: unsupported
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two slices are one table only where they have the same keys and counts and their sources
--   are proved to return the same rows (src/opaque.rs); here one source is filtered before it is
--   sliced
-- witness: t = {(1, 1, 'x'), (2, 2, 'y')}, $1 = 1: A slices (1, 1, 'x') and returns nothing, B
--   returns 2
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT s.id FROM (SELECT id, a, b FROM t ORDER BY a LIMIT $1) AS s WHERE s.b = 'y';
SELECT s.id FROM (SELECT id, a, b FROM t WHERE b = 'y' ORDER BY a LIMIT $1) AS s;
