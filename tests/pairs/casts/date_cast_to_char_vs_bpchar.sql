-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #327: over a date the two casts were one conversion, named after the IR type the
--   bare char and bpchar share
-- witness: t = {(1, '2024-01-02')}: A returns '2', the first character of the date's text, and B
--   '2024-01-02'
create table "t" ("id" INTEGER PRIMARY KEY, "d" DATE);
SELECT "d"::char FROM "t";
SELECT "d"::bpchar FROM "t";
