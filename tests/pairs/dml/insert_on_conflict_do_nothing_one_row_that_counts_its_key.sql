-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: one row a statement is enough for two rows that differ to leave one table, where a cell
--   reads the target: cvc5's model of the two rows was called exact
-- argument: where the table has a row with k = 1 both rows collide with it and are dropped, and
--   where it has none the count is 0
create table "t" ("k" INTEGER NOT NULL, "v" BIGINT, unique ("k"));
INSERT INTO t (k, v) VALUES (1, (SELECT count(*) FROM t WHERE k = 1)) ON CONFLICT (k) DO NOTHING;
INSERT INTO t (k, v) VALUES (1, 0) ON CONFLICT (k) DO NOTHING;
