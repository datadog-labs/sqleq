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
-- origin: issue #327: the control. A bare char, character or nchar is the cast char(1) is, and
--   the two were two plans, one a CAST to the IR type and one a function named after the length
-- argument: Postgres's grammar reads a char with no length as character(1)
create table "t" ("id" INTEGER PRIMARY KEY, "s" TEXT);
SELECT "s"::char, "s"::character, "s"::nchar FROM "t";
SELECT "s"::char(1), "s"::char(1), "s"::char(1) FROM "t";
