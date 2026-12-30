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
-- catalog: inferred-seeded
-- origin: a call of unnest over closed arrays that is an item of a select list is the same call in
--   that SELECT's FROM (src/unnest.rs); and `= ANY` over the array is membership in those rows
--   where only whether it is TRUE is read
-- argument: the two filters keep the same rows of t, and each is returned once for each element of
--   the array
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id, unnest($1::integer[]) AS x FROM t WHERE a = ANY($1::integer[]);
SELECT t.id, u.x FROM t, unnest($1::integer[]) AS u (x) WHERE t.a IN (SELECT * FROM unnest($1::integer[]));
