-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: error
-- expect sqleq-solver: no-plan
-- origin: MySQL rejects a name of HAVING that two select items answer to and that are not one
--   column (ERROR 1052). Read as the first of them, the pair is equivalent. The dialect refuses
--   the name
-- witness: MySQL rejects A; B returns the groups whose id is past 2

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id AS x, team AS x, COUNT(*) AS n FROM staff GROUP BY id, team HAVING x > 2;
SELECT id AS x, team AS x, COUNT(*) AS n FROM staff GROUP BY id, team HAVING id > 2;
