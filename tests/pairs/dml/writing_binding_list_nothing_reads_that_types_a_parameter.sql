-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: error
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #582, under a WITH binding that writes: Postgres reads the list of an UPDATE
--   before its SET, so a list nothing reads types the parameter the SET divides
-- witness: t = {(1, 5, 0.5)}, $1 = 3: in A the list makes $1 a numeric, 3 / 2 is 1.5 and a = 1
--   is stored; in B $1 is an integer, 3 / 2 is 1 and a = 0 is stored
CREATE TABLE t (id bigint PRIMARY KEY, a integer, v numeric);
CREATE TABLE u (id bigint PRIMARY KEY, b integer);
WITH w AS (UPDATE t SET a = CASE WHEN $1 / 2 = 1 THEN 0 ELSE 1 END WHERE id = 1 RETURNING v < $1) SELECT count(*) FROM u;
WITH w AS (UPDATE t SET a = CASE WHEN $1 / 2 = 1 THEN 0 ELSE 1 END WHERE id = 1 RETURNING v) SELECT count(*) FROM u;
