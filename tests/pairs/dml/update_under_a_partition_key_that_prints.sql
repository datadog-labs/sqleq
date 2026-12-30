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
-- origin: issue #539: the rows were compared as pt's, where 2.0 = 2.00, and the partition key
--   reads the stored value as it is spelled
-- witness: pt = {(1, 2.0)}: A leaves the row in pt_a, B moves it to pt_b
create table "pt" ("k" INTEGER, "n" NUMERIC) PARTITION BY LIST ((n::text));
create table "pt_a" PARTITION OF pt FOR VALUES IN ('2.0');
create table "pt_b" PARTITION OF pt FOR VALUES IN ('2.00');
create table "pt_d" PARTITION OF pt DEFAULT;
UPDATE pt SET n = 2.0 WHERE k = 1;
UPDATE pt SET n = 2.00 WHERE k = 1;
