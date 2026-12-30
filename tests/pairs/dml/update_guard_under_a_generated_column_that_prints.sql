-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: issue #534: a guard that skips rows already holding an equal value is no rewrite where
--   a generated column prints the value
-- witness: t = {(1, 2.00, '2.00')}: A leaves (1, 2.0, '2.0'), B leaves the row as it is
create table "t" ("k" INTEGER, "n" NUMERIC, "s" TEXT GENERATED ALWAYS AS (n::text) STORED);
UPDATE t SET n = 2.0 WHERE k = 1;
UPDATE t SET n = 2.0 WHERE k = 1 AND n IS DISTINCT FROM 2.0;
