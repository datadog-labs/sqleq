-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:parameter-misaligned
-- expect fuzz: not-comparable
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: proved-gather
-- binding: gather
-- origin: #431: the control of row_type_column_through_a_schema.sql. Postgres looks an unqualified
--   type name up in pg_catalog first, so beside a table named point a column written point is
--   still the geometric type, one value in one column, and the pair is an ordinary gather pair
-- argument: p is pg_catalog.point on both sides (format_type says so on PostgreSQL 17.11), so the
--   unnest side's second array holds points and yields one column. Given the VALUES row as its
--   arrays, it inserts that row: $1 = 1, $2 = '(2,3)' against {1}, {"(2,3)"} both leave (1, (2,3))
CREATE TABLE point (x int, y int);
CREATE TABLE items (id int PRIMARY KEY, p point);
INSERT INTO items (id, p) VALUES ($1, $2);
INSERT INTO items (id, p) SELECT * FROM unnest($1::int[], $2::point[]);
