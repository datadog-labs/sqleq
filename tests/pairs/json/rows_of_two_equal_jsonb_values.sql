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
-- origin: issue #315: the array of a set-returning function's rows is a function of its argument, and
--   two jsonb values that are equal need not have the same rows. Without the refusal of a jsonb value
--   read by a symbol, the two sides are one term under labels = other
-- witness: docs = {(1, '1.0', '[1.0]', '[1.00]')}: the two arrays are equal, and their elements are
--   the texts '1.0' and '1.00', so A returns 1 and B nothing
CREATE TABLE docs (id int PRIMARY KEY, status text, labels jsonb, other jsonb);
SELECT id FROM docs WHERE labels = other AND status IN (SELECT jsonb_array_elements_text(labels));
SELECT id FROM docs WHERE labels = other AND status IN (SELECT jsonb_array_elements_text(other));
