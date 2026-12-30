-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-tables
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a call of unnest over closed arrays that is an item of a select list is the same call in
--   that SELECT's FROM (src/unnest.rs); DISTINCT reads the rows the call has returned
-- witness: $1 = {5,5}: A returns 5 once, B twice
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT DISTINCT unnest($1::integer[]) AS x;
SELECT x FROM unnest($1::integer[]) AS u (x);
