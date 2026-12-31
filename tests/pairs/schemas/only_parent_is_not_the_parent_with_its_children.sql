-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: the refusal of ONLY t beside a reference to t without it (ONLY t is read where every
--   reference to the table in the pair says it: the pair is then over one relation, the rows of t
--   itself (docs/SOUNDNESS.md, "`ONLY` is read where the pair names the table no other way"));
--   schemas/only_table.sql is the pair with no child, which is equivalent and refused alike
-- witness: p = {(1, 10)}, its child c = {(3, 30, 0)}: A returns 10, and B returns 10 and 30
CREATE TABLE p (id bigint PRIMARY KEY, a integer);
CREATE TABLE c (x integer) INHERITS (p);
SELECT a FROM ONLY p;
SELECT a FROM p;
