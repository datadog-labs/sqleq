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
-- origin: issue #474: one ordering spelled two ways is still one. A key by name and by position
--   are the same returned column, so the proof of the rows is a proof of the list
-- argument: ORDER BY 1 is ORDER BY the first select item, id
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER);
SELECT "id", "a" FROM "t" ORDER BY "id";
SELECT "id", "a" FROM "t" ORDER BY 1;
