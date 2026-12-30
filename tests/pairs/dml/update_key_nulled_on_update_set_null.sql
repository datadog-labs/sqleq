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
-- origin: issue #536: Postgres takes a referenced key to have changed when its bytes have, so B
--   runs the foreign key's action and A does not; the pair was compared on p alone
-- witness: p = {(3.0)}, c = {(1, 3.0)}: A leaves c as it is, B leaves (1, NULL)
create table "p" ("n" NUMERIC PRIMARY KEY);
create table "c" ("id" INTEGER, "n" NUMERIC REFERENCES p (n) ON UPDATE SET NULL);
UPDATE p SET n = 3.0 WHERE n = 3;
UPDATE p SET n = 3.00 WHERE n = 3;
