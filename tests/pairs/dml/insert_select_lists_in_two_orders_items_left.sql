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
-- catalog: inferred-seeded
-- origin: the near miss of insert_select_lists_in_two_orders.sql: the lists are swapped and the
--   items are not
-- witness: t = {}, u = {(1, 2)}, $1 = 0: A adds (1, 2), B adds (2, 1)
create table "t" ("id" INTEGER, "a" INTEGER);
create table "u" ("x" INTEGER, "y" INTEGER);
INSERT INTO t (id, a) SELECT DISTINCT x, y FROM u WHERE x > $1;
INSERT INTO t (a, id) SELECT DISTINCT x, y FROM u WHERE x > $1;
