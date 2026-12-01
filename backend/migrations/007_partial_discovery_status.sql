-- PostgreSQL makes an added enum value usable after this migration commits.
ALTER TYPE sync_status ADD VALUE IF NOT EXISTS 'partial';
