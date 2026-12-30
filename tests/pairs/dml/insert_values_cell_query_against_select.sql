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
-- origin: an INSERT whose VALUES row holds a query, against the same row as a FROM-less SELECT: one
--   plan since #546, where the list was a values node with a query in it that no prover reads
-- argument: VALUES (e1, e2) is SELECT e1, e2: one row of the same two values
create table "t" ("k" INTEGER, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
INSERT INTO t (k, v) VALUES (1, (SELECT max(a) FROM u));
INSERT INTO t (k, v) SELECT 1, (SELECT max(a) FROM u);
