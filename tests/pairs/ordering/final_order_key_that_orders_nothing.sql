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
-- origin: issue #474: an ORDER BY whose every key orders nothing is no ordering. id is the key
--   of t, so A returns at most one row, as B does
-- argument: at most one row has id = 3
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER);
SELECT "a" FROM "t" WHERE "id" = 3 ORDER BY "id";
SELECT "a" FROM "t" WHERE "id" = 3;
