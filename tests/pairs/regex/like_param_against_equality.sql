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
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #520: a LIKE pattern matched against a column was drawn from the column's values, which hold no wildcard, so LIKE was = on every trial
-- argument: LIKE reads % and _ in its pattern as wildcards; with $1 = '%' the first statement returns every row and the second none
CREATE TABLE idx (id text PRIMARY KEY, body text);
SELECT id, body FROM idx WHERE id LIKE $1;
SELECT id, body FROM idx WHERE id = $1;
