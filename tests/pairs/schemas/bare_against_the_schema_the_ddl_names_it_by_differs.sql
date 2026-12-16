-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #91: once a bare t and s.t are read as one table, a pair that differs over it has
--   to be told apart
-- witness: t = {(1, 1, NULL)}, $1 = 1: A returns 1, B no rows
CREATE TABLE t (id int PRIMARY KEY, a int, b int);
CREATE INDEX t_a ON s.t (a);
SELECT id FROM t WHERE a = $1;
SELECT id FROM s.t WHERE a = $1 AND b IS NOT NULL;
