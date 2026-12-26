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
-- origin: issue #474: one ordering spelled two ways is still one. A key qualified by its table
--   and under SELECT * is the returned column that holds it
-- argument: t.id is the column id of the one table
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER);
SELECT * FROM "t" ORDER BY "id";
SELECT * FROM "t" ORDER BY "t"."id";
