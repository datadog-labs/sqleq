-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-tables
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a call of unnest over closed arrays that is an item of a select list is the same call in
--   that SELECT's FROM (src/unnest.rs); the calls of one list are one call over all their arrays,
--   and not a call each
-- witness: $1 = {1,2}, $2 = {3,4}: A returns (1,3) and (2,4), B those and (1,4) and (2,3)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT unnest($1::integer[]) AS x, unnest($2::integer[]) AS y;
SELECT u.x, v.y FROM unnest($1::integer[]) AS u (x), unnest($2::integer[]) AS v (y);
