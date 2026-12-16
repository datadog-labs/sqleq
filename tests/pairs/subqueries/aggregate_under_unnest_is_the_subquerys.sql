-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #434: IN (SELECT unnest(A)) was rewritten to = ANY(A) with an aggregate in A, which took
--   the aggregate out of the subquery it is computed in, and the pair was called one query
-- witness: t = {(2, 1), (2, 2)}: the subquery's count(*) is 1, the one row of a SELECT with no FROM,
--   and the HAVING's is the group's 2, so A returns nothing and B returns 2
CREATE TABLE t (g int, v int);
SELECT g FROM t GROUP BY g HAVING g IN (SELECT unnest(ARRAY[count(*)]));
SELECT g FROM t GROUP BY g HAVING g = ANY (ARRAY[count(*)]);
