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
-- origin: #546: the query in a VALUES cell was numbered from 0, onto the columns of the row that
--   encloses the list, so max(a) and max(b) both read x's columns and sqleq-solver and QED
--   proved the pair
-- witness: x = {(1, 1)}, u = {(5, 7)}: A yields (1, 5), B yields (1, 7)
create table "x" ("k" INTEGER, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
SELECT x.k, (SELECT c FROM (VALUES (COALESCE((SELECT max(a) FROM u), 0))) AS w(c)) FROM x;
SELECT x.k, (SELECT c FROM (VALUES (COALESCE((SELECT max(b) FROM u), 0))) AS w(c)) FROM x;
