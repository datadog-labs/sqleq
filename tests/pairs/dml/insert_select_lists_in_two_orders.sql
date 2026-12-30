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
-- origin: a source that is more than a list of expressions (a DISTINCT here) keeps its text and
--   is read through a projection that puts its columns in the order the DDL declares
-- argument: DISTINCT over (x, y) keeps one row a pair of values, as DISTINCT over (y, x) does,
--   and both statements store x in id and y in a
create table "t" ("id" INTEGER, "a" INTEGER);
create table "u" ("x" INTEGER, "y" INTEGER);
INSERT INTO t (id, a) SELECT DISTINCT x, y FROM u WHERE x > $1;
INSERT INTO t (a, id) SELECT DISTINCT y, x FROM u WHERE x > $1;
