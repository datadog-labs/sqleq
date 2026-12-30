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
-- origin: a call's table is named by its parameters: another parameter is another table
--   (src/unnest.rs)
-- witness: t = {(1, 1, 'x')}, $1 = {1}, $2 = {2}: A returns 1, B nothing
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE a IN (SELECT * FROM unnest($1::integer[])) AND $2::integer[] IS NOT NULL;
SELECT id FROM t WHERE a IN (SELECT * FROM unnest($2::integer[])) AND $1::integer[] IS NOT NULL;
