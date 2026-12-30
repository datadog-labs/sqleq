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
--   that SELECT's FROM (src/unnest.rs)
-- argument: one row for each element of the array, the constants again in each
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
INSERT INTO t (id, a, b) SELECT unnest($1::bigint[]), 7, 'k';
INSERT INTO t (id, a, b) SELECT x, 7, 'k' FROM unnest($1::bigint[]) AS u (x);
