-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #536: a value read from a row has no spelling to hold it to, so a pair that
--   stores one in a key a foreign key acts on is refused (docs/SOUNDNESS.md)
-- witness: p = {(3.0, 3.00)}, c = {(1, 3.0)}: A leaves c as it is, B leaves (1, NULL)
create table "p" ("n" NUMERIC PRIMARY KEY, "m" NUMERIC);
create table "c" ("id" INTEGER, "n" NUMERIC REFERENCES p (n) ON UPDATE SET NULL);
UPDATE p SET n = n WHERE n = m;
UPDATE p SET n = m WHERE n = m;
