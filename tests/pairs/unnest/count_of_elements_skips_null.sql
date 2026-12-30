-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-tables
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: an alias with no column list names the one column of a call of one array, a value that
--   may be NULL (src/unnest.rs)
-- witness: $1 = {1, NULL}: A returns 2, B returns 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT count(*) FROM unnest($1::integer[]) AS u;
SELECT count(u) FROM unnest($1::integer[]) AS u;
