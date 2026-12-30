-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #550: a column's type was followed to a domain's base by the last part of its
--   name, so the range s2.d was the integer the domain s1.d is over, whose = is identity, and
--   QED, sqleq-solver and cvc5 put one side of the join's equality in place of the other
-- witness: items = {(1, '[1.0,2.0)', '[1.00,2.00)')}: the two ranges are equal, and A returns
--   '[1.0,2.0)' where B returns '[1.00,2.00)'
CREATE DOMAIN s1.d AS integer;
CREATE TYPE s2.d AS RANGE (subtype = numeric);
CREATE TABLE items (id integer PRIMARY KEY, p s2.d, q s2.d);
SELECT a.p::text FROM items a JOIN items b ON a.p = b.q;
SELECT b.q::text FROM items a JOIN items b ON a.p = b.q;
