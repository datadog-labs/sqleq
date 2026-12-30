-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: `= ANY` over an array is tied to the rows of unnest of that array alone, and not to a
--   column of a call over more arrays (src/unnest.rs): a pair the plan cannot decide
-- argument: the first column of the call's rows is the elements of $1 and then NULLs where $2 is
--   longer, and a NULL makes no IN true
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE a = ANY($1::integer[]) AND $2::text[] IS NOT NULL;
SELECT id FROM t WHERE a IN (SELECT x FROM unnest($1::integer[], $2::text[]) AS u (x, y)) AND $2::text[] IS NOT NULL;
