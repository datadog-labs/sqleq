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
-- origin: #431: a target column of a composite type. sqleq-lean proved the pair: the column is no
--   array, and pair[] against pair passes the comparison of element types
-- witness: Postgres refuses to prepare the unnest side, whatever its arrays: unnest in FROM returns
--   one column for each field of a composite element, so SELECT * has three columns for two
--   targets (42601). The VALUES side inserts its row: $1 = 1, $2 = '(2,3)' leaves (1, (2,3))
CREATE TYPE pair AS (a int, b int);
CREATE TABLE items (id int PRIMARY KEY, p pair);
INSERT INTO items (id, p) VALUES ($1, $2);
INSERT INTO items (id, p) SELECT * FROM unnest($1::int[], $2::pair[]);
