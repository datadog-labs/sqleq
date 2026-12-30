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
-- origin: issue #539: the key that prints is a partition's own, which the catalog does not
--   follow from pt; any key in the DDL that is an expression counts for every partitioned table
-- witness: pt = {(1, 2.0)}: A leaves the row in pt1_a, B moves it to pt1_b
create table "pt" ("k" INTEGER, "n" NUMERIC) PARTITION BY LIST (k);
create table "pt1" PARTITION OF pt FOR VALUES IN (1) PARTITION BY LIST ((n::text));
create table "pt1_a" PARTITION OF pt1 FOR VALUES IN ('2.0');
create table "pt1_b" PARTITION OF pt1 FOR VALUES IN ('2.00');
create table "pt1_d" PARTITION OF pt1 DEFAULT;
UPDATE pt SET n = 2.0 WHERE k = 1;
UPDATE pt SET n = 2.00 WHERE k = 1;
