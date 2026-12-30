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
-- origin: issue #536: the pair was compared on p alone, where 3.0 = 3.00, and the foreign key
--   copies the new key as it is spelled into c, where a generated column prints it
-- witness: p = {(1)}, c = {(1, '1')}: A leaves (3.0, '3.0') in c, B leaves (3.00, '3.00')
create table "p" ("n" NUMERIC PRIMARY KEY);
create table "c" ("n" NUMERIC REFERENCES p (n) ON UPDATE CASCADE, "s" TEXT GENERATED ALWAYS AS (n::text) STORED);
UPDATE p SET n = 3.0 WHERE n = 1;
UPDATE p SET n = 3.00 WHERE n = 1;
