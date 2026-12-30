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
-- origin: issue #549, the other reading of the name: written bare, point is the geometric type,
--   which PostgreSQL finds in pg_catalog before it looks for the table's row type
-- argument: a point is one value, NOT NULL exactly where it is not NULL
CREATE TABLE point (x integer, y integer);
CREATE TABLE items (id integer PRIMARY KEY, p point);
SELECT id FROM items WHERE p IS NULL;
SELECT id FROM items WHERE NOT (p IS NOT NULL);
