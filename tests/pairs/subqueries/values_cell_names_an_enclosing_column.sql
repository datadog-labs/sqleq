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
-- origin: a VALUES cell may name a column of an enclosing row (#546): the list is the UNION ALL of
--   its rows, each read where the list stands. It was refused as an unresolved column
-- argument: v IN (k, 1) is v = k OR v = 1, with the same NULLs: both are NULL or false where
--   neither equality is true, and the filter keeps neither
create table "x" ("k" INTEGER, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
SELECT x.k FROM x WHERE x.v IN (VALUES (x.k), (1));
SELECT x.k FROM x WHERE x.v = x.k OR x.v = 1;
