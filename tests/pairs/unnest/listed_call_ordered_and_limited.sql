-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-tables
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a call of unnest over closed arrays that is an item of a select list is the same call in
--   that SELECT's FROM (src/unnest.rs); ORDER BY and LIMIT read the rows the call has returned
-- argument: the two smallest elements of the array, under one ORDER BY
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT unnest($1::integer[]) AS x ORDER BY x LIMIT 2;
SELECT x FROM unnest($1::integer[]) AS u (x) ORDER BY x LIMIT 2;
