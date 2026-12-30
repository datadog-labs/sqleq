-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-tables
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a call of unnest over closed arrays that is an item of a select list is the same call in
--   that SELECT's FROM (src/unnest.rs); in each SELECT of a query by itself
-- argument: the derived table's rows are the elements of the array
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT s.x FROM (SELECT unnest($1::integer[]) AS x) AS s WHERE s.x > 0;
SELECT u.x FROM unnest($1::integer[]) AS u (x) WHERE u.x > 0;
