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
-- origin: a call's table is named by its element types too: one parameter cast to two array types
--   is two tables (src/unnest.rs)
-- witness: $1 = '{10}': A counts the one element, 10 > 5; B counts none, '10' > '5' being false of
--   strings
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT count(*) FROM unnest($1::integer[]) AS u WHERE u > 5;
SELECT count(*) FROM unnest($1::text[]) AS u WHERE u > '5';
