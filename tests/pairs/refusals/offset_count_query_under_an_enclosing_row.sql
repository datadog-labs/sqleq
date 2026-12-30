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
-- origin: #547 for an OFFSET: see limit_count_query_under_an_enclosing_row.sql
-- witness: x = {(1, 1)}, u = {(1, 0)}: A yields (1, 0), B yields (1, 1)
create table "x" ("k" INTEGER, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
SELECT x.k, (SELECT count(*) FROM (SELECT a FROM u OFFSET (SELECT max(a) FROM u u2)) s) FROM x;
SELECT x.k, (SELECT count(*) FROM (SELECT a FROM u OFFSET (SELECT max(b) FROM u u2)) s) FROM x;
