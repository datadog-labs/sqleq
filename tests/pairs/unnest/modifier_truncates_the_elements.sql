-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-tables
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a type modifier is part of what a cast to an array type does to each element, so it is
--   part of the call's name (src/unnest.rs)
-- witness: $1 = {'abcdef'}: A returns 'abc', B returns 'abcdef'
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT u FROM unnest($1::varchar(3)[]) AS u;
SELECT u FROM unnest($1::varchar[]) AS u;
