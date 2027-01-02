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
-- origin: a binding that writes and names a relation called as a later binding is refused, not
--   lowered (docs/SOUNDNESS.md, "A `WITH` binding that writes"): a binding is in scope
--   after its definition, so inside the one that writes the name is the table's
-- witness: t = {(1, 5, 1), (2, 6, 2)}, u = {(2, 8)}: A returns 2, its u being the table, and B
--   returns 1, its u being the binding before it
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE id IN (SELECT k FROM u) RETURNING id), u AS (SELECT 1 AS k) SELECT id FROM w;
WITH u AS (SELECT 1 AS k), w AS (DELETE FROM t WHERE id IN (SELECT k FROM u) RETURNING id) SELECT id FROM w;
