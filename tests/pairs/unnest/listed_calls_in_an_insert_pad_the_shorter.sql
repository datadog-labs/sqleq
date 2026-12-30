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
--   that SELECT's FROM (src/unnest.rs); the calls of one list are one call over all their arrays
-- witness: t empty, $1 = {10,11}, $2 = {5}: A stores (10,5,NULL) and (11,NULL,NULL), B only
--   (10,5,NULL)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
INSERT INTO t (id, a) SELECT unnest($1::bigint[]), unnest($2::integer[]);
INSERT INTO t (id, a) SELECT x, y FROM unnest($1::bigint[], $2::integer[]) AS u (x, y) WHERE y IS NOT NULL;
