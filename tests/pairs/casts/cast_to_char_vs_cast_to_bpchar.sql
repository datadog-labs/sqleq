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
-- origin: issue #327: a bare char is character(1), which keeps one character, and bpchar is the
--   type with no length. Both are one type to the IR, the two casts were one CAST to it, and the
--   pair one plan
-- witness: t = {(1, 'ab')}: A returns 'a' and B 'ab'
create table "t" ("id" INTEGER PRIMARY KEY, "s" TEXT);
SELECT "s"::char FROM "t";
SELECT "s"::bpchar FROM "t";
