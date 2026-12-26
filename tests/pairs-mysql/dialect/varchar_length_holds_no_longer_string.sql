-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect cvc5-bounded: no-model
-- cvc5-bound: 3
-- origin: issue #470: sqleq-cvc5 answered `model` with a row whose code is 'abAAA', which MySQL
--   refuses (data too long for column 'code'); a model's strings are now no longer than their
--   column
-- argument: a VARCHAR(4) column stores no string of five characters, and a string that begins
--   with ab and is of three characters or more is of three, of four, or of more

CREATE TABLE tag (id INT PRIMARY KEY, code VARCHAR(4));
SELECT id FROM tag WHERE code LIKE 'ab_%' AND code NOT LIKE 'ab_' AND code NOT LIKE 'ab__';
SELECT id FROM tag WHERE 1 = 0;
