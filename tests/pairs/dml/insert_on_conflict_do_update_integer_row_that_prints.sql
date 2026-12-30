-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: the control of insert_on_conflict_do_update_that_prints_the_row.sql: an integer has
--   one spelling, so the rows are compared by value under the clause as well
-- argument: both offer the row (k = 1, v = 2), and excluded.v::text is '2' for both
create table "t" ("k" INTEGER PRIMARY KEY, "v" INTEGER, "s" TEXT);
INSERT INTO t (k, v) VALUES (1, 1 + 1) ON CONFLICT (k) DO UPDATE SET s = excluded.v::text;
INSERT INTO t (v, k) VALUES (2, 1) ON CONFLICT (k) DO UPDATE SET s = excluded.v::text;
