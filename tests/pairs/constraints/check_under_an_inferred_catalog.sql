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
-- catalog: inferred
-- origin: PR #307 review: under an inferred catalog the plan's t held only id, and the CHECK on a was asserted of it
--   Postgres takes sqleq-cvc5's row, but under an inferred catalog the plan carries nothing the
--   DDL says of t, so it is a candidate, not a model (#462)
-- witness: t = {(-1, 1)}: A returns -1, B returns nothing
CREATE TABLE t (id INTEGER, a INTEGER CHECK (a > 0));
SELECT id FROM t WHERE id <= 0;
SELECT id FROM t WHERE false;
