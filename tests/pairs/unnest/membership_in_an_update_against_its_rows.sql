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
-- origin: `= ANY` over a parameter's array, where only whether it is TRUE is read, is IN over the
--   rows of unnest of that array where the pair reads those rows (src/unnest.rs); an UPDATE's WHERE
--   is the condition of a WHEN by the time it is read, and a row is updated only where it is TRUE
-- argument: a row's id equals some element of the array exactly when it is IN the call's rows; over
--   a NULL array neither updates a row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
UPDATE t SET b = 'k' WHERE id = ANY($1::bigint[]) RETURNING id;
UPDATE t SET b = 'k' WHERE id IN (SELECT x FROM unnest($1::bigint[]) AS u (x)) RETURNING id;
