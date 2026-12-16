-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:parameter-misaligned
-- expect fuzz: not-comparable
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect sqlsolver-jvm: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- binding: gather-computed
-- origin: #221: a computed column's array and a plain column's, handed to unnest in the other order
-- witness: $1 = 1, $2 = 2, $3 = -3, $4 = 4, $5 = 5, $6 = 6: A inserts (1, 2, 3) and (4, 5, 6); B is
--   given the arrays {1,4}, {2,5} and {3,6}, and inserts (1, 3, 2) and (4, 6, 5)
CREATE TABLE spans (id int PRIMARY KEY, lo int, hi int);
INSERT INTO spans (id, lo, hi) VALUES ($1, $2, abs($3)), ($4, $5, abs($6));
INSERT INTO spans (id, lo, hi) SELECT * FROM unnest($1::int[], $3::int[], $2::int[]);
