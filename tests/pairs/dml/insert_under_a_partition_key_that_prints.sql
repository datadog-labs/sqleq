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
-- origin: issue #539: an INSERT's row goes to the partition its spelling names
-- witness: any pt: A adds a row to pt_a, B adds one to pt_b
create table "pt" ("k" INTEGER, "n" NUMERIC) PARTITION BY LIST ((n::text));
create table "pt_a" PARTITION OF pt FOR VALUES IN ('2.0');
create table "pt_b" PARTITION OF pt FOR VALUES IN ('2.00');
create table "pt_d" PARTITION OF pt DEFAULT;
INSERT INTO pt (k, n) VALUES (1, 2.0);
INSERT INTO pt (k, n) VALUES (1, 2.00);
