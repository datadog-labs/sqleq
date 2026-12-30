-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: unnest of two arrays pairs their elements by position, which two calls of one array each
--   do not (src/unnest.rs)
-- witness: t = {(1, 1, 'y')}, $1 = {1, 2}, $2 = {'x', 'y'}: the rows are (1, 'x') and (2, 'y'), so
--   A returns nothing; B returns 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE (a, b) IN (SELECT * FROM unnest($1::integer[], $2::text[]));
SELECT id FROM t WHERE a IN (SELECT * FROM unnest($1::integer[])) AND b IN (SELECT * FROM unnest($2::text[]));
