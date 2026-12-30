-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- origin: a call of unnest over closed arrays that is an item of a select list is the same call in
--   that SELECT's FROM (src/unnest.rs); over a constructor the rows are known
-- argument: each row of t once for each of the three elements
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id, unnest(ARRAY[1, 2, 3]) AS x FROM t;
SELECT t.id, v.x FROM t, (VALUES (1), (2), (3)) AS v (x);
