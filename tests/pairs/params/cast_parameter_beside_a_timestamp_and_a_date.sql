-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #584: a parameter the query casts is of the cast's type in both statements:
--   $1::date makes $1 a date beside the timestamp, as d does, whichever comes first
-- argument: the two conjuncts in the other order, and $1 is a date in both
CREATE TABLE t (id bigint PRIMARY KEY, d date, ts timestamp);
SELECT id FROM t WHERE ts >= $1::date AND d = $1;
SELECT id FROM t WHERE d = $1 AND ts >= $1::date;
