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
-- origin: unnest of several ARRAY[..] of constants is the VALUES list of their elements row by row
--   (src/unnest.rs)
-- argument: the call's rows are (1, 'x') and (2, 'y')
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT u.a, u.b FROM unnest(ARRAY[1, 2], ARRAY['x', 'y']) AS u (a, b);
SELECT v.a, v.b FROM (VALUES (1, 'x'), (2, 'y')) AS v (a, b);
