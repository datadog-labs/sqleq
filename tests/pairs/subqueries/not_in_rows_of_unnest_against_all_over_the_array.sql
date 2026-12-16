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
-- origin: issue #315: NOT IN over the rows of unnest is <> ALL over those rows, not over the array
-- witness: t = {(1, 'x', NULL)}: NOT IN over no row is true and <> ALL(NULL) is NULL, so A returns 1
--   and B nothing
CREATE TABLE t (id int PRIMARY KEY, name text, tags text[]);
SELECT id FROM t WHERE name NOT IN (SELECT unnest(tags));
SELECT id FROM t WHERE name <> ALL(tags);
