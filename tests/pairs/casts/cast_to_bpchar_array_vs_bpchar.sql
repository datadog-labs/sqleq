-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #327: an array of bpchar has bpchar's own name in the IR, so the cast that parses
--   the string as an array and the cast that keeps it were one CAST, and the pair one plan
-- witness: t = {(1, '{ ab , c }')}: A returns the array {ab,c} and B the string '{ ab , c }'
create table "t" ("id" INTEGER PRIMARY KEY, "s" TEXT);
SELECT "s"::bpchar[] FROM "t";
SELECT "s"::bpchar FROM "t";
