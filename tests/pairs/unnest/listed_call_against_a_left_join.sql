-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a call of unnest over closed arrays that is an item of a select list is the same call in
--   that SELECT's FROM (src/unnest.rs)
-- witness: t = {(1, 1, 'x')}, $1 = '{}': A returns nothing, B (1, NULL)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id, unnest($1::integer[]) AS x FROM t;
SELECT t.id, u.x FROM t LEFT JOIN unnest($1::integer[]) AS u (x) ON true;
