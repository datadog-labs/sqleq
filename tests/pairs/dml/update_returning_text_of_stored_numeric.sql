-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: issue #534: the two stored values are equal by =, the RETURNING list was dropped as one
--   both sides share, and cvc5 proved the pair
-- witness: t = {(NULL)}: A returns '2.0', B returns '2.00'
create table "t" ("n" NUMERIC);
UPDATE t SET n = 2.0 RETURNING n::text;
UPDATE t SET n = 2.00 RETURNING n::text;
