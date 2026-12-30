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
-- origin: the result of a WHEN is a value the CASE returns: IN (SELECT unnest(A)) there is not =
--   ANY(A) (src/normalize.rs)
-- witness: t = {(1, 'x', NULL)}: A returns (1, false) and B returns (1, NULL)
CREATE TABLE t (id int PRIMARY KEY, name text, tags text[]);
SELECT id, CASE WHEN id > 0 THEN name IN (SELECT unnest(tags)) END FROM t;
SELECT id, CASE WHEN id > 0 THEN name = ANY(tags) END FROM t;
