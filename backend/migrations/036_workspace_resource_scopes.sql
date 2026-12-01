-- Collection and maintenance scopes are independent of a business Set. Keep the old
-- two labels solely for readers of the legacy organization API and migration scripts.
DROP TRIGGER trg_backfill_account_environment ON workspace_environments;
DROP FUNCTION label_existing_environment_inventory();
DROP TRIGGER trg_cis_cloud_environment ON cis;
DROP TRIGGER trg_resources_cloud_environment ON resources;
DROP FUNCTION enforce_cloud_account_environment();

-- Preserve the source-account invariant, including a concurrent account change or deletion,
-- without synthesizing or overwriting a provider-supplied tag.
ALTER TABLE cloud_accounts ADD UNIQUE(organization_id,id);
ALTER TABLE cis ADD CONSTRAINT cis_source_account_fk FOREIGN KEY(organization_id,cloud_account_id)
    REFERENCES cloud_accounts(organization_id,id) ON DELETE SET NULL (cloud_account_id);
ALTER TABLE resources ADD CONSTRAINT resources_source_account_fk FOREIGN KEY(organization_id,cloud_account_id)
    REFERENCES cloud_accounts(organization_id,id) ON DELETE CASCADE;
ALTER TABLE cis DROP CONSTRAINT cis_cloud_account_id_fkey;
ALTER TABLE resources DROP CONSTRAINT resources_cloud_account_id_fkey;

ALTER TABLE workspace_environments RENAME TO workspace_organizations;
ALTER TABLE workspace_organizations RENAME COLUMN environment TO legacy_environment;
ALTER TABLE workspace_organizations ALTER COLUMN legacy_environment DROP NOT NULL;
CREATE VIEW workspace_environments AS
    SELECT organization_id,workspace_id,legacy_environment AS environment FROM workspace_organizations;

-- Neutral account storage participates in the same organization/CI/deployment FKs.
INSERT INTO workspace_organizations(organization_id,workspace_id)
    SELECT organization_id,workspace_id FROM workspace_inventory_scopes ON CONFLICT(organization_id) DO NOTHING;
ALTER TABLE workspace_inventory_scopes ADD FOREIGN KEY(workspace_id,organization_id)
    REFERENCES workspace_organizations(workspace_id,organization_id);
CREATE FUNCTION workspace_register_inventory_scope() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO workspace_organizations(organization_id,workspace_id)
        VALUES(NEW.organization_id,NEW.workspace_id) ON CONFLICT(organization_id) DO NOTHING;
    RETURN NEW;
END $$;
CREATE TRIGGER register_inventory_scope BEFORE INSERT OR UPDATE OF organization_id,workspace_id ON workspace_inventory_scopes
    FOR EACH ROW EXECUTE FUNCTION workspace_register_inventory_scope();

CREATE OR REPLACE FUNCTION workspace_storage_orgs(w uuid) RETURNS TABLE(org_id uuid)
LANGUAGE sql STABLE AS $$ SELECT organization_id FROM workspace_organizations WHERE workspace_id=w $$;
