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
-- origin: a call of unnest over closed arrays that is an item of a select list is the same call in
--   that SELECT's FROM (src/unnest.rs); and `= ANY` over the array is membership in those rows
--   where only whether it is TRUE is read
-- argument: a row is deleted exactly where its id is an element of the array; over a NULL array
--   neither deletes a row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
DELETE FROM t WHERE EXISTS (SELECT 1 FROM (SELECT unnest($1::bigint[]) AS k) AS s WHERE s.k = t.id);
DELETE FROM t WHERE id = ANY($1::bigint[]);
