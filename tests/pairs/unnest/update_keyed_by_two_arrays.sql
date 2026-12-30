-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: an UPDATE keyed by the rows of two arrays, the shape of a batch update (src/unnest.rs)
-- argument: `SELECT *` returns the call's two columns, which B names x and y
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
UPDATE t SET b = 'k' WHERE (id, a) IN (SELECT * FROM unnest($1::bigint[], $2::integer[]));
UPDATE t SET b = 'k' WHERE (id, a) IN (SELECT x, y FROM unnest($1::bigint[], $2::integer[]) AS u (x, y));
