-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect cvc5-bounded: unknown
-- expect lean: unsupported
-- cvc5-bound: 3
-- origin: issue #470: a column's type is followed to a domain by the last part of its name in
--   lower case, so a column of the enum status was read as the domain "Status", a varchar(1);
--   with what a varchar(1) holds asserted of the table's rows, sqleq-cvc5 proved that no ticket
--   is 'active'. A limit is read through a domain only where the name can be no other type's,
--   and the plan says it lacks what this column holds
-- witness: ticket = {(1, 'active')}: A returns 1 and B nothing

CREATE DOMAIN "Status" AS VARCHAR(1);
CREATE TYPE status AS ENUM ('active', 'closed');
CREATE TABLE ticket (id INTEGER PRIMARY KEY, state status);
SELECT id FROM ticket WHERE state = 'active';
SELECT id FROM ticket WHERE 1 = 0;
