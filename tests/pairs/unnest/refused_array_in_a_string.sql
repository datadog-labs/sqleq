-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-tables
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: an array written as a string cast to an array type is not read as its rows, and is
--   refused (src/unnest.rs)
-- witness: any database: A returns 1 and 2, B returns 1 and 3
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT x FROM unnest('{1,2}'::integer[]) AS u (x);
SELECT x FROM unnest('{1,3}'::integer[]) AS u (x);
