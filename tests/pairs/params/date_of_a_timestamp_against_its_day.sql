-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #584: a parameter the query casts is of the cast's type in both statements,
--   whatever is beside it: ts >= $1::date compares the timestamp with a date, and ts::date = $1
--   makes $1 a date as well, so the pair lowers; the two differ at infinity, which no day is
--   after
-- witness: t = {(1, infinity)}, $1 = 'infinity': A returns 1 (the date of infinity is infinity)
--   and B returns no row (infinity is not before infinity + 1, which is infinity)
CREATE TABLE t (id bigint PRIMARY KEY, ts timestamp);
SELECT id FROM t WHERE ts::date = $1;
SELECT id FROM t WHERE ts >= $1::date AND ts < $1::date + 1;
