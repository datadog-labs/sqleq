-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:schema
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #91: the DDL names its bare t as s.t, which says nothing of other.t
-- witness: the DDL runs where a bare name lands in s. t = {(1, 1, 1)}, $1 = 1, $2 = 1: A returns 1,
--   and Postgres rejects B (relation other.t does not exist)
CREATE TABLE t (id int PRIMARY KEY, a int, b int);
CREATE INDEX t_a ON s.t (a);
SELECT id FROM t WHERE a = $1 AND b = $2;
SELECT id FROM other.t WHERE b = $2 AND a = $1;
