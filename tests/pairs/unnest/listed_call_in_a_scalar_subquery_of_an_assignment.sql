-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: nondet-skip
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a call of unnest over closed arrays that is an item of a select list is the same call in
--   that SELECT's FROM (src/unnest.rs); a query within a SET is a query, and the call in its list
--   is read
-- argument: the two subqueries return the same row: the smallest element of the array, or none
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
UPDATE t SET a = (SELECT unnest($1::integer[]) AS x ORDER BY x LIMIT 1) WHERE id = $2;
UPDATE t SET a = (SELECT x FROM unnest($1::integer[]) AS u (x) ORDER BY x LIMIT 1) WHERE id = $2;
