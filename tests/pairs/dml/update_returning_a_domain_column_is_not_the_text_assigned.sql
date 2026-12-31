-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two RETURNING lists that differ are each read as the query they are, over the rows the
--   statement returns from (docs/SOUNDNESS.md, "Two `RETURNING` lists that differ are two
--   queries"); the near miss: a column of a domain holds what the domain's own type stores, and a
--   varchar(3) stores 'ab   ' as 'ab '
-- witness: w = {(1, 'x')}, $1 = 1: both store 'ab ' in s; A returns 'ab ' and B returns 'ab   '
CREATE DOMAIN code AS varchar(3);
CREATE TABLE w (id bigint PRIMARY KEY, s code);
UPDATE w SET s = 'ab   ' WHERE id = $1 RETURNING s;
UPDATE w SET s = 'ab   ' WHERE id = $1 RETURNING 'ab   ';
