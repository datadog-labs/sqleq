-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: the control of issue #534's fix: both sides store one parameter, which has one spelling,
--   so the RETURNING expression reads one value
-- argument: the two WHEREs are one predicate, and SET and RETURNING are the same text
create table "t" ("k" INTEGER, "n" NUMERIC);
UPDATE t SET n = $1 WHERE k = $2 RETURNING n::text;
UPDATE t SET n = $1 WHERE $2 = k RETURNING n::text;
