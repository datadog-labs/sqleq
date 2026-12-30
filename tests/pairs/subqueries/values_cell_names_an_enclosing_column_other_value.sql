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
-- origin: the near miss of values_cell_names_an_enclosing_column.sql: the second row is another value
-- witness: x = {(1, 2)}: A yields no row, B yields (1)
create table "x" ("k" INTEGER, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
SELECT x.k FROM x WHERE x.v IN (VALUES (x.k), (1));
SELECT x.k FROM x WHERE x.v = x.k OR x.v = 2;
