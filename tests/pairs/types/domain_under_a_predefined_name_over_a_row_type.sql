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
-- origin: issue #549: a domain under a name PostgreSQL predefines a type under is not followed
--   to its base, and kept its name, a type the frontend does not know, where it is over a row
--   type and the column names it through its schema
-- witness: items = {(1, '(1,)')}: the row is neither NULL nor NOT NULL, so A returns nothing,
--   and B 1
CREATE TYPE pair AS (x integer, y integer);
CREATE DOMAIN public.circle AS pair;
CREATE TABLE items (id integer PRIMARY KEY, p public.circle);
SELECT id FROM items WHERE p IS NULL;
SELECT id FROM items WHERE NOT (p IS NOT NULL);
