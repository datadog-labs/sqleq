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
-- origin: rows that hold a query, under one ON CONFLICT clause: the rows are compared in their order,
--   each cell where its row stands (#546), and the two statements offer the same rows
-- argument: both offer (1, max(a)) and then (2, 5), under the same clause
create table "t" ("k" INTEGER PRIMARY KEY, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
INSERT INTO t (k, v) VALUES (1, (SELECT max(a) FROM u)), (2, 5) ON CONFLICT (k) DO NOTHING;
INSERT INTO t (v, k) VALUES ((SELECT max(u.a) FROM u), 1), (4 + 1, 2) ON CONFLICT (k) DO NOTHING;
