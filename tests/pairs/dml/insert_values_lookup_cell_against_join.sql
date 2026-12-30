-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: unsupported
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a lookup written as a query in a VALUES cell against the same lookup as the INSERT's
--   source: the cell is NULL where the lookup finds no row, and the source is no row
-- witness: t = {}, u = {}, $1 = 1, $2 = 1: A adds (1, NULL), B adds no row
create table "t" ("k" INTEGER, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
INSERT INTO t (k, v) VALUES ($1, (SELECT a FROM u WHERE b = $2));
INSERT INTO t (k, v) SELECT $1, u.a FROM u WHERE u.b = $2;
