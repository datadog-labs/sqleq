-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: nondet-skip
-- expect sqleq-solver: unsupported
-- expect cvc5: unsupported
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two slices are one table only where they have the same keys and counts and their sources
--   are proved to return the same rows (src/opaque.rs); here the counts differ
-- witness: t = {(2, 2, 'y'), (5, 7, '1')}, $1 = 1, $2 = 2: A slices (2, 2) and returns nothing, B
--   returns 2 and 5
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT s.id FROM (SELECT id, a FROM t WHERE a > 1 ORDER BY a LIMIT $1) AS s WHERE s.id <> $2;
SELECT s.id FROM (SELECT id, a FROM t WHERE a > 1 ORDER BY a LIMIT $2) AS s WHERE s.id <> $1;
