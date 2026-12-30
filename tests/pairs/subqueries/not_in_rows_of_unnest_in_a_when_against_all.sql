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
-- origin: the condition of a WHEN reads only whether it is TRUE, and NOT IN (SELECT unnest(A)) is
--   TRUE over a NULL array where <> ALL(A) is NULL (src/normalize.rs)
-- witness: t = {(1, 'x', NULL)}: A returns (1, 1) and B returns (1, 0)
CREATE TABLE t (id int PRIMARY KEY, name text, tags text[]);
SELECT id, CASE WHEN name NOT IN (SELECT unnest(tags)) THEN 1 ELSE 0 END FROM t;
SELECT id, CASE WHEN name <> ALL(tags) THEN 1 ELSE 0 END FROM t;
