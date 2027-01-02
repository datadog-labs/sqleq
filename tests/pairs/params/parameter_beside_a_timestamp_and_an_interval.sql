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
-- origin: issue #584: Postgres converts between no timestamp and interval, so a statement that
--   typed $1 from the interval would fail at ts >= $1; in one that runs $1 is a timestamp
-- argument: the second conjunct with its operands the other way round
CREATE TABLE t (id bigint PRIMARY KEY, ts timestamp);
SELECT id FROM t WHERE ts >= $1 AND ts < $1 + interval '1 day';
SELECT id FROM t WHERE ts >= $1 AND $1 + interval '1 day' > ts;
