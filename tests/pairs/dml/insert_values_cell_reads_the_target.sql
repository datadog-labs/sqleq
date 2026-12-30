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
-- origin: a query in a VALUES cell that reads the table the INSERT writes: every cell reads the table
--   as it was before the statement, so the second row does not see the first
-- argument: with m the greatest key before the statement (0 where there is none), both add
--   (m + 1, 1) and (m + 2, 2)
create table "t" ("k" INTEGER PRIMARY KEY, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
INSERT INTO t (k, v) VALUES ((SELECT COALESCE(max(k), 0) + 1 FROM t), 1), ((SELECT COALESCE(max(k), 0) + 2 FROM t), 2);
INSERT INTO t (k, v) VALUES ((SELECT COALESCE(max(t.k), 0) + 1 FROM t), 1), ((SELECT 2 + COALESCE(max(t.k), 0) FROM t), 2);
