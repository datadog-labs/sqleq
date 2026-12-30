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
-- origin: a call of unnest over closed arrays that is an item of a select list is the same call in
--   that SELECT's FROM (src/unnest.rs); the calls of one list are one call over all their arrays
-- argument: the rows are (1, 'x') and (2, NULL): the second array has run out at the second
--   position
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT unnest(ARRAY[1, 2]) AS p, unnest(ARRAY['x']) AS q;
SELECT * FROM (VALUES (1, 'x'), (2, NULL)) AS v (p, q);
