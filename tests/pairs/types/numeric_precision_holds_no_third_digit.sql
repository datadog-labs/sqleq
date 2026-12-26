-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect cvc5-bounded: unknown
-- expect lean: unsupported
-- cvc5-bound: 3
-- origin: issue #470: sqleq-cvc5 answered `model` with a row whose level is 100, which
--   PostgreSQL refuses (numeric field overflow); a model's numbers are now within their column's
--   precision, and no model is claimed. Nor is a proof: the precision is a bound on the column's
--   numbers and not on its NaN, so nothing is proved from it (numeric_precision_is_no_bound_on_nan)
-- argument: a NUMERIC(3,1) column stores no number of three digits before the point, and its
--   NaN, which is above every number, is not below 200

CREATE TABLE reading (id INTEGER PRIMARY KEY, level NUMERIC(3,1));
SELECT id FROM reading WHERE level >= 100 AND level < 200;
SELECT id FROM reading WHERE 1 = 0;
