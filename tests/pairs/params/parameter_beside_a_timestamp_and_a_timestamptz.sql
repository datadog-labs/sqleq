-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #584: Postgres types an untyped $1 at its first use, as a timestamp in A, which
--   drops the offset of the value, and as a timestamp with time zone in B, which reads it
-- witness: t = {(1, 2024-01-01 00:00, 2024-01-02 10:00+00)}, $1 = '2024-01-02 12:00+05',
--   TimeZone UTC: A returns 1 ($1 is 12:00) and B returns no row ($1 is 07:00 UTC)
CREATE TABLE t (id bigint PRIMARY KEY, ts timestamp, tz timestamptz);
SELECT id FROM t WHERE ts < $1 AND tz < $1;
SELECT id FROM t WHERE tz < $1 AND ts < $1;
