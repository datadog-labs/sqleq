-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: an INSERT with an ON CONFLICT clause is compared by its rows in order, which only a
--   VALUES list or a source of one row states; a query's rows come in the order the database
--   reads them in, and the ORDER BY it ends in is not part of the bag it is compared as
--   (docs/SOUNDNESS.md)
-- witness: t = {}, u = {(1, 1), (1, 2)}: A leaves (1, 1), B leaves (1, 2)
create table "t" ("k" INTEGER, "v" INTEGER, unique ("k"));
create table "u" ("k" INTEGER, "v" INTEGER);
INSERT INTO t (k, v) SELECT k, v FROM u ORDER BY v ON CONFLICT (k) DO NOTHING;
INSERT INTO t (k, v) SELECT k, v FROM u ORDER BY v DESC ON CONFLICT (k) DO NOTHING;
