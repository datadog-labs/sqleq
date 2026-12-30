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
-- origin: issue #534: the generated column was projected as the value it had, and Postgres
--   computes it anew from the stored value
-- witness: t = {(NULL, NULL)}: A leaves (2.0, '2.0'), B leaves (2.00, '2.00')
create table "t" ("n" NUMERIC, "s" TEXT GENERATED ALWAYS AS (n::text) STORED);
UPDATE t SET n = 2.0;
UPDATE t SET n = 2.00;
