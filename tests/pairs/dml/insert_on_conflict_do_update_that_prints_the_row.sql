-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: DO UPDATE reads the row an INSERT offers as excluded, by whatever its SET says: the
--   two rows are equal by =, and excluded.n::text is not
-- witness: t = {(1, 0, '')}: A leaves s = '2.0', B leaves s = '2.00'
create table "t" ("k" INTEGER PRIMARY KEY, "n" NUMERIC, "s" TEXT);
INSERT INTO t (k, n) VALUES (1, 2.0) ON CONFLICT (k) DO UPDATE SET s = excluded.n::text;
INSERT INTO t (k, n) VALUES (1, 2.00) ON CONFLICT (k) DO UPDATE SET s = excluded.n::text;
