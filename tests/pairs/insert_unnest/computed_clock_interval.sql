-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:parameter-misaligned
-- expect fuzz: not-comparable
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect sqlsolver-jvm: no-plan
-- expect cvc5: no-plan
-- expect lean: proved-gather-computed
-- binding: gather-computed
-- origin: #221: a VALUES cell computed from a parameter and the statement clock, against an unnest side
--   that supplies the column's array itself

-- The unnest side's second array is what the two cells evaluated to. The parameters the cells
-- read ($2, $4) reach the unnest side only through those values.
CREATE TABLE t (id int PRIMARY KEY, expires_at timestamptz);
INSERT INTO t (id, expires_at) VALUES ($1, now() + make_interval(days := $2)), ($3, now() + make_interval(days := $4));
INSERT INTO t (id, expires_at) SELECT * FROM unnest($1::int[], $2::timestamptz[]);
