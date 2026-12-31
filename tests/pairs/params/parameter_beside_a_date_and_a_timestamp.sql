-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #584: Postgres types an untyped $1 at its first use, as a date in A and as a
--   timestamp in B, and converts between the two where they meet; the plan typed $1 as a date
--   for both, and both provers proved the pair
-- witness: t = {(1, 2024-01-02, 2024-01-01 00:00)}, $1 = '2024-01-02 12:00': A returns no row
--   (as a date $1 is the day, which d is not before) and B returns 1
CREATE TABLE t (id bigint PRIMARY KEY, d date, ts timestamp);
SELECT id FROM t WHERE d < $1 AND ts < $1;
SELECT id FROM t WHERE ts < $1 AND d < $1;
