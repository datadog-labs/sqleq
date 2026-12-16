-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #382: COUNT of a parameter counts the rows where the parameter is not NULL, which is every row
--   or none
-- witness: t = {(1, 10), (2, NULL)}, $1 = NULL: A returns 0, B returns 2
CREATE TABLE t (id int PRIMARY KEY, a int);
SELECT COUNT($1::int) FROM t;
SELECT COUNT(*) FROM t;
