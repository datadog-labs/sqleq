-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: a quotient is read only as a select item, since MySQL keeps more digits of it than it
--   shows. `ROUND` of a division written in the call is another matter: an exact number of that
--   many digits, the same wherever MySQL computes it, so it is compared as any number is
-- argument: `a > 0.5` is `0.5 < a`, and both sides round the same quotient

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE ROUND(id / team, 2) > 0.5;
SELECT id FROM staff WHERE 0.5 < ROUND(id / team, 2);
