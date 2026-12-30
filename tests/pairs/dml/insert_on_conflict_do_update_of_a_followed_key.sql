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
-- origin: DO UPDATE writes over a row, and Postgres takes a referenced key to have changed
--   when its bytes have (issue #536): B stores 2.00 over 2.0 and runs the foreign key's action,
--   A stores 2.0 and does not; c is not compared
-- witness: p = {(1, 2.0)}, c = {(1, 2.0)}: A leaves c as it is, B leaves (1, NULL)
create table "p" ("k" INTEGER PRIMARY KEY, "n" NUMERIC UNIQUE);
create table "c" ("k" INTEGER, "n" NUMERIC REFERENCES p (n) ON UPDATE SET NULL);
INSERT INTO p (k, n) VALUES (1, 2.0) ON CONFLICT (k) DO UPDATE SET n = excluded.n;
INSERT INTO p (k, n) VALUES (1, 2.00) ON CONFLICT (k) DO UPDATE SET n = excluded.n;
