-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:parameter-misaligned
-- expect fuzz: nondet-skip
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect sqlsolver-jvm: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- binding: gather-computed
-- origin: #221: a computed VALUES cell that calls nextval is refused, since the cell does more than
--   compute its value
-- argument: given the two values the cells evaluated to, the unnest side inserts the same two rows.
--   The VALUES side also advances the sequence, which the claim does not compare (as in
--   nextval_explicit.sql); Lean refuses the pair because a call that advances a sequence inside
--   a computed cell has none of the guards a nextval cell of its own has.
CREATE SEQUENCE s;
CREATE TABLE t (id int PRIMARY KEY, expires_at timestamptz);
INSERT INTO t (id, expires_at) VALUES ($1, now() + make_interval(days := nextval('s')::int)), ($2, now() + make_interval(days := nextval('s')::int));
INSERT INTO t (id, expires_at) SELECT * FROM unnest($1::int[], $2::timestamptz[]);
