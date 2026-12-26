-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect cvc5-bounded: no-model
-- expect lean: unsupported
-- cvc5-bound: 3
-- origin: issue #470: the plan says REAL of credits and nothing of its scale, and sqleq-cvc5
--   answered `model` with a row whose credits is 19/4, which PostgreSQL stores as 5; the plan now
--   says what the column's declared type holds, and the problem is asked again with every row
--   held to it
-- argument: a NUMERIC(2,0) column stores whole numbers only, since PostgreSQL rounds a value to
--   the scale as it stores it, so a credits above 4 is at least 5

CREATE TABLE course (course_id VARCHAR(8) PRIMARY KEY, credits NUMERIC(2,0));
SELECT course_id FROM course WHERE credits > 4;
SELECT course_id FROM course WHERE credits >= 5;
