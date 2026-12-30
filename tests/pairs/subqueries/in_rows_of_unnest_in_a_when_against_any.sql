-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- origin: IN (SELECT unnest(A)) is read as = ANY(A) in the conditions an expression itself tests,
--   as in a filter (src/normalize.rs): the condition of a WHEN
-- argument: the two conditions differ only over a NULL array, FALSE against NULL, and neither takes
--   the branch
CREATE TABLE t (id int PRIMARY KEY, name text, tags text[]);
SELECT id, CASE WHEN name IN (SELECT unnest(tags)) THEN 1 ELSE 0 END FROM t;
SELECT id, CASE WHEN name = ANY(tags) THEN 1 ELSE 0 END FROM t;
