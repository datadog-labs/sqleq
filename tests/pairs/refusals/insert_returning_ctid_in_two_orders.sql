-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: not-comparable
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #576: `ctid` is where a row version landed, which follows the order the statement
--   wrote its rows in, and the two sources are compared as bags of rows. A RETURNING list that
--   reads a system column its own statement sets is refused (docs/SOUNDNESS.md, "A system column
--   the statement itself sets")
-- witness: t = {}: both store (1, 10) and (2, 20); A returns (1, '(0,1)') and (2, '(0,2)'), B
--   returns (2, '(0,1)') and (1, '(0,2)')
CREATE TABLE t (id bigint PRIMARY KEY, a integer);
INSERT INTO t (id, a) VALUES (1, 10), (2, 20) RETURNING id, ctid;
INSERT INTO t (id, a) VALUES (2, 20), (1, 10) RETURNING id, ctid;
