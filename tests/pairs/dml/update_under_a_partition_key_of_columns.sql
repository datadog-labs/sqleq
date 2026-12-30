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
-- origin: issue #539, the control: a key of plain columns puts a row where its values say
-- argument: 2.0 = 2.00, so both rows are in the partition FROM (0) TO (5), and equal by =
create table "pt" ("k" INTEGER, "n" NUMERIC) PARTITION BY RANGE (n);
create table "pt_a" PARTITION OF pt FOR VALUES FROM (0) TO (5);
create table "pt_b" PARTITION OF pt FOR VALUES FROM (5) TO (10);
UPDATE pt SET n = 2.0 WHERE k = 1;
UPDATE pt SET n = 2.00 WHERE k = 1;
