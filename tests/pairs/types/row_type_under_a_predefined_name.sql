-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #549: a table's row type written through its schema, under a name PostgreSQL
--   predefines a type under, was read as a value of a type the frontend does not know, a scalar,
--   and QED, sqleq-solver and cvc5 proved the pair
-- witness: items = {(1, '(1,)')}: the row is neither NULL nor NOT NULL, so A returns nothing,
--   and B 1
CREATE TABLE public.point (x integer, y integer);
CREATE TABLE items (id integer PRIMARY KEY, p public.point);
SELECT id FROM items WHERE p IS NULL;
SELECT id FROM items WHERE NOT (p IS NOT NULL);
