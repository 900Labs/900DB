-- SPRINT-016 M0-10 restricted fixture role (mariadb-11-4).
-- SELECT-only user; the smoke test proves writes are refused.
-- The password is a deliberate synthetic disposable test-container constant.

CREATE USER 'synthetic_readonly'@'localhost' IDENTIFIED BY 'synthetic-fixture-readonly-password';
CREATE USER 'synthetic_readonly'@'%' IDENTIFIED BY 'synthetic-fixture-readonly-password';

GRANT SELECT ON synthetic_fixture.* TO 'synthetic_readonly'@'localhost';
GRANT SELECT ON synthetic_fixture.* TO 'synthetic_readonly'@'%';

FLUSH PRIVILEGES;
