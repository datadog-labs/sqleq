-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: nondet-skip
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: #547: the query in a LIMIT count was numbered from 0, onto the columns of the enclosing
--   row, and QED proved the pair, as it does numbered right. A count that holds a query is
--   refused under an enclosing query (docs/SOUNDNESS.md)
-- witness: x = {(1, 1)}, u = {(1, 0)}: A yields (1, 1), B yields (1, 0)
create table "x" ("k" INTEGER, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
SELECT x.k, (SELECT count(*) FROM (SELECT a FROM u LIMIT (SELECT max(a) FROM u u2)) s) FROM x;
SELECT x.k, (SELECT count(*) FROM (SELECT a FROM u LIMIT (SELECT max(b) FROM u u2)) s) FROM x;
