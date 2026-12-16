-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #91: the same where the DDL names its bare t as s.t in a REFERENCES, and one query
--   joins it by each name
-- argument: both queries join u to the one table on the same columns and filter the same column
CREATE TABLE t (id int PRIMARY KEY, a int);
CREATE TABLE u (id int PRIMARY KEY, t_id int REFERENCES s.t (id));
SELECT u.id FROM u JOIN t ON t.id = u.t_id WHERE t.a = $1;
SELECT u.id FROM u JOIN s.t AS x ON x.id = u.t_id WHERE x.a = $1;
