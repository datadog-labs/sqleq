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
--   that SELECT's FROM (src/unnest.rs); the calls of one list are one call over all their arrays
-- argument: the calls of a list return their rows side by side, by position, NULL where an array is
--   shorter: the rows of unnest over the arrays together
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT unnest($1::integer[]), unnest($2::text[]);
SELECT * FROM unnest($1::integer[], $2::text[]);
