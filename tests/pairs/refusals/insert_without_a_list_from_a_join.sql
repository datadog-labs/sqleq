-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: an INSERT without a column list is lowered only where its text says how many columns
--   its source has, which a wildcard over a join does not (docs/SOUNDNESS.md)
-- argument: the two statements differ in the order of the operands of one equality
create table "t" ("id" INTEGER, "a" INTEGER);
create table "u" ("x" INTEGER);
create table "v" ("y" INTEGER);
INSERT INTO t SELECT * FROM u JOIN v ON x = y;
INSERT INTO t SELECT * FROM u JOIN v ON y = x;
