-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-tables
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: unnest of two arrays is one row for each position, where two calls in a FROM are every
--   pair of their rows (src/unnest.rs)
-- witness: $1 = {1, 2}, $2 = {'x', 'y'}: A returns 1 and 2, B returns each twice
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT u.a FROM unnest($1::integer[], $2::text[]) AS u (a, b);
SELECT u.a FROM unnest($1::integer[]) AS u (a), unnest($2::text[]) AS v (b);
