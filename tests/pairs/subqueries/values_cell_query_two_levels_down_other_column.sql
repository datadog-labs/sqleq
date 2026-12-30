-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: #546, with the list beside a table in a query that is itself under a row: the cell's query
--   was numbered from 0 there as well, and sqleq-solver proved the pair
-- witness: x = {(1, 1)}, u = {(5, 7)}: A yields (1, 5), B yields (1, 7)
create table "x" ("k" INTEGER, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
SELECT x.k, (SELECT max(c) FROM u, (VALUES (COALESCE((SELECT max(a) FROM u u2), 0))) AS w(c)) FROM x;
SELECT x.k, (SELECT max(c) FROM u, (VALUES (COALESCE((SELECT max(b) FROM u u2), 0))) AS w(c)) FROM x;
