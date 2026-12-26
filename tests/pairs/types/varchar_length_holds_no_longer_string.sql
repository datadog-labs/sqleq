-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect cvc5-bounded: no-model
-- expect lean: unsupported
-- cvc5-bound: 3
-- origin: issue #470: sqleq-cvc5 answered `model` with a row whose code is 'AAAA', which
--   PostgreSQL refuses (value too long for type character varying(3)); a model's strings are now
--   no longer than their column
-- argument: a VARCHAR(3) column stores no string of four characters, and the pattern matches
--   those alone

CREATE TABLE tag (id INTEGER PRIMARY KEY, code VARCHAR(3));
SELECT id FROM tag WHERE code LIKE '____';
SELECT id FROM tag WHERE 1 = 0;
