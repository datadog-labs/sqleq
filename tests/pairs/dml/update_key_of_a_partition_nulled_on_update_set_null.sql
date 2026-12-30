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
-- origin: issue #536: the key references the partition p1, whose rows an UPDATE of p writes
-- witness: p = {(1, 3.0)}, c = {(1, 3.0)}: A leaves c as it is, B leaves (NULL, NULL)
create table "p" ("k" INTEGER, "n" NUMERIC, PRIMARY KEY (k, n)) PARTITION BY LIST (k);
create table "p1" PARTITION OF p FOR VALUES IN (1);
create table "c" ("k" INTEGER, "n" NUMERIC, FOREIGN KEY (k, n) REFERENCES p1 (k, n) ON UPDATE SET NULL);
UPDATE p SET n = 3.0 WHERE k = 1;
UPDATE p SET n = 3.00 WHERE k = 1;
