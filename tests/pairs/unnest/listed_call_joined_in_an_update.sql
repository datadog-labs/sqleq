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
-- argument: a row is updated, once, exactly where its id is an element of the array, however often
--   the element is there
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
UPDATE t SET b = 'k' FROM (SELECT unnest($1::bigint[]) AS k) AS s WHERE t.id = s.k;
UPDATE t SET b = 'k' WHERE id = ANY($1::bigint[]);
