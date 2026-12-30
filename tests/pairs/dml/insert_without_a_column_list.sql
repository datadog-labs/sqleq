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
-- origin: an INSERT without a column list writes the first columns of its table, as many as its
--   source has: for SELECT * from one declared table, the columns the DDL declares for it
-- argument: u has two columns, so A stores x in id and y in a, as B does
create table "t" ("id" INTEGER, "a" INTEGER, "b" INTEGER);
create table "u" ("x" INTEGER, "y" INTEGER);
INSERT INTO t SELECT * FROM u WHERE x > $1;
INSERT INTO t (a, id) SELECT y, x FROM u WHERE x > $1;
