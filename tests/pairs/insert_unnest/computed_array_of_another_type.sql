-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:parameter-misaligned
-- expect fuzz: counterexample-gather
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect sqlsolver-jvm: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- binding: gather-computed
-- origin: #221: a computed VALUES cell whose unnest array is of another type than its column
-- witness: $1 = 1, $2 = 3, $3 = 2, $4 = 5: A inserts two rows; B is rejected with 42804 whatever
--   its arrays hold, because its second column is text and expires_at is timestamptz
CREATE TABLE t (id int PRIMARY KEY, expires_at timestamptz);
INSERT INTO t (id, expires_at) VALUES ($1, now() + make_interval(days := $2)), ($3, now() + make_interval(days := $4));
INSERT INTO t (id, expires_at) SELECT * FROM unnest($1::int[], $2::text[]);
