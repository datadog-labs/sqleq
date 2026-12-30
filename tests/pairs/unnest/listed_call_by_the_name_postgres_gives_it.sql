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
--   that SELECT's FROM (src/unnest.rs); an item without an alias keeps the name Postgres gives it,
--   unnest
-- argument: the derived table has one column, named unnest, whose rows are the elements of the
--   array
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT s.unnest FROM (SELECT unnest($1::integer[])) AS s;
SELECT x FROM unnest($1::integer[]) AS u (x);
