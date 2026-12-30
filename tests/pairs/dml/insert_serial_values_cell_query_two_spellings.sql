-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- origin: rows that hold a query, into a table whose sequence column both statements leave out: the
--   rows are compared in their order, and each takes the same draw
-- argument: both add (1, max(a)) and then (2, 5), so the first draw goes to k = 1 in both
create table "t" ("id" SERIAL, "k" INTEGER, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
INSERT INTO t (k, v) VALUES (1, (SELECT max(a) FROM u)), (2, 5);
INSERT INTO t (v, k) VALUES ((SELECT max(u.a) FROM u), 1), (5, 2);
