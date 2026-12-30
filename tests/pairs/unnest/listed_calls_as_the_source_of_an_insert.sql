-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a call of unnest over closed arrays that is an item of a select list is the same call in
--   that SELECT's FROM (src/unnest.rs); the shape of a batch insert under its two spellings
-- argument: the two sources return the same rows: the arrays' elements side by side, by position
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
INSERT INTO t (id, a, b) SELECT unnest($1::bigint[]), unnest($2::integer[]), unnest($3::text[]);
INSERT INTO t (id, a, b) SELECT * FROM unnest($1::bigint[], $2::integer[], $3::text[]);
