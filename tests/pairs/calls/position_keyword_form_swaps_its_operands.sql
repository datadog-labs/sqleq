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
-- origin: issue #528's guard: POSITION(a IN b) is strpos(b, a), with the operands in the other
--   order, and not strpos(a, b)
-- witness: idx = {('a', '')}: the empty string is found at 1 in 'a', so A yields the row; 'a' is
--   not found in the empty string, so B yields nothing
CREATE TABLE idx (id text PRIMARY KEY, body text);
SELECT id, body FROM idx WHERE position(body in id) > 0;
SELECT id, body FROM idx WHERE strpos(body, id) > 0;
