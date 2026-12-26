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
-- expect cvc5-bounded: unknown
-- expect lean: unsupported
-- cvc5-bound: 3
-- origin: issue #470: sqleq-cvc5 answered `model` with a row whose level is 100, which
--   PostgreSQL refuses (numeric field overflow). Held to the column's precision the two queries
--   agree on every number, and that is no proof: the column holds NaN, which PostgreSQL orders
--   above every number. sqleq-cvc5 claims neither a model nor a proof, and says why
-- witness: reading = {(1, 'NaN')}: A returns 1 and B nothing

CREATE TABLE reading (id INTEGER PRIMARY KEY, level NUMERIC(3,1));
SELECT id FROM reading WHERE level >= 100;
SELECT id FROM reading WHERE 1 = 0;
