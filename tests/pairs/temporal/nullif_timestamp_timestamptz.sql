-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #378: NULLIF(ts, tz) compared a timestamp with a timestamptz with no conversion between them, so both provers read ts = tz and ts2 = tz over one domain, concluded ts = ts2 and proved the filter empty
-- witness: SET timezone = 'America/New_York'; t = {(7, '2021-03-14 02:30:00', '2021-03-14 03:30:00', '2021-03-14 07:30:00+00')}: both local times are the instant tz names and they still differ, so A returns 7 and B no row
CREATE TABLE t (a INTEGER, ts TIMESTAMP, ts2 TIMESTAMP, tz TIMESTAMPTZ);
SELECT a FROM t WHERE NULLIF(ts, tz) IS NULL AND NULLIF(ts2, tz) IS NULL AND ts <> ts2;
SELECT a FROM t WHERE false;
