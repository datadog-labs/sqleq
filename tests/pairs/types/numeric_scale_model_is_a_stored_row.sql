-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect cvc5-bounded: model
-- expect lean: unsupported
-- cvc5-bound: 3
-- origin: issue #470: the pair differs, and sqleq-cvc5's model did not show it: a row whose
--   credits is 17/4, which PostgreSQL stores as 4, and on which both queries return nothing; the
--   model is now a row the column holds
-- witness: course = {('CS-101', 5)}: A yields CS-101 and B nothing

CREATE TABLE course (course_id VARCHAR(8) PRIMARY KEY, credits NUMERIC(2,0) CHECK (credits > 0));
SELECT course_id FROM course WHERE credits > 4 AND credits < 6;
SELECT course_id FROM course WHERE credits = 5 AND course_id <> 'CS-101';
