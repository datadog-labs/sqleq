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
-- origin: issue #315: outside a filter IN (SELECT unnest(A)) is not = ANY(A), and the two must stay
--   two terms where the value is returned
-- witness: t = {(1, 'x', NULL)}: A returns (1, false) and B returns (1, NULL)
CREATE TABLE t (id int PRIMARY KEY, name text, tags text[]);
SELECT id, name IN (SELECT unnest(tags)) FROM t;
SELECT id, name = ANY(tags) FROM t;
