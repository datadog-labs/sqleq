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
-- origin: issue #323: what is kept. A row that is the operand of a cast is read by nothing as a
--   row, so the hash of a row's text still lowers, and two spellings of it are one plan
-- argument: the two queries are one, spelled twice
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" TEXT);
SELECT "id", md5(ROW("a", "b")::text) FROM "t";
SELECT "id", md5(row ( "a","b" )::text) FROM "t";
