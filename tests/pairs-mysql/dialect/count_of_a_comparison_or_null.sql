-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: `COUNT(c OR NULL)` counts the rows where c holds: `c OR NULL` is true there and NULL
--   elsewhere, and so is the integer MySQL makes of it
-- argument: the integer of `pay > 100 OR NULL` is 1 where pay > 100 and NULL elsewhere, as the CASE is

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT team, COUNT(pay > 100 OR NULL) AS n FROM staff GROUP BY team;
SELECT team, COUNT(CASE WHEN pay > 100 THEN 1 END) AS n FROM staff GROUP BY team;
