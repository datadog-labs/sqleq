-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: issue #378: COALESCE(ts, tz) was typed opaque with its arguments left as written, so the timestamp and the timestamptz, both TIMESTAMP in the plan, met with no conversion between them and sqleq-cvc5 proved the pair
-- witness: SET timezone = 'America/New_York'; t = {(7, '2021-03-14 02:30:00', '2021-03-14 03:30:00', NULL)}: 02:30 does not exist that day and is read as 03:30 EDT, so A returns 7 and B no row
CREATE TABLE t (a INTEGER, ts TIMESTAMP, ts2 TIMESTAMP, tz TIMESTAMPTZ);
SELECT a FROM t WHERE COALESCE(ts, tz) = COALESCE(ts2, tz) AND tz IS NULL;
SELECT a FROM t WHERE ts = ts2 AND tz IS NULL;
