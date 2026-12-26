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
-- origin: issue #470: a filter `seq <= 9223372036854775807` over a BIGINT column, which no row
--   fails; sqleq-cvc5 told the two queries apart with a row whose seq is 9223372036854775808,
--   which PostgreSQL refuses (bigint out of range)
-- argument: a BIGINT column stores no integer above 9223372036854775807

CREATE TABLE event (id INTEGER PRIMARY KEY, seq BIGINT NOT NULL);
SELECT id FROM event WHERE seq >= 10;
SELECT id FROM event WHERE seq >= 10 AND seq <= 9223372036854775807;
