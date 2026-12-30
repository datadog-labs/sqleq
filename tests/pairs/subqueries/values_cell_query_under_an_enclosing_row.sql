-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: the control of values_cell_query_under_an_enclosing_row_other_column.sql: a one-row list is
--   the FROM-less SELECT of its cells, so the cell's value is the value written in its place
-- argument: the derived table holds one row, whose column is the cell, so the scalar subquery
--   over it is the cell's value for every row of x
create table "x" ("k" INTEGER, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
SELECT x.k, (SELECT c FROM (VALUES (COALESCE((SELECT max(a) FROM u), 0))) AS w(c)) FROM x;
SELECT x.k, COALESCE((SELECT max(a) FROM u), 0) FROM x;
