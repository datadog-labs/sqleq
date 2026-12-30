-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: unsupported
-- expect cvc5: unsupported
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two slices are one table only where they have the same keys and counts and their sources
--   are proved to return the same rows (src/opaque.rs); here the sources of the slices that pick a
--   DELETE's rows differ
-- witness: t = {(1, 1, 'x')}, $1 = 1: A deletes nothing, B deletes the row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
DELETE FROM t WHERE id IN (SELECT id FROM t WHERE a > 1 ORDER BY a LIMIT $1);
DELETE FROM t WHERE id IN (SELECT id FROM t WHERE a >= 1 ORDER BY a LIMIT $1);
