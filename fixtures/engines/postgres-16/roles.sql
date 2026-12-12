-- SPRINT-016 M0-10 restricted fixture role (postgres-16).
-- SELECT-only login role; the smoke test proves writes are refused.
-- The password is a deliberate synthetic disposable test-container constant.

CREATE ROLE synthetic_readonly WITH LOGIN PASSWORD 'synthetic-fixture-readonly-password';

GRANT CONNECT ON DATABASE synthetic_fixture TO synthetic_readonly;
GRANT USAGE ON SCHEMA public TO synthetic_readonly;
GRANT SELECT ON ALL TABLES IN SCHEMA public TO synthetic_readonly;
GRANT SELECT ON ALL SEQUENCES IN SCHEMA public TO synthetic_readonly;
ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT SELECT ON TABLES TO synthetic_readonly;

-- Views are covered by the table grants above (plain views run with the
-- owner's rights for base-table access), so synthetic_widget_counts is
-- readable by synthetic_readonly and nothing more.
