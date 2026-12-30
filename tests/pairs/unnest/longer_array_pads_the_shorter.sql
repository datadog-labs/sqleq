-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:parameter-misaligned
-- expect fuzz: no-tables
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: the parameters of a call are still the statement's: two sides that take two parameter
--   lists are refused as they were, though the plan of neither would name a parameter
--   (src/unnest.rs)
-- witness: $1 = {1}, $2 = {'x', 'y'}: A returns 1 and NULL, B returns 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT u.a FROM unnest($1::integer[], $2::text[]) AS u (a, b);
SELECT u.a FROM unnest($1::integer[]) AS u (a);
