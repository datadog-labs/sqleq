-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-tables
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- origin: a shorter ARRAY[..] is padded with NULL to the longest, and WITH ORDINALITY numbers the
--   padded rows too (src/unnest.rs)
-- argument: the call's rows are (1, 'x', 1) and (NULL, 'y', 2), the position a bigint
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT u.a, u.b, u.n FROM unnest(ARRAY[1], ARRAY['x', 'y']) WITH ORDINALITY AS u (a, b, n);
SELECT v.a, v.b, v.n FROM (VALUES (1, 'x', 1::bigint), (NULL, 'y', 2::bigint)) AS v (a, b, n);
