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
-- origin: issue #534: a partition computes the generated column by an expression of its own
-- witness: p = {(1, 1, '1')}: A leaves (1, 2.0, '2.0'), B leaves (1, 2.00, '2.00')
create table "p" ("k" INTEGER, "n" NUMERIC, "s" TEXT GENERATED ALWAYS AS ('x') STORED) PARTITION BY LIST (k);
create table "p1" PARTITION OF p (s GENERATED ALWAYS AS (n::text) STORED) FOR VALUES IN (1);
UPDATE p SET n = 2.0;
UPDATE p SET n = 2.00;
