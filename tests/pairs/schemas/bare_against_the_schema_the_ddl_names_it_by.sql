-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #91: a bare t against s.t was refused as an unknown table, though the DDL itself
--   indexes its bare t as s.t, and so runs only where a bare name lands in s
-- argument: both queries read the one table and keep the rows with the two values; a conjunction
--   commutes
CREATE TABLE t (id int PRIMARY KEY, a int, b int);
CREATE INDEX t_a ON s.t (a);
SELECT id FROM t WHERE a = $1 AND b = $2;
SELECT id FROM s.t WHERE b = $2 AND a = $1;
