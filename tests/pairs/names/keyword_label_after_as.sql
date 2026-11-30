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
-- origin: issue #324: the control for the refusal of a keyword read as a bare column label. After
--   AS the same keywords are labels to Postgres too, and stay lowered
-- argument: a column label names an output column and changes no row
create table "t" ("a" INTEGER, "d" DATE);
SELECT "a" AS year, "d" AS day FROM "t";
SELECT "a" AS y, "d" AS d FROM "t";
