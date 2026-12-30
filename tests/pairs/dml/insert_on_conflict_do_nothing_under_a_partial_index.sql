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
-- origin: an ON CONFLICT clause makes an INSERT read the rows it is given, and the index it
--   arbitrates by may cover the rows a predicate picks: the two lists of rows are equal by =,
--   and the index holds a row whose n prints as 2.0 and not one whose n prints as 2.00
-- witness: t = {}: A stores (1, 2.0) and drops its second row, B stores both rows
create table "t" ("k" INTEGER, "n" NUMERIC);
create unique index "t_k" on "t" (k) where n::text = '2.0';
INSERT INTO t (k, n) VALUES (1, 2.0), (1, 2.0) ON CONFLICT DO NOTHING;
INSERT INTO t (k, n) VALUES (1, 2.0), (1, 2.00) ON CONFLICT DO NOTHING;
