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
-- origin: under ON CONFLICT a stored value is held to its spelling, and a value read from a
--   row has none to hold it to, so the pair is refused (docs/SOUNDNESS.md); max(a) and max(b)
--   are equal by = over the rows with a = b
-- witness: t = {(1, 0, '')}, u = {(2.0, 2.00)}: A leaves s = '2.0', B leaves s = '2.00'
create table "t" ("k" INTEGER PRIMARY KEY, "n" NUMERIC, "s" TEXT);
create table "u" ("a" NUMERIC, "b" NUMERIC);
INSERT INTO t (k, n) VALUES (1, (SELECT max(a) FROM u WHERE a = b)) ON CONFLICT (k) DO UPDATE SET s = excluded.n::text;
INSERT INTO t (k, n) VALUES (1, (SELECT max(b) FROM u WHERE a = b)) ON CONFLICT (k) DO UPDATE SET s = excluded.n::text;
