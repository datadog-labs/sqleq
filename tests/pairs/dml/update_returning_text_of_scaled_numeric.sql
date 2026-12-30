-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: the control of issue #534's fix: a numeric(10,2) column stores one spelling of each value
-- argument: both sides store 2.00, which is what the RETURNING expression reads
create table "t" ("n" NUMERIC(10,2));
UPDATE t SET n = 2.0 RETURNING n::text;
UPDATE t SET n = 2.00 RETURNING n::text;
