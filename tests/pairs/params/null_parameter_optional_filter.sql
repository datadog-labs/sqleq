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
-- origin: issue #382: a parameter may be bound to NULL, and sqleq-fuzz never bound one, so a rewrite that holds
--   for every binding but NULL had no proof and no counterexample. The optional filter.
-- witness: t = {(1, 10)}, $1 = NULL: A compares a with NULL and returns no row, B returns row 1
CREATE TABLE t (id int PRIMARY KEY, a int);
SELECT id FROM t WHERE a = $1;
SELECT id FROM t WHERE ($1::int IS NULL OR a = $1);
