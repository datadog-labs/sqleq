-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: the cost of issue #534's fix: the RETURNING list is not lowered, so an expression that
--   is a function of the value is taken to read its spelling, and the pair goes unproved
-- argument: 2.0 + 1 = 2.00 + 1, and the two statements store values = calls equal
create table "t" ("n" NUMERIC);
UPDATE t SET n = 2.0 RETURNING n + 1;
UPDATE t SET n = 2.00 RETURNING n + 1;
