-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-tables
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a call of unnest over closed arrays that is an item of a select list is the same call in
--   that SELECT's FROM (src/unnest.rs); the rows of a call over one array twice are a table whose
--   two columns the plan does not hold to each other
-- argument: the array beside itself, position by position, is each element twice in a row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT unnest($1::integer[]) AS x, unnest($1::integer[]) AS y;
SELECT x, x AS y FROM unnest($1::integer[]) AS u (x);
