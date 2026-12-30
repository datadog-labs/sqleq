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
-- origin: a query in a VALUES cell that reads the enclosing row (#546): the two cells read two of its
--   columns, and each is numbered among the columns of that row
-- witness: x = {(1, 2)}, u = {(5, 1)}: A yields (1, 5), B yields (1, NULL)
create table "x" ("k" INTEGER, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
SELECT x.k, (SELECT c FROM (VALUES ((SELECT max(a) FROM u WHERE u.b = x.k))) AS w(c)) FROM x;
SELECT x.k, (SELECT c FROM (VALUES ((SELECT max(a) FROM u WHERE u.b = x.v))) AS w(c)) FROM x;
