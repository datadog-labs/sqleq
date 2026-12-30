-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:parameter-misaligned
-- expect fuzz: not-comparable
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- binding: gather
-- origin: #431: a table named as a type Postgres predefines. Written through the table's schema,
--   the column's type is the table's row type, not the geometric point
-- witness: Postgres refuses to prepare the unnest side, whatever its arrays: public.point is a row
--   of two fields, so SELECT * has three columns for two targets (42601). The VALUES side inserts
--   its row: $1 = 1, $2 = '(2,3)' leaves (1, (2,3))
CREATE TABLE public.point (x int, y int);
CREATE TABLE items (id int PRIMARY KEY, p public.point);
INSERT INTO items (id, p) VALUES ($1, $2);
INSERT INTO items (id, p) SELECT * FROM unnest($1::int[], $2::public.point[]);
