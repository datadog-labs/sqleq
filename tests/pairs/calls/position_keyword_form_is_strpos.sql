-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- origin: issue #528: the frontend refused POSITION(a IN b), which the parser reads as a node of
--   its own, so no prover was shown this pair
-- argument: to Postgres's grammar POSITION(a IN b) is the function position(b, a), and over text
--   position and strpos are one function, textpos
CREATE TABLE idx (id text PRIMARY KEY, body text);
SELECT id, body FROM idx WHERE position('a' in id) > 0;
SELECT id, body FROM idx WHERE strpos(id, 'a') > 0;
